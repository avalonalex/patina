//! The tests' reference marking: what a major is held to
//! (`heap/fixpoint_tests.rs`).
//!
//! It marks the same heap from the same roots by other means, sharing no
//! line with patina-gc's marker but core's walks of what lives off the heap:
//! - the marks are a set of addresses, not the blocks' bits;
//! - an object is traced by core's own object trace ([`trace_children`]),
//!   which the verifier runs, not by its layout;
//! - an ephemeron is resolved round after round over every one still
//!   pending, until a round retains nothing, as core did until 5a.12b
//!   (#609), not by its key.
//!
//! Its marks go to [`Heap::sweep`], which judges by them ([`Judge`]).

use std::rc::Rc;

use rustc_hash::FxHashSet;

use super::gc::{
    GcSlotVisitor, Judge, MarkBits, ObjectEdges, RootPass, RootProvider, trace_children,
    trace_heap_roots, trace_host,
};
use super::layouts::CoreModel;
use super::trace::Trace;
use super::walks::TreeWalks;
use super::{Heap, HostId};
use crate::link_table::LinkTable;
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, HeapSlot, ObjectModel, Word};

/// A marking of `heap` from `roots` and the heap's own, which breaks the
/// ephemerons whose keys it found dead. A sweep of its bits must follow
/// (#991).
pub(crate) fn mark_by_rounds(heap: &mut Heap, roots: &[&dyn RootProvider<CoreModel>]) -> MarkBits {
    let mut marker = ReferenceMarker::new(&*heap);
    for provider in roots {
        provider.trace_roots(RootPass::Major, &mut marker);
    }
    marker.drain();
    loop {
        let mut progressed = false;
        let mut kept = Vec::new();
        for tv in std::mem::take(&mut marker.pending) {
            let Some((key, datum)) = heap.ephemeron_state(tv).flatten() else {
                continue;
            };
            marker.ephemeron_checks += 1;
            if marker.is_live(key) || heap.is_strong_key(key) {
                marker.visit(key);
                marker.visit(datum);
                progressed = true;
            } else {
                kept.push(tv);
            }
        }
        marker.drain();
        marker.pending.append(&mut kept);
        if !progressed {
            break;
        }
    }
    let unretained = std::mem::take(&mut marker.pending);
    let checks = marker.ephemeron_checks;
    let marks = marker.finish();
    for tv in unretained {
        heap.break_ephemeron(tv);
    }
    heap.gc_last_ephemeron_checks = checks;
    marks
}

/// The marking, and the visitor its providers report to.
pub(crate) struct ReferenceMarker<'h> {
    heap: &'h Heap,
    marks: MarkBits,
    /// The addresses of the objects marked.
    marked: FxHashSet<usize>,
    worklist: Vec<TaggedValue>,
    walks: TreeWalks,
    /// The link tables traced, by `Rc` address: a unit's descriptors share
    /// one.
    seen_link_tables: FxHashSet<usize>,
    /// The ephemerons met and not resolved.
    pending: Vec<TaggedValue>,
    ephemeron_checks: u64,
    /// The object being traced, for a check build's owner check of the
    /// payloads it reports ([`trace_host`]).
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    tracing: TaggedValue,
}

impl<'h> ReferenceMarker<'h> {
    /// A marking of `heap`, its own roots reported.
    pub(crate) fn new(heap: &'h Heap) -> Self {
        let mut marker = Self {
            heap,
            marks: MarkBits::begin_marking(heap),
            marked: FxHashSet::default(),
            worklist: Vec::new(),
            walks: TreeWalks::marking(heap),
            seen_link_tables: FxHashSet::default(),
            pending: Vec::new(),
            ephemeron_checks: 0,
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            tracing: TaggedValue::DEAD_SLOT,
        };
        marker.walks.take_entries(&mut marker.marks);
        trace_heap_roots(heap, &mut marker);
        marker
    }

    /// Mark `tv` and queue it to be traced, once; nothing for an immediate,
    /// nor for an immortal object, which holds nothing (5c.5).
    fn visit(&mut self, tv: TaggedValue) {
        let heap = self.heap;
        if tv.is_immediate() || heap.is_immortal(tv) {
            return;
        }
        heap.regions().check_stamp(tv.to_word());
        if !self.marked.insert(Address::of_word(tv.to_word()).get()) {
            return;
        }
        // Counted by kind, as a major counts them. A descriptor's bytes are
        // its trace's to report (`Heap::trace_vm_code`).
        let marks = &mut self.marks;
        if tv.is_vector() {
            marks.vectors += 1;
            marks.blocks.1 += super::vector_bytes(heap.vector_len(tv));
        } else if tv.is_string() {
            marks.strings += 1;
            marks.blocks.1 += super::string_bytes(heap.string_char_len(tv));
        } else if tv.is_closure() {
            marks.blocks.0 += 1;
            marks.blocks.1 += heap.closure_size(tv);
        } else if heap.is_vm_code(tv) {
            marks.code.0 += 1;
        } else if !tv.is_pair() {
            marks.blocks.0 += 1;
            marks.blocks.1 += heap.block_object_size(tv);
        }
        self.worklist.push(tv);
    }

    fn visit_word(&mut self, word: Word) {
        // SAFETY: a provider's word, which its contract says core made: an
        // immediate, or a reference to an object of this heap.
        self.visit(unsafe { TaggedValue::from_word(word) });
    }

    /// Whether `tv` is live whatever holds it as a key: no object, one that
    /// is immortal, or one marked already.
    fn is_live(&self, tv: TaggedValue) -> bool {
        tv.is_immediate()
            || self.heap.is_immortal(tv)
            || (self.marked).contains(&Address::of_word(tv.to_word()).get())
    }

    /// Trace what was queued, the heap's objects and the walk state's
    /// structures, until neither has work.
    fn drain(&mut self) {
        loop {
            if let Some(tv) = self.worklist.pop() {
                let heap = self.heap;
                trace_children(self, heap, tv);
            } else if !CoreModel::drain_walks(self) {
                break;
            }
        }
    }

    /// The marks, for [`Heap::sweep`].
    pub(crate) fn finish(mut self) -> MarkBits {
        self.drain();
        self.marks.judge = Judge::Reference(self.marked);
        self.marks.frame_bytes += self.walks.take_frame_bytes();
        self.marks.watch = self.walks.take_watch();
        self.walks.give_entries_back(&mut self.marks);
        self.marks
    }
}

impl ObjectEdges for ReferenceMarker<'_> {
    fn value(&mut self, tv: TaggedValue) {
        self.visit(tv);
    }

    fn payload(&mut self, bytes: usize) {
        self.marks.live_payload += bytes;
    }

    fn scope_set(&mut self, index: usize) {
        self.walks.note_scope_set(index);
    }

    fn source(&mut self, index: usize) {
        self.walks.note_source(index);
    }

    fn link_table(&mut self, links: &Rc<LinkTable>) {
        let first = self.seen_link_tables.insert(Rc::as_ptr(links) as usize);
        // The positive control's switch passes over the table's entries, as
        // a major's trace does (#836, `test_switches::SkipLinkEntries`).
        if first && !crate::test_switches::skip_link_entries() {
            links.trace(self);
        }
    }

    /// Left for the rounds; a broken one holds nothing.
    fn ephemeron_pair(&mut self, tv: TaggedValue, pair: Option<(TaggedValue, TaggedValue)>) {
        if pair.is_some() {
            self.pending.push(tv);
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

// SAFETY: (1) it stores into no slot: it loads each word and marks what it
// loaded; (2) `walks` answers its own field; (3) `heap` answers the
// `&'h Heap` its marking holds, which outlives the visitor and so every
// report, which no `&mut Heap` can coexist with, and whose objects are the
// ones the reported words name: marking is of that heap's roots.
unsafe impl GcSlotVisitor<CoreModel> for ReferenceMarker<'_> {
    fn slot(&mut self, slot: &HeapSlot) {
        self.visit_word(slot.load());
    }

    fn pinned(&mut self, word: Word) {
        self.visit_word(word);
    }

    fn host(&mut self, id: HostId) {
        let heap = self.heap;
        trace_host(self, heap, id);
    }

    /// Both strongly, which can only keep alive: a provider's report of one,
    /// as a major takes it.
    fn ephemeron(&mut self, _ephemeron: Address, key: &HeapSlot, datum: &HeapSlot) {
        self.visit_word(key.load());
        self.visit_word(datum.load());
    }

    fn walks(&mut self) -> &mut TreeWalks {
        &mut self.walks
    }

    fn heap(&self) -> Option<&Heap> {
        Some(self.heap)
    }
}
