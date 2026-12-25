//! A major of the heap's collector: what core lends `MarkRegion<CoreModel>`
//! for one collection, and what it reads back ([`run_major`]).
//!
//! **What is lent.** The heap being marked, which each root provider may
//! read an object through; the heap's own roots ([`HeapRoots`]) before the
//! caller's; core's payload table ([`CorePayloads`]), which the marker's
//! fixpoint traces and the epilogue's step 6 prunes; core's own tables'
//! passes ([`CoreSteps`], steps 6 and 8); and core's finalization lists,
//! which step 7 classifies: §9.9's contract order. What is left runs once
//! the major returns ([`Heap::sweep_after_epilogue`]).
//!
//! **What frees.** The collector sweeps its own spaces, and the heap only
//! settles its counts and its tables by what was marked ([`MarkBits`]).
//!
//! The tests hold it to a marking by rounds over the same heap
//! (`heap/fixpoint_tests.rs`), which shares no line with the marker.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use patina_gc::{
    EmbedderSteps, FinalRegistry, HostId, HostTable, MarkRegion, MutatorSet, RootPass,
    RootProvider, RootSet, Roots, SlotVisitor, WeakRegistry, Word,
};
use rustc_hash::FxHashSet;

use super::Heap;
use super::account;
use super::code_store::{CODE_ID, CodeStore};
use super::gc::{Judge, MarkBits, trace_heap_roots, trace_payload};
use super::host_payloads::{HostPayload, HostPayloadTable};
use super::layouts::{Code, CoreModel, Pair, Str, Vector};
#[cfg(any(debug_assertions, feature = "gc-check"))]
use super::layouts::{LongSymbol, Macro, Specifier, TwClosure, TwContinuation};
use super::trace::Trace;
use super::walks::TreeWalks;
use crate::tagged_value::TaggedValue;

/// The heap's own roots ([`trace_heap_roots`]) as a provider, lent to the
/// major before the caller's.
struct HeapRoots<'h>(&'h Heap);

// SAFETY: it reports what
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
/// specifier, in the blocks since 5c.5 (#1055), and a macro, since 5c.10,
/// name an entry of the payload table. The host field of a code descriptor (5c.3) names its entry in
/// the code store ([`CodeStore::id_of`]), whose link table and out-of-line
/// constants [`HostTable::trace`] reports, the table once a major however
/// many of its unit's descriptors are marked. A code entry is never queued
/// here: step 8 takes a dead descriptor's ([`CoreSteps::release_code`]).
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
// build's; (3) `prune` queues exactly the payloads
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
            // A macro's relinks, charged with their macro (#1026).
            if let HostPayload::Macro(body) = &payload {
                let bytes = super::block_macros::relink_bytes(body.relinks.len());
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
        let traced = self.traced.get_mut();
        self.table.queue_dead(|owner, _id| {
            let kept = live(owner.to_word());
            // An owner is live just where its payload was traced: the
            // marker hands an id over by its owner's field, so an object
            // naming another's entry shows here.
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            if kept != traced.contains(&_id.index()) {
                traced_apart_from_its_owner(_id, owner, kept);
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
/// major of `MarkRegion`: the passes over core's weak tables, in contract
/// order, each judging by the major's marks (`live`).
struct CoreSteps<'h> {
    heap: &'h Heap,
    /// The reservation's base, for step 8's writes to the dead
    /// descriptors while the major holds the collector
    /// ([`Heap::forget_dead_descriptors`]).
    base: std::ptr::NonNull<u8>,
    /// The intern table's entries whose symbols died, which step 6 finds
    /// and [`run_major`] drops from the table once the major gives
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

/// A major of `collector`, `heap`'s own, its epilogue in contract order
/// (§9.9; 5a.12c, #1053): the heap's own roots before `roots`, core's
/// payload table pruned at step 6 with core's own tables ([`CoreSteps`]),
/// the registry classified at step 7, the code store's dead entries taken
/// at step 8. Once it returns, the classification's port charges are taken
/// ([`Heap::finish_lent_classification`]). Answers what the marking found,
/// for [`Heap::sweep_after_epilogue`], which must follow, as a sweep
/// follows any marking (#991), and runs nothing the epilogue ran. The
/// heap's carrier, for which every object is allocated, is lent in the
/// major's `MutatorSet`, which retires its buffers.
pub(crate) fn run_major(
    collector: &mut MarkRegion<CoreModel>,
    heap: &mut Heap,
    roots: &[&dyn RootProvider<CoreModel>],
) -> MarkBits {
    let mut payloads = CorePayloads::of(heap);
    let base = collector.spaces().regions().reservation().base();
    let finals = heap.handles.finals().lend();
    let before = finals.queued().len();
    let (mut marks, frame_bytes, watch, finals, dead_symbols) = {
        let shared = &*heap;
        let mut walks = TreeWalks::marking(shared);
        let mut marks = MarkBits::begin_marking(shared);
        walks.take_entries(&mut marks);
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
        // SAFETY: `shared` is the heap `collector` was taken out of, whose
        // objects every root names; it is borrowed for the whole major.
        unsafe {
            collector.major_with_steps(
                &mut mutators,
                &view,
                &mut walks,
                &mut weak,
                Some(shared),
                &mut steps,
            );
        }
        let finals = std::mem::take(&mut weak.finals);
        walks.give_entries_back(&mut marks);
        let frame_bytes = walks.take_frame_bytes();
        let watch = walks.take_watch();
        (marks, frame_bytes, watch, finals, steps.dead_symbols)
    };
    heap.intern_table.get_mut().remove(&dead_symbols);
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
    // Vectors and strings are counted apart, and their bytes with the
    // others' (5d.2 and 5d.3, #1056).
    let mut others = collector.last_mark().counts;
    marks.vectors = collector.last_marked_of(Vector::KIND).objects as usize;
    marks.strings = collector.last_marked_of(Str::KIND).objects as usize;
    others.marked_objects -= (marks.vectors + marks.strings) as u64;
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
            Macro::KIND,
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
    marks.judge = Judge::Region { pairs };
    let queued = finals.queued()[before..].to_vec();
    heap.handles.finals().restore(finals);
    heap.finish_lent_classification(&queued);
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

    /// A root provider of a major is lent the heap being marked: the VM's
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
        let mut collector = heap.take_region();
        let mut marks = run_major(&mut collector, &mut heap, &[&provider]);
        heap.put_region(collector);
        heap.sweep_after_epilogue(&mut marks);
        assert_eq!(lent.get(), Some(true), "the provider was lent this heap");
    }
}
