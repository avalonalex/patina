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
//! the major returns, inside the same pause, in the order
//! [`run_mark_phase`](super::gc::run_mark_phase) keeps
//! ([`mark_with_region`]).
//!
//! Nothing in production drives it yet: the switch (5a.12c) does, once the
//! open rulings it waits on are made. Until then the tests hold its
//! marking to `run_mark_phase`'s (`heap/fixpoint_tests.rs`).

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "5a.12c's switch drives it; until then only the tests"
    )
)]

use std::rc::Rc;

use patina_gc::foreign::{ForeignSpace, ForeignVisitor};
use patina_gc::{
    Address, HeapSlot, HostId, MarkRegion, MutatorSet, RootPass, RootProvider, RootSet, Roots,
    SlotVisitor, WeakRegistry, Word,
};
use rustc_hash::FxHashSet;

use super::Heap;
use super::account;
use super::gc::{ArenaEdges, BitSet, MarkBits, trace_children, trace_heap_roots, trace_host};
use super::layouts::CoreModel;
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
            marks: MarkBits::begin_marking(heap),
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
        let index = tv.heap_index() as usize;
        let len = if tv.is_pair() {
            self.heap.pairs.len()
        } else if tv.is_vector() {
            self.heap.vectors.len()
        } else if tv.is_string() {
            self.heap.strings.len()
        } else if tv.is_object() {
            self.heap.objects.len()
        } else {
            return None;
        };
        (index < len).then_some(tv)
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
    #[inline]
    fn mark(&mut self, word: Word) -> Option<bool> {
        let tv = self.arena_value(word)?;
        let heap = self.heap;
        let index = tv.heap_index() as usize;
        Some(if tv.is_pair() {
            heap.pair_checks.check_reached("pair", tv);
            self.marks.pairs.set(index)
        } else if tv.is_vector() {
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
        let tv = self.arena_value(word)?;
        let pair = self.heap.ephemeron_state(tv)?;
        let broken = self
            .broken_bits
            .as_ref()
            .is_some_and(|bits| bits.get(tv.heap_index() as usize));
        Some(
            pair.filter(|_| !broken)
                .map(|(key, datum)| (key.to_word(), datum.to_word())),
        )
    }

    fn trace<V: ForeignVisitor<CoreModel> + ?Sized>(&mut self, word: Word, visitor: &mut V) {
        let tv = self
            .arena_value(word)
            .expect("a traced word this space marked");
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
        self.space.marks.scope_sets.set(index);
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

    /// Not reached: the marker asks [`ForeignSpace::ephemeron`] before it
    /// traces, and an ephemeron answers `Some`. Should it be, both are
    /// reported strongly, which can only keep alive, never free, as
    /// `GcVisitor`'s `SlotVisitor::ephemeron` does (decision 5 on #1053).
    fn arena_ephemeron(&mut self, _tv: TaggedValue, pair: Option<(TaggedValue, TaggedValue)>) {
        debug_assert!(false, "an arena ephemeron traced through the foreign space");
        if let Some((key, datum)) = pair {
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

/// [`run_mark_phase`](super::gc::run_mark_phase) with `collector` doing the
/// marking: `heap`'s arenas lent as its foreign space, the heap's own roots
/// before `roots`, the ephemerons it left unretained broken once it
/// returns, and the bits answered for `Heap::sweep`, which must follow, as
/// it must follow `run_mark_phase`. No object is in the collector's blocks
/// yet, so it is lent no carrier: an empty `MutatorSet`.
pub(crate) fn mark_with_region(
    collector: &mut MarkRegion<CoreModel>,
    heap: &mut Heap,
    roots: &[&dyn RootProvider<CoreModel>],
) -> MarkBits {
    let (mut marks, broken, frame_bytes) = {
        let shared = &*heap;
        let mut walks = TreeWalks::marking(shared);
        let mut space = ArenaSpace::new(shared);
        let own = HeapRoots(shared);
        let mut lent: Vec<&dyn RootProvider<CoreModel>> = vec![&own];
        lent.extend_from_slice(roots);
        let registered = RootSet::default();
        let view = Roots::new(&lent, &registered);
        let mut weak = WeakRegistry::default();
        let mut mutators = MutatorSet::new();
        collector.major_with_foreign(
            &mut mutators,
            &view,
            &mut walks,
            &mut weak,
            &mut space,
            &mut (),
        );
        let (marks, broken) = space.finish();
        (marks, broken, walks.take_frame_bytes())
    };
    marks.frame_bytes += frame_bytes;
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
        let mut collector = MarkRegion::new(
            &patina_gc::HeapConfig::default(),
            patina_gc::vm::default_vm(),
        )
        .expect("a collector's reservation");
        let mut marks = mark_with_region(&mut collector, &mut heap, &[&provider]);
        heap.sweep(&mut marks);
        assert_eq!(lent.get(), Some(true), "the provider was lent this heap");
    }
}
