//! Core's four arenas as `MarkRegion`'s foreign space (5a.12c's
//! groundwork, #1053): [`ArenaSpace`] marks and traces what the arenas
//! hold when `MarkRegion<CoreModel>` drives a major, by the same object
//! trace [`GcVisitor`](super::gc::GcVisitor) runs today
//! ([`trace_children`], over [`ArenaEdges`], #1129).
//!
//! **How it splits the work with the marker.** The marker owns the
//! traversal: it marks each arena word through [`ForeignSpace::mark`],
//! queues it, asks [`ForeignSpace::ephemeron`] whether it is one, and
//! resolves the ephemerons in its own fixpoint. The space owns the mark
//! bits ([`MarkBits`], sized to the arenas as core's marking sizes them)
//! and the object trace. A value an object holds goes back to the marker
//! as a pinned report; a host payload is traced here, inline, as
//! `GcVisitor` traces one, since `major_with_foreign` lends the marker no
//! payload table and the marker would only count the id (the study on
//! #1053, 2026-12-15); scope sets, document entries and payload bytes are
//! counted into the bits; a unit's link table is traced once a marking.
//!
//! **Nothing is freed or broken through it.** It holds the heap shared,
//! as a marking does, so [`ForeignSpace::break_ephemeron`] and
//! [`ForeignSpace::sweep`] record and do not write: the caller breaks the
//! recorded ephemerons and sweeps with the bits through `&mut Heap` once
//! the major returns, inside the same pause ([`mark_with_region`]).
//!
//! **The epilogue runs in contract order** (§9.9): the major is lent
//! core's payload table ([`CorePayloads`]), which its step 6 prunes,
//! core's own tables' passes ([`CoreSteps`], steps 6 and 8) and core's
//! finalization lists, which its step 7 classifies; the sweep that follows
//! runs only what is left ([`Heap::sweep_after_epilogue`]).
//!
//! It drives every production collection since the switch (5a.12c, #1053):
//! `MarkSweepCollector` lends it the heap's collector. The tests hold it to
//! `run_mark_phase` followed by core's classification and sweep, which
//! they keep as the reference (`heap/fixpoint_tests.rs`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use patina_gc::foreign::{ForeignSpace, ForeignVisitor};
use patina_gc::{
    Address, EmbedderSteps, FinalRegistry, HeapSlot, HostId, HostTable, MarkRegion, MutatorSet,
    RootPass, RootProvider, RootSet, Roots, SlotVisitor, WeakRegistry, Word,
};
use rustc_hash::FxHashSet;

use super::Heap;
use super::account;
use super::code_store::{CODE_ID, CodeStore};
use super::finalize::LentChecks;
use super::gc::{
    ArenaEdges, BitSet, MarkBits, PairMarks, trace_children, trace_heap_roots, trace_host,
    trace_payload,
};
use super::host_payloads::{HostPayload, HostPayloadTable};
use super::layouts::{Code, CoreModel, Pair};
#[cfg(any(debug_assertions, feature = "gc-check"))]
use super::layouts::{LongSymbol, Specifier, TwClosure, TwContinuation};
use super::trace::Trace;
use super::walks::TreeWalks;
use crate::tagged_value::TaggedValue;

/// The arenas of one heap, lent to one major as its foreign space.
pub(crate) struct ArenaSpace<'h> {
    heap: &'h Heap,
    marks: MarkBits,
    /// The link tables traced this marking, by `Rc` address
    /// (`GcVisitor::visit_link_table`'s twin).
    seen_link_tables: FxHashSet<usize>,
    /// The link table traced last, which spares a unit's members the
    /// set's probe (#943).
    last_link_table: usize,
    /// The ephemerons the marker broke, for the caller to break.
    broken: Vec<Word>,
    /// One bit per object slot, set for each in `broken`: sized when the
    /// first is broken.
    broken_bits: Option<BitSet>,
    /// What the last sweep kept, for L.
    live: u64,
}

impl<'h> ArenaSpace<'h> {
    /// A marking of `heap`'s arenas: the bits sized to them, the roots that
    /// are only marked already set ([`MarkBits::begin_marking`]), and a
    /// check build's count of markings moved on. A sweep must follow, as it
    /// must follow any marking (#991): [`mark_with_region`] is the one
    /// caller.
    fn new(heap: &'h Heap) -> Self {
        Self {
            heap,
            marks: MarkBits {
                pairs: PairMarks::Region { marked: 0 },
                ..MarkBits::begin_marking(heap)
            },
            seen_link_tables: FxHashSet::default(),
            last_link_table: 0,
            broken: Vec::new(),
            broken_bits: None,
            live: 0,
        }
    }

    /// The bits, and the ephemerons to break, once the major is done.
    fn finish(self) -> (MarkBits, Vec<Word>) {
        (self.marks, self.broken)
    }

    /// The value `word` names, where it is an arena's object of this heap:
    /// a word of an arena's tag whose index the arena holds.
    #[inline]
    fn arena_value(&self, word: Word) -> Option<TaggedValue> {
        // SAFETY: the value only indexes the bits and the arenas, each read
        // bounds-checked below, and goes nowhere else: a word no heap made
        // is refused here (`TaggedValue::from_word`'s contract).
        let tv = unsafe { TaggedValue::from_word(word) };
        // The tag first: a pair's word, in the blocks since 5b.5 (#1054),
        // has no index, and the marker hands none here.
        let len = if tv.is_vector() {
            self.heap.vectors.len()
        } else if tv.is_string() {
            self.heap.strings.len()
        } else if tv.is_arena_object() {
            self.heap.objects.len()
        } else {
            return None;
        };
        ((tv.heap_index() as usize) < len).then_some(tv)
    }
}

// SAFETY: (1) `mark` sets the arena's bit and answers whether it was clear,
// so `Some(true)` comes once for each object a marking reaches, and `None`
// only for a word `arena_value` refuses, which names no arena object;
// (2) `trace` runs core's object trace, which reports every value an
// object holds (each arm names its fields, #623) and traces host payloads
// inline, and reports no ephemeron's pair: the marker asks `ephemeron`
// first and traces only what answers `None`; (3) `is_marked` reads the same
// bits; (4) `sweep` frees nothing: the caller sweeps with these bits after
// the major (`mark_with_region`), and `Heap::sweep` frees only unmarked
// slots; (5) `heap` answers the heap the space borrows shared for the
// major, whose arenas the marking's arena words name.
unsafe impl ForeignSpace<CoreModel> for ArenaSpace<'_> {
    /// Inlined into every edge of the trace ([`ArenaTrace::value`]): out of
    /// line it was 5% of earley's run on the VM, a quarter of its marking
    /// (5a.12c's budget, #1053).
    #[inline(always)]
    fn mark(&mut self, word: Word) -> Option<bool> {
        let tv = self.arena_value(word)?;
        let heap = self.heap;
        let index = tv.heap_index() as usize;
        Some(if tv.is_vector() {
            heap.vector_checks.check_reached("vector", tv);
            self.marks.vectors.set(index)
        } else if tv.is_string() {
            heap.string_checks.check_reached("string", tv);
            // A leaf, never traced: its payload is counted as it is marked,
            // as `GcVisitor::visit` counts it.
            let marked = self.marks.strings.set(index);
            if marked {
                self.marks.live_payload += account::string_payload(&heap.strings[index]);
            }
            marked
        } else {
            heap.object_checks.check_reached("object", tv);
            self.marks.objects.set(index)
        })
    }

    #[inline]
    fn is_marked(&self, word: Word) -> Option<bool> {
        self.marks.is_marked(self.arena_value(word)?)
    }

    #[inline]
    fn ephemeron(&self, word: Word) -> Option<Option<(Word, Word)>> {
        // SAFETY: as `arena_value`'s; the tag is read first, so a pair,
        // vector or string, which is most of what the marker asks about,
        // answers with no bounds check, and an object's index is checked
        // by the slice read below.
        let tv = unsafe { TaggedValue::from_word(word) };
        if !tv.is_arena_object() {
            return None;
        }
        // Read raw, as the object trace reads a slot: a word naming a freed
        // slot is the sweep's to diagnose (`mark_free_slots`, "marking
        // reached it"), not an accessor's use-after-free, which would name
        // the program's read rather than the marking's reach.
        let super::HeapObjectData::Ephemeron(pair) = self.heap.objects[tv.heap_index() as usize]
        else {
            return None;
        };
        let broken = self
            .broken_bits
            .as_ref()
            .is_some_and(|bits| bits.get(tv.heap_index() as usize));
        // A reference to an interned symbol is strong (ruling 8 on #782):
        // the program can make the key again from its name, and would find
        // the ephemeron broken.
        //
        // SAFETY: a marked ephemeron's key, which this major has not broken.
        if pair.is_some_and(|(key, _)| !broken && unsafe { self.heap.is_strong_key(key) }) {
            return None;
        }
        Some(
            pair.filter(|_| !broken)
                .map(|(key, datum)| (key.to_word(), datum.to_word())),
        )
    }

    fn trace<V: ForeignVisitor<CoreModel> + ?Sized>(&mut self, word: Word, visitor: &mut V) {
        // A word this space marked, so `arena_value` took it already; the
        // trace's slice reads check its index again.
        debug_assert!(
            self.arena_value(word).is_some(),
            "a traced word this space marked"
        );
        // SAFETY: as `arena_value`'s.
        let tv = unsafe { TaggedValue::from_word(word) };
        let heap = self.heap;
        let mut edges = ArenaTrace {
            out: visitor,
            space: self,
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            tracing: TaggedValue::DEAD_SLOT,
        };
        trace_children(&mut edges, heap, tv);
    }

    fn break_ephemeron(&mut self, word: Word) {
        let tv = self
            .arena_value(word)
            .expect("a broken word this space marked");
        let objects = self.heap.objects.len();
        self.broken_bits
            .get_or_insert_with(|| BitSet::new(objects))
            .set(tv.heap_index() as usize);
        self.broken.push(word);
    }

    fn sweep(&mut self) {
        // Recorded, not run: the caller sweeps with the bits through
        // `&mut Heap` (`mark_with_region`). What the bits keep is what the
        // sweep will keep, the walks' frame bytes apart, which the caller
        // adds when the walk state hands them over.
        self.live = self.marks.live_bytes() as u64;
    }

    fn live_bytes(&self) -> u64 {
        self.live
    }

    /// The heap whose arenas these are, which the space borrows shared for
    /// the whole major (clause 5): what the marker lends a root provider,
    /// the VM's frame walk among them.
    #[inline]
    fn heap(&self) -> Option<&Heap> {
        Some(self.heap)
    }
}

/// The edges of one arena object, as [`ArenaSpace::trace`] runs core's
/// object trace: values go to the marker, the rest stays in the space.
/// Generic over the marker, so that a value's mark inlines: the marker
/// takes a value its blocks hold, and the space marks an arena object in
/// its own bits there and then, and hands it to the marker to queue
/// (`ForeignVisitor`).
struct ArenaTrace<'s, 'h, 'v, V: ForeignVisitor<CoreModel> + ?Sized> {
    out: &'v mut V,
    space: &'s mut ArenaSpace<'h>,
    /// The object being traced, in a check build ([`ArenaEdges::tracing`]).
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    tracing: TaggedValue,
}

impl<V: ForeignVisitor<CoreModel> + ?Sized> ArenaEdges for ArenaTrace<'_, '_, '_, V> {
    /// An immediate, or an object of the marker's blocks: the marker's. An
    /// arena object: marked here, and queued by the marker where this
    /// marked it. Any other word is reported, for the marker to refuse and
    /// count.
    #[inline(always)]
    fn value(&mut self, tv: TaggedValue) {
        let word = tv.to_word();
        if self.out.child(word) {
            return;
        }
        match ForeignSpace::mark(self.space, word) {
            // A string holds nothing and is no ephemeron (clause 2 of
            // `ForeignSpace`): its payload was counted as it was marked, so
            // its waiters wake and it is not queued, as `GcVisitor::visit`
            // never queues one.
            Some(true) if tv.is_string() => self.out.foreign_marked_leaf(word),
            Some(true) => self.out.foreign_marked(word),
            Some(false) => {}
            None => self.out.pinned(word),
        }
    }

    #[inline(always)]
    fn payload(&mut self, bytes: usize) {
        self.space.marks.live_payload += bytes;
    }

    #[inline(always)]
    fn scope_set(&mut self, index: usize) {
        if self.space.marks.scope_sets.set(index) {
            let heap = self.space.heap;
            self.out.walks().carry_set(heap.scope_sets.at(index));
        }
    }

    #[inline(always)]
    fn source(&mut self, index: usize) {
        self.space.marks.sources.set(index);
    }

    fn link_table(&mut self, links: &Rc<crate::link_table::LinkTable>) {
        let identity = Rc::as_ptr(links) as usize;
        if identity == self.space.last_link_table {
            return;
        }
        self.space.last_link_table = identity;
        if !self.space.seen_link_tables.insert(identity) {
            return;
        }
        // The positive control's switch, as `GcVisitor::visit_link_table`
        // honours it (#836).
        if crate::test_switches::skip_link_entries() {
            return;
        }
        links.trace(self);
    }

    /// An ephemeron keyed by an interned symbol, which holds both of its
    /// pair: [`ForeignSpace::ephemeron`] answers `None` for it, so the
    /// marker traces it as any object. Every other answers `Some` there, and
    /// is not traced. Should one be, both are reported strongly, which can
    /// only keep alive, never free, as `GcVisitor`'s
    /// `SlotVisitor::ephemeron` does (decision 5 on #1053).
    fn arena_ephemeron(&mut self, _tv: TaggedValue, pair: Option<(TaggedValue, TaggedValue)>) {
        if let Some((key, datum)) = pair {
            #[cfg(debug_assertions)]
            {
                // SAFETY: as `ArenaSpace::ephemeron`'s, which answered
                // `None`.
                let strong = unsafe { self.space.heap.is_strong_key(key) };
                assert!(strong, "a weak ephemeron traced through the foreign space");
            }
            self.value(key);
            self.value(datum);
        }
    }

    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn set_tracing(&mut self, tv: TaggedValue) {
        self.tracing = tv;
    }

    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn tracing(&self) -> TaggedValue {
        self.tracing
    }
}

// SAFETY: (1) it stores into no slot: each report goes to the marker as it
// came, a value an arena holds as a pinned word, since arena objects never
// move; (2) `walks` answers the marker's state, the one the major was lent;
// (3) `heap` answers the heap whose arenas are being marked, which the
// space borrows shared for the whole major, so no `&mut Heap` coexists with
// it, and whose objects the reported words name.
unsafe impl<V: ForeignVisitor<CoreModel> + ?Sized> SlotVisitor<CoreModel>
    for ArenaTrace<'_, '_, '_, V>
{
    #[inline]
    fn slot(&mut self, slot: &HeapSlot) {
        self.out.slot(slot);
    }

    #[inline]
    fn slots(&mut self, slots: &[HeapSlot]) {
        self.out.slots(slots);
    }

    #[inline]
    fn pinned(&mut self, word: Word) {
        self.out.pinned(word);
    }

    /// Traced here, inside the marker's fixpoint, as `GcVisitor` traces
    /// one: the marker has no payload table under `major_with_foreign`.
    fn host(&mut self, id: HostId) {
        let heap = self.space.heap;
        trace_host(self, heap, id);
    }

    #[inline]
    fn ephemeron(&mut self, ephemeron: Address, key: &HeapSlot, datum: &HeapSlot) {
        self.out.ephemeron(ephemeron, key, datum);
    }

    #[inline]
    fn walks(&mut self) -> &mut TreeWalks {
        self.out.walks()
    }

    #[inline]
    fn heap(&self) -> Option<&Heap> {
        Some(self.space.heap)
    }
}

/// The heap's own roots ([`trace_heap_roots`]) as a provider, lent to the
/// major before the caller's.
struct HeapRoots<'h>(&'h Heap);

// SAFETY: test- and groundwork-only lender: it reports what
// `trace_heap_roots` reports, every handle's value and the default prompt
// tag, keeps nothing of the visitor, and is lent for one major, during
// which the heap it borrows does not change.
unsafe impl RootProvider<CoreModel> for HeapRoots<'_> {
    fn trace_roots(&self, _pass: RootPass, visitor: &mut dyn SlotVisitor<CoreModel>) {
        trace_heap_roots(self.0, visitor);
    }
}

/// Core's host payload table, as `CoreModel`'s [`HostTable`]
/// ([`ObjectModel::Hosts`](patina_gc::ObjectModel::Hosts), Q-W1 (b) on
/// #1053): lent to a major of `MarkRegion` through its [`WeakRegistry`],
/// whose step 6 prunes it, queueing each payload whose owner died.
///
/// Two tables answer through it, and a host field's word says which: an id
/// of the code store carries [`CODE_ID`]. The marker counts what it has
/// traced by an id's index, one bit each, so the two tables' ids are
/// interleaved before it sees one ([`marker_id`]).
///
/// A tree-walker closure, a captured continuation and an environment
/// specifier, in the blocks since 5c.5 (#1055), name an entry of the payload
/// table. A macro's entry is an arena object's until 5c.10, and
/// [`ArenaSpace`] traces it inline as it traces its owner, so no word names
/// it here. The host field of a code descriptor (5c.3) names its entry in
/// the code store ([`CodeStore::id_of`]), whose link table and out-of-line
/// constants
/// [`HostTable::trace`] reports, the table once a major however many of its
/// unit's descriptors are marked, as `GcVisitor::visit_link_table` traced
/// it. A
/// code entry is never queued here: step 8 takes a dead descriptor's
/// ([`CoreSteps::release_code`]).
#[doc(hidden)]
pub struct CorePayloads {
    table: Rc<HostPayloadTable>,
    code: Rc<CodeStore>,
    /// The link tables traced this major, by `Rc` address, and the last.
    links: RefCell<(usize, FxHashSet<usize>)>,
    /// The descriptors whose entries this major traced, and their bytes:
    /// each live descriptor's, once, which the account counts live
    /// ([`MarkBits`]' `code`).
    marked_code: Cell<(usize, usize)>,
    /// The bytes the captured continuations traced this major hold outside
    /// their objects (`account::cps_continuation_payload`), which the
    /// account counts with the blocks' objects.
    marked_payload: Cell<usize>,
    /// The payload entries this major traced, by index: a check build's,
    /// which the prune holds to the owners the marking found live.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    traced: RefCell<FxHashSet<u32>>,
    /// Each payload the last prune queued, with its owner, for a check
    /// build's slot check once the major returns.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    dead: Vec<(TaggedValue, HostId)>,
}

impl CorePayloads {
    /// The tables of `heap`, to lend to one major.
    fn of(heap: &Heap) -> Self {
        Self {
            table: Rc::clone(heap.handles.payloads()),
            code: Rc::clone(heap.handles.code()),
            links: RefCell::new((0, FxHashSet::default())),
            marked_code: Cell::new((0, 0)),
            marked_payload: Cell::new(0),
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            traced: RefCell::default(),
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            dead: Vec::new(),
        }
    }
}

/// The id the marker is handed for `id`, a table's own: its index doubled,
/// with the low bit saying whether it is the code store's.
#[inline(always)]
fn marker_id(id: HostId) -> HostId {
    let code = id.index() & CODE_ID != 0;
    HostId::from_parts(id.index() << 1 | u32::from(code), id.generation())
}

/// The table's own id [`marker_id`] was made of.
#[inline(always)]
fn table_id(id: HostId) -> HostId {
    let code = if id.index() & 1 != 0 { CODE_ID } else { 0 };
    HostId::from_parts(id.index() >> 1 | code, id.generation())
}

// SAFETY: (1) `id_of` answers a code store entry the store holds, for the
// host field of the descriptor that owns it, or the payload table's entry a
// handle's host field names, which its owner's allocation registered and
// nothing frees while its owner is reachable: the drain frees only queued
// entries, and an entry is queued only once its owner is dead (a released
// slot's id is refused by `trace`'s read, in every build); no other id; a
// code entry is never queued; (2) `trace` reports every value an entry
// holds: a payload's, by the trace every walk of one runs
// (`trace_payload`), or a code entry's out-of-line constants, as pinned, and
// its link table's entries and namespace, through the table's own trace,
// skipped only for a table this major traced already (every value it holds
// was reported then), or under the positive control's switch (#836), a test
// build's; a macro's payload is an arena object's, and `ArenaSpace` traces
// it inline whenever it traces its owner (`ArenaTrace::host`), so the
// marker never holds its id; (3) `prune` queues exactly the payloads
// whose owner `live` answers dead, as the table's own classification does
// (`HostPayloadTable::queue_dead`).
unsafe impl HostTable<super::layouts::CoreModel> for CorePayloads {
    fn id_of(&self, word: Word) -> Option<HostId> {
        // A released descriptor's unit never escaped, so nothing may
        // reference it (#943, `PRD/GC_PRD.md` §9.7): a check build refuses
        // it here, where whatever reached it is marking it.
        if super::GC_CHECK && word == super::block_code::RELEASED_STORE {
            super::block_code::released_code_reached();
        }
        let id = HostId::from_word(word)?;
        if id.index() & CODE_ID == 0 {
            return Some(marker_id(id));
        }
        self.code.id_of(word).map(marker_id)
    }

    fn trace(&self, id: HostId, visitor: &mut dyn SlotVisitor<super::layouts::CoreModel>) {
        let id = table_id(id);
        if id.index() & CODE_ID == 0 {
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            self.traced.borrow_mut().insert(id.index());
            let payload = self.table.clone_out(id);
            if let HostPayload::Continuation(k) = &payload {
                let bytes = account::cps_continuation_payload(k);
                self.marked_payload.set(self.marked_payload.get() + bytes);
            }
            // A long name, charged with its symbol (5c.6, #1055).
            if let HostPayload::Name(name) = &payload {
                self.marked_payload
                    .set(self.marked_payload.get() + name.len());
            }
            trace_payload(visitor, payload);
            return;
        }
        let traced = self.code.traced(id);
        let (count, bytes) = self.marked_code.get();
        self.marked_code.set((count + 1, bytes + traced.bytes));
        if let Some(constants) = traced.constants {
            // SAFETY: the constants the entry holds, as `Box::into_raw`
            // made them, which nothing frees or writes while a major marks.
            for &constant in unsafe { constants.as_ref() } {
                constant.trace(visitor);
            }
        }
        let Some(links) = traced.links else {
            return;
        };
        let identity = Rc::as_ptr(&links) as usize;
        {
            let mut seen = self.links.borrow_mut();
            if identity == seen.0 || !seen.1.insert(identity) {
                seen.0 = identity;
                return;
            }
            seen.0 = identity;
        }
        // The positive control's switch passes over the table's entries, so
        // that the placeholders it links go unmarked (#836,
        // `test_switches::SkipLinkEntries`).
        if crate::test_switches::skip_link_entries() {
            return;
        }
        links.trace(visitor);
    }

    fn prune(&mut self, live: &mut dyn FnMut(Word) -> bool) -> Vec<u32> {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        let (dead, traced) = (&mut self.dead, self.traced.get_mut());
        self.table.queue_dead(|owner, _id| {
            let kept = live(owner.to_word());
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            {
                // An owner in the blocks is live just where its payload was
                // traced: the marker hands an id over by its owner's field,
                // so an object naming another's entry shows here.
                if owner.is_block_object() && kept != traced.contains(&_id.index()) {
                    traced_apart_from_its_owner(_id, owner, kept);
                }
                if !kept {
                    dead.push((owner, _id));
                }
            }
            kept
        })
    }
}

#[cfg(any(debug_assertions, feature = "gc-check"))]
#[cold]
#[inline(never)]
fn traced_apart_from_its_owner(id: HostId, owner: TaggedValue, live: bool) -> ! {
    if live {
        panic!(
            "host payload {id:?} was not traced, but its owner {owner:?} is live: its object \
             names another's entry (5c.5, #1055)"
        )
    }
    panic!(
        "host payload {id:?} was traced, but its owner {owner:?} is dead: an object naming \
         another's entry (5c.5, #1055)"
    )
}

/// Core's epilogue steps (§9.9's 6 and 8; Q-N3 (ii) on #1053), lent to a
/// major of `MarkRegion` beside its arenas: the passes `Heap::sweep` ran
/// before its arenas' sweep, moved into contract order, each judging by
/// the major's marks (`live`).
struct CoreSteps<'h> {
    heap: &'h Heap,
    /// The reservation's base, for step 8's writes to the dead
    /// descriptors while the major holds the collector
    /// ([`Heap::forget_dead_descriptors`]).
    base: std::ptr::NonNull<u8>,
    /// The intern table's entries whose symbols died, which step 6 finds
    /// and [`mark_with_region`] drops from the table once the major gives
    /// the heap back.
    dead_symbols: Vec<super::symbols::Slot>,
}

/// Whether `live` keeps `tv`: the marker's liveness of its word.
fn keeps(live: &mut dyn FnMut(Word) -> bool, tv: TaggedValue) -> bool {
    live(tv.to_word())
}

impl EmbedderSteps<CoreModel> for CoreSteps<'_> {
    /// Step 6, after the payload table's prune: the plain ports and the
    /// placeholders no marking reached, taken out of their tables as
    /// `Heap::sweep` takes them; then each namespace whose every `Rc` the
    /// queued payloads hold gives its charge up, as
    /// `Heap::queue_dead_finals` gives it up after its payload prune (ruling
    /// 6 (iv) on #782). A dead file port is the registry's, which step 7
    /// classifies. And the interned symbols that died, whose entries leave
    /// the table when the major returns (5c.6, #1055).
    fn prune_tables(&mut self, live: &mut dyn FnMut(Word) -> bool, _: &mut FinalRegistry) {
        let handles = &self.heap.handles;
        let dead_ports = handles
            .ports()
            .take_dead_plain(|object| keeps(live, object));
        drop(dead_ports);
        let dead_placeholders = handles
            .placeholders()
            .take_dead(|record| keeps(live, record));
        drop(dead_placeholders);
        for namespace in handles.payloads().last_holder_namespaces() {
            namespace.give_up_namespace_charge();
        }
        self.dead_symbols = self.heap.dead_interned(|symbol| keeps(live, symbol));
    }

    /// Step 8: the dead code descriptors' entries taken out of the code
    /// store, their bodies and link tables onto its pending list, as
    /// `Heap::sweep` takes them. The bodies drop after the collection,
    /// when the VM drains the list with no borrow held
    /// (`docs/GC_DESIGN.md` §4.6's second deviation, which this keeps: the
    /// release is decided here, in order, and only the drop waits).
    fn release_code(&mut self, live: &mut dyn FnMut(Word) -> bool) {
        let dead = self
            .heap
            .handles
            .code()
            .take_dead(|object| keeps(live, object));
        Heap::forget_dead_descriptors(self.base, &dead);
    }
}

/// A major of `collector` over `heap`'s arenas, its epilogue in contract
/// order (§9.9; 5a.12c, #1053): the arenas lent as its foreign space, the
/// heap's own roots before `roots`, core's payload table pruned at step 6
/// with core's own tables ([`CoreSteps`]), the registry classified at step
/// 7, the code store's dead entries taken at step 8. Once it returns, the
/// classification's port charges are taken ([`Heap::finish_lent_classification`])
/// and the ephemerons it broke are broken. Answers the bits for
/// [`Heap::sweep_after_epilogue`], which must follow, as a sweep follows
/// any marking (#991), and runs nothing the epilogue ran. The heap's
/// carrier, which pairs are allocated for (5b.5, #1054), is lent in the
/// major's `MutatorSet`, which retires its buffers; the bits leave the
/// pairs' marks to the collector, with their count
/// ([`PairMarks::Region`]).
pub(crate) fn mark_with_region(
    collector: &mut MarkRegion<CoreModel>,
    heap: &mut Heap,
    roots: &[&dyn RootProvider<CoreModel>],
) -> MarkBits {
    let mut payloads = CorePayloads::of(heap);
    let base = collector.spaces().regions().reservation().base();
    let finals = heap.handles.finals().lend();
    let before = finals.queued().len();
    #[allow(unused_mut, reason = "written only in a check build")]
    let mut checks = LentChecks::default();
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    {
        checks.registered = finals.registered().collect();
    }
    let (mut marks, broken, frame_bytes, watch, finals, dead_symbols) = {
        let shared = &*heap;
        let mut walks = TreeWalks::marking(shared);
        let mut space = ArenaSpace::new(shared);
        let own = HeapRoots(shared);
        let mut lent: Vec<&dyn RootProvider<CoreModel>> = vec![&own];
        lent.extend_from_slice(roots);
        let registered = RootSet::default();
        let view = Roots::new(&lent, &registered);
        let mut weak = WeakRegistry::with_hosts(&mut payloads);
        weak.finals = finals;
        let mut mutators = MutatorSet::new();
        // SAFETY: the carrier is pinned in its `Rc` for the heap's life and
        // `!Unpin`, and the set drops at the end of this block, before
        // anything could take `&mut` to it; the pointer is made from a
        // reference to the whole `Mutator`. It is bound to `collector`, the
        // heap's own, since the heap was made (`Carrier::new_bound`).
        unsafe { mutators.register(std::ptr::NonNull::from(&**shared.mutator)) };
        let mut steps = CoreSteps {
            heap: shared,
            base,
            dead_symbols: Vec::new(),
        };
        collector.major_with_foreign(
            &mut mutators,
            &view,
            &mut walks,
            &mut weak,
            &mut space,
            &mut steps,
        );
        let finals = std::mem::take(&mut weak.finals);
        let (marks, broken) = space.finish();
        let frame_bytes = walks.take_frame_bytes();
        let watch = walks.take_watch();
        (
            marks,
            broken,
            frame_bytes,
            watch,
            finals,
            steps.dead_symbols,
        )
    };
    heap.intern_table.remove(&dead_symbols);
    marks.frame_bytes += frame_bytes;
    marks.watch = watch;
    // The code descriptors, each of which the major traced its entry for,
    // once (5c.3, #1055), with the bytes they are charged; and the pairs, as
    // the marker counted them by kind (5c.4).
    let (code, code_bytes) = payloads.marked_code.get();
    marks.code = (code, code_bytes);
    let pairs = collector.last_marked_of(Pair::KIND).objects as usize;
    debug_assert_eq!(
        collector.last_marked_of(Code::KIND).objects as usize,
        code,
        "every descriptor the major marked traced its entry, once"
    );
    // And the blocks' other objects, with their bytes (5c.4), beside the
    // immortal ones the marking counted from its start (5c.5).
    let mut others = collector.last_mark().counts;
    for counted in [Pair::KIND, Code::KIND].map(|kind| collector.last_marked_of(kind)) {
        others.marked_objects -= counted.objects;
        others.marked_granules -= counted.granules;
    }
    marks.blocks.0 += others.marked_objects as usize;
    marks.blocks.1 += others.marked_granules as usize * patina_gc::layout::GRANULE;
    marks.blocks.1 += payloads.marked_payload.get();
    // Each handle the major marked traced an entry of its own: two objects
    // naming one entry would trace it once.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    {
        let handles: u64 = [
            TwClosure::KIND,
            TwContinuation::KIND,
            Specifier::KIND,
            LongSymbol::KIND,
        ]
        .map(|kind| collector.last_marked_of(kind).objects)
        .iter()
        .sum();
        assert_eq!(
            handles,
            payloads.traced.get_mut().len() as u64,
            "handles marked against payloads traced: an object naming another's entry"
        );
    }
    marks.pairs = PairMarks::Region { marked: pairs };
    let queued = finals.queued()[before..].to_vec();
    heap.handles.finals().restore(finals);
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    {
        checks.dead_payloads = std::mem::take(&mut payloads.dead);
    }
    heap.finish_lent_classification(&queued, &checks);
    for word in broken {
        // SAFETY: a word the space marked and the marker broke, an arena
        // ephemeron's own, which the shared borrow that just ended kept
        // unchanged: it is marked, so no sweep has freed it.
        heap.break_ephemeron(unsafe { TaggedValue::from_word(word) });
    }
    marks
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// A provider that records whether its visitor lent it the heap, and
    /// whether that was the heap being marked.
    struct AsksForTheHeap<'h> {
        heap: *const Heap,
        lent: &'h Cell<Option<bool>>,
    }

    // SAFETY: test-only. It reports nothing and keeps nothing of the
    // visitor; it only compares the heap it is lent with its own pointer.
    unsafe impl RootProvider<CoreModel> for AsksForTheHeap<'_> {
        fn trace_roots(&self, _pass: RootPass, visitor: &mut dyn SlotVisitor<CoreModel>) {
            let lent = visitor
                .heap()
                .is_some_and(|heap| std::ptr::eq(heap, self.heap));
            self.lent.set(Some(lent));
        }
    }

    /// A root provider of a major `MarkRegion` drives over the arenas is
    /// lent the heap being marked, as `run_mark_phase` lends it: the VM's
    /// frame walk reads each frame's register maps through it (#943), and
    /// reports conservatively without it.
    #[test]
    fn a_root_provider_is_lent_the_heap_being_marked() {
        let mut heap = Heap::new();
        let lent = Cell::new(None);
        let provider = AsksForTheHeap {
            heap: &raw const heap,
            lent: &lent,
        };
        // The heap's own collector, which holds its pairs (5b.5, #1054).
        let mut collector = heap.take_region();
        let mut marks = mark_with_region(&mut collector, &mut heap, &[&provider]);
        heap.put_region(collector);
        heap.sweep_after_epilogue(&mut marks);
        assert_eq!(lent.get(), Some(true), "the provider was lent this heap");
    }
}
