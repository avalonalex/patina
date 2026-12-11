//! The marker of a major collection (GC stage 5a.6, #1053; `PRD/GC_PRD.md`
//! §9.1, §9.3): it marks every object of the small-object space reachable
//! from the words it is shown, through the layout table, with a bounded
//! stack.
//!
//! **Order.** An object is marked before it is pushed, so a scan pushes it
//! at most once, and a child that is an immediate, outside the space or
//! marked already is never pushed; a rescan (below) visits every object of
//! its block the epoch marked again. Scanning an object continues with its first
//! child marked by the scan and pushes the others: a pair's first child is
//! its car, so a pair pushes its cdr and continues with its car, and the
//! stack is bounded by how deep cars nest, not by how long a list is. A
//! tail of values longer than [`CHUNK`] words is scanned [`CHUNK`] words at
//! a time, the rest of it one range entry on the stack.
//!
//! **Overflow** (decision 6 of 5a.6's plan on #1053). The stack holds at
//! most its cap (decision 7: `max(1 MiB, committed block bytes / 32)` of
//! entries, grown on demand, so that 300 heaps alive at once reserve
//! nothing). An object that would pass the cap is already marked, so it is
//! set aside instead: its block's `RESCAN` flag is set, and the block joins
//! the rescan list only where the flag went from 0 to 1. Once the stack is
//! empty the marker takes a flagged block, clears its flag before it scans
//! it, and traces every object of it the epoch marked, by its start bytes,
//! each to the first `END` at or after its start; an object marked during
//! the rescan that overflows again sets the flag again, and the block is
//! rescanned again. When the stack and the rescan list are both empty, the
//! walk state is drained ([`ObjectModel::drain_walks`]); the marking ends
//! when all three are.
//!
//! **A rescan has no reference, so no tag** (decision 5). A start granule
//! whose word 0 is a header with a type code the table knows is that kind's
//! object, its extent validated as `object_at` validates one (its size for
//! the header, inside the block, `Regions::span_of`); any other is a
//! headerless one, each of whose words to the `END` is traced as a value,
//! which `LayoutTable::new` makes exact until 5c: a headerless kind holds
//! only value and fixnum words. A stale word (decision 3) may have marked a
//! granule whose word 0 only looks like a header, or planted an `END`
//! inside a live object; the rescan still reads nothing outside the block,
//! and it traces a live headered object to its header's extent.
//!
//! **What each role does** (decision 4: ephemerons and host payloads wait
//! for 5a.7): a value, and an ephemeron's key and datum, are marked
//! strongly; a host id, and a host field's word, are recorded
//! ([`Marker::hosts`]), their edges traced by no one yet, which is why
//! `MarkRegion::major` (PR 3) reports its marking incomplete; a header, a
//! fixnum, a link, a raw word and a pointer-free kind's tail are never read
//! as references.

use crate::host::HostId;
use crate::layout::{FieldRole, GRANULE, ObjectModel, TailRole};
use crate::meta::{END, HASH_MOVED, STATE};
use crate::slot::HeapSlot;
use crate::space::blocks::{BlockIndex, GRANULES_PER_BLOCK, block_flags};
use crate::space::mark::{HEADER_LOW, ObjSpan, is_reference};
use crate::space::sos::Spaces;
use crate::visit::SlotVisitor;
use crate::word::{Address, Word};

/// The words of a tail of values a scan takes at a time: a longer tail is
/// scanned in chunks, its rest one range entry (§9.3).
pub(crate) const CHUNK: u32 = 256;

/// The least the stack's cap is, in bytes: 1 MiB (decision 7).
const CAP_FLOOR_BYTES: usize = 1 << 20;

/// What the marker counted in one marking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkCounts {
    /// Objects it marked.
    pub marked_objects: u64,
    /// The granules of those objects.
    pub marked_granules: u64,
    /// The most entries the stack held at once.
    pub stack_peak: usize,
    /// Objects set aside because the stack was at its cap.
    pub overflows: u64,
    /// Blocks rescanned.
    pub rescanned_blocks: u64,
    /// The granules the rescans walked: 2048 a block.
    pub rescanned_granules: u64,
    /// Words of a reference's tag that validation refused
    /// ([`Regions::object_at`](crate::space::Regions)): outside the space,
    /// on a free block, or with a header the table does not know.
    pub refused_words: u64,
}

/// One entry of the mark stack.
#[derive(Clone, Copy, Debug)]
enum Entry {
    /// An object marked and not yet scanned.
    Object(ObjSpan),
    /// The rest of an object's tail of values, from word `next` of it.
    Range { span: ObjSpan, next: u32 },
}

/// The stack's cap in entries for spaces that have committed `blocks`
/// blocks: `max(1 MiB, their bytes / 32)` of entries (decision 7).
pub(crate) fn default_cap(blocks: u32) -> usize {
    let bytes = (blocks as usize * crate::space::blocks::BLOCK / 32).max(CAP_FLOOR_BYTES);
    bytes / size_of::<Entry>()
}

/// The marker of one major collection over `spaces`, at the epoch
/// [`Spaces::begin_major`] set. It is shown words as a [`SlotVisitor`],
/// marks what they reach as it goes, and [`Self::drain`] finishes the
/// marking.
pub(crate) struct Marker<'a, M: ObjectModel> {
    spaces: &'a Spaces,
    walks: &'a mut M::Walks,
    stack: Vec<Entry>,
    cap: usize,
    rescan: Vec<BlockIndex>,
    counts: MarkCounts,
    host_ids: Vec<HostId>,
    host_words: Vec<Word>,
}

impl<'a, M: ObjectModel> Marker<'a, M> {
    /// A marker over `spaces`, draining `walks`, with the default cap.
    pub(crate) fn new(spaces: &'a Spaces, walks: &'a mut M::Walks) -> Self {
        let cap = default_cap(spaces.pool().committed_blocks());
        Self::with_cap(spaces, walks, cap)
    }

    /// A marker with a cap of `cap` entries, at least 1: the tests' small
    /// caps, which make it overflow.
    pub(crate) fn with_cap(spaces: &'a Spaces, walks: &'a mut M::Walks, cap: usize) -> Self {
        assert!(cap >= 1, "a mark stack of no entries");
        Self {
            spaces,
            walks,
            stack: Vec::new(),
            cap,
            rescan: Vec::new(),
            counts: MarkCounts::default(),
            host_ids: Vec::new(),
            host_words: Vec::new(),
        }
    }

    /// What it has counted so far.
    pub(crate) fn counts(&self) -> MarkCounts {
        self.counts
    }

    /// The host payloads it was shown, recorded for 5a.7's fixpoint, which
    /// traces their edges: the ids a trace reported ([`SlotVisitor::host`]),
    /// and the raw words of the host fields of the objects it scanned. A
    /// rescan scans an object again, so a word may be recorded more than
    /// once: 5a.7 takes each once.
    pub(crate) fn hosts(&self) -> (&[HostId], &[Word]) {
        (&self.host_ids, &self.host_words)
    }

    /// Finish the marking: scan the stack until it is empty, then rescan a
    /// flagged block, then drain the walk state, until none of the three
    /// has work.
    pub(crate) fn drain(&mut self) {
        loop {
            self.drain_stack();
            if let Some(block) = self.rescan.pop() {
                self.rescan_block(block);
                continue;
            }
            if M::drain_walks(self) {
                continue;
            }
            break;
        }
    }

    /// Mark what `word` names, and answer it where it has words to scan:
    /// `None` for an immediate, a word validation refuses, an object marked
    /// already, or one with nothing to visit.
    fn mark(&mut self, word: Word) -> Option<ObjSpan> {
        if !is_reference(word) {
            return None;
        }
        let spaces = self.spaces;
        let Some(span) = spaces.regions().object_at(M::LAYOUT, word) else {
            self.counts.refused_words += 1;
            return None;
        };
        if !spaces.mark_object(span.start, span.granules) {
            return None;
        }
        self.counts.marked_objects += 1;
        self.counts.marked_granules += span.granules as u64;
        (!M::LAYOUT.kind(span.kind).is_pointer_free()).then_some(span)
    }

    /// Mark `word`, a value a visitor was shown, and push it to be scanned.
    fn root(&mut self, word: Word) {
        if let Some(span) = self.mark(word) {
            self.push(Entry::Object(span));
        }
    }

    /// Push `entry`, or set its object aside where the stack is at its cap.
    fn push(&mut self, entry: Entry) {
        if self.stack.len() < self.cap {
            if self.stack.len() == self.stack.capacity() {
                // Doubled, but never past the cap.
                let more = self.stack.len().max(64).min(self.cap - self.stack.len());
                self.stack.reserve_exact(more);
            }
            self.stack.push(entry);
            self.counts.stack_peak = self.counts.stack_peak.max(self.stack.len());
            return;
        }
        let block = match entry {
            Entry::Object(span) | Entry::Range { span, .. } => span.block,
        };
        self.counts.overflows += 1;
        let entry = self.spaces.regions().entry(block);
        let flags = entry.flags();
        if flags & block_flags::RESCAN == 0 {
            entry.set_flags(flags | block_flags::RESCAN);
            self.rescan.push(block);
        }
    }

    /// A child word of an object being scanned: marked, and kept in `first`
    /// where it is the first the scan marked, to be continued with, or
    /// pushed.
    fn child(&mut self, word: Word, first: &mut Option<ObjSpan>) {
        if let Some(span) = self.mark(word) {
            if first.is_none() {
                *first = Some(span);
            } else {
                self.push(Entry::Object(span));
            }
        }
    }

    /// Scan entries off the stack, each with its continuations, until it is
    /// empty.
    fn drain_stack(&mut self) {
        while let Some(entry) = self.stack.pop() {
            let mut next = self.scan(entry);
            while let Some(span) = next {
                next = self.scan(Entry::Object(span));
            }
        }
    }

    /// Scan `entry`'s words by its kind's roles, and answer the first child
    /// it marked, which the caller continues with.
    fn scan(&mut self, entry: Entry) -> Option<ObjSpan> {
        let regions = self.spaces.regions();
        let (span, from) = match entry {
            Entry::Object(span) => (span, None),
            Entry::Range { span, next } => (span, Some(next)),
        };
        let kind = M::LAYOUT.kind(span.kind);
        let mut first = None;
        if from.is_none() {
            for field in kind.fields {
                debug_assert!(
                    field.offset as usize + 8 <= span.granules as usize * GRANULE,
                    "{field:?} of {span:?}: every span is validated against its kind"
                );
                let at = Address::new(span.start.get() + field.offset as usize);
                match field.role {
                    FieldRole::Value | FieldRole::EphemeronKey | FieldRole::EphemeronDatum => {
                        self.child(regions.slot(at).load(), &mut first);
                    }
                    FieldRole::Host => self.host_words.push(regions.slot(at).load()),
                    FieldRole::Header | FieldRole::Fixnum | FieldRole::Link | FieldRole::Raw => {}
                }
            }
        }
        if let Some(tail) = kind.tail
            && tail.role == TailRole::Values
        {
            // The header's length, held to the extent: a word past the
            // object is never read.
            let room = (span.granules as usize * GRANULE).saturating_sub(tail.offset as usize) / 8;
            let length = (regions.slot(span.start).load().raw() >> 16).min(room as u64) as u32;
            let start = from.unwrap_or(0);
            let end = length.min(start.saturating_add(CHUNK));
            if end < length {
                self.push(Entry::Range { span, next: end });
            }
            for k in start..end {
                let at = Address::new(span.start.get() + tail.offset as usize + 8 * k as usize);
                self.child(regions.slot(at).load(), &mut first);
            }
        }
        first
    }

    /// Rescan `block`: its flag cleared first, then every object of it the
    /// epoch marked traced, by its start bytes, the stack drained after
    /// each.
    fn rescan_block(&mut self, block: BlockIndex) {
        let spaces = self.spaces;
        let regions = spaces.regions();
        let entry = regions.entry(block);
        entry.set_flags(entry.flags() & !block_flags::RESCAN);
        self.counts.rescanned_blocks += 1;
        self.counts.rescanned_granules += GRANULES_PER_BLOCK as u64;
        let epoch = spaces.epoch().get();
        let base = regions.block_addr(block).get();
        let meta = regions.block_meta(block);
        let mut g = 0;
        while g < GRANULES_PER_BLOCK {
            if meta[g].load() & STATE != epoch {
                g += 1;
                continue;
            }
            // `mark_object` set the `END`; with none, nothing past here is
            // an object the marker made.
            let Some(k) = meta[g..].iter().position(|m| m.load() & END != 0) else {
                break;
            };
            let start = Address::new(base + g * GRANULE);
            let header = regions.slot(start).load().raw();
            // A header names a kind, whose extent is validated as
            // `object_at` validates one: its size for the header, inside the
            // block. Nothing else about the start is trusted: a stale word
            // may have marked a granule whose word 0 only looks like a
            // header, or planted an `END` inside a live object.
            let headered = (header & 0xFF == HEADER_LOW)
                .then(|| M::LAYOUT.kind_by_type_code((header >> 8) as u8))
                .flatten()
                .and_then(|kind| regions.span_of(M::LAYOUT, kind, header >> 16, start, block));
            match headered {
                Some(span) => self.push(Entry::Object(span)),
                None => {
                    // Every word to the `END` but a moved hash's trailing
                    // granule, raw.
                    let mut words = (k + 1) * 2;
                    if meta[g].load() & HASH_MOVED != 0 {
                        words -= 2;
                    }
                    let mut first = None;
                    for w in 0..words {
                        let word = regions.slot(Address::new(start.get() + 8 * w)).load();
                        self.child(word, &mut first);
                    }
                    if let Some(span) = first {
                        self.push(Entry::Object(span));
                    }
                }
            }
            self.drain_stack();
            // Past the `END`, never past a header's extent: a start a
            // stale word marked inside it is still traced.
            g += k + 1;
        }
    }
}

// SAFETY: (1) it stores into no slot, so each holds the word it held; (2)
// `walks` answers the state it was made with, which `MarkRegion::major` (PR
// 3) is lent; (3) it lends no heap (`heap` is the provided `None`).
unsafe impl<M: ObjectModel> SlotVisitor<M> for Marker<'_, M> {
    fn slot(&mut self, slot: &HeapSlot) {
        self.root(slot.load());
    }

    fn pinned(&mut self, word: Word) {
        self.root(word);
    }

    fn host(&mut self, id: HostId) {
        self.host_ids.push(id);
    }

    /// Strong until 5a.7's fixpoint (decision 4).
    fn ephemeron(&mut self, _: Address, key: &HeapSlot, datum: &HeapSlot) {
        self.root(key.load());
        self.root(datum.load());
    }

    fn walks(&mut self) -> &mut M::Walks {
        self.walks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ObjectModel;
    use crate::layout::KindLayout;
    use crate::reservation::Reservation;
    use crate::space::blocks::MEDIUM_MAX;
    use crate::space::sos::{BumpBuffer, LocalAllocator};
    use crate::test_model::{
        Bytes, Cell, CodeDesc, Cont, Ephemeron, Flonum, HostHandle, Str, TestModel, Vector,
        init_headered, init_pair,
    };
    use crate::vm::VecBacked;

    const PAIR: u8 = 0b0100;
    const VECTOR: u8 = 0b0110;
    const STR: u8 = 0b1100;
    const BYTES: u8 = 0b1110;
    const OTHER: u8 = 0b1111;

    /// A fixnum, which no marker follows.
    fn fixnum(n: u64) -> Word {
        Word::from_raw(n << 3)
    }

    /// The tests' heap: spaces of 2 MiB and one allocator.
    struct Heap {
        spaces: Spaces,
        buf: BumpBuffer,
        l: LocalAllocator,
    }

    impl Heap {
        fn new() -> Self {
            Self::of(2 << 20)
        }

        fn of(size: usize) -> Self {
            let reservation = Reservation::new_in(Box::new(VecBacked), size, size).unwrap();
            Self {
                spaces: Spaces::new(reservation).unwrap(),
                buf: BumpBuffer::default(),
                l: LocalAllocator::default(),
            }
        }

        fn pair(&self, car: Word, cdr: Word) -> Word {
            let p = self.spaces.alloc_small(&self.buf, &self.l, 16);
            // SAFETY: 16 new bytes of the spaces' data, unread.
            unsafe { init_pair(p, car, cdr) };
            Word::from_raw(p.addr().get() as u64 | PAIR as u64)
        }

        /// A new headered object of `kind` with a tail of `len`, every word
        /// past its header fixnum 0.
        fn headered(&self, kind: KindLayout, tag: u8, len: usize) -> Word {
            let bytes = kind.size_for(len).unwrap();
            let p = if bytes > MEDIUM_MAX {
                self.spaces.alloc_slow(&self.buf, &self.l, bytes)
            } else {
                self.spaces.alloc_small(&self.buf, &self.l, bytes)
            };
            // SAFETY: `bytes` new bytes of the spaces' data, unread.
            unsafe { init_headered(p, kind.id, len) };
            Word::from_raw(p.addr().get() as u64 | tag as u64)
        }

        fn vector(&self, elements: &[Word]) -> Word {
            let v = self.headered(Vector::LAYOUT, VECTOR, elements.len());
            for (k, &e) in elements.iter().enumerate() {
                self.set(v, 1 + k, e);
            }
            v
        }

        /// Store `value` in word `k` of the object `object` names.
        fn set(&self, object: Word, k: usize, value: Word) {
            let at = Address::new((object.raw() & !15) as usize + 8 * k);
            self.spaces.regions().slot(at).store(value);
        }

        fn get(&self, object: Word, k: usize) -> Word {
            let at = Address::new((object.raw() & !15) as usize + 8 * k);
            self.spaces.regions().slot(at).load()
        }

        fn start(&mut self) {
            let (buf, l) = (&self.buf, &self.l);
            self.spaces.begin_major(&[(buf, l)]);
        }

        /// Begin a major and mark from `roots` with a stack of `cap`
        /// entries (the default where `None`).
        fn mark(&mut self, roots: &[Word], cap: Option<usize>) -> MarkCounts {
            self.mark_hosts(roots, cap).0
        }

        /// [`Self::mark`], answering the host records too.
        fn mark_hosts(
            &mut self,
            roots: &[Word],
            cap: Option<usize>,
        ) -> (MarkCounts, Vec<HostId>, Vec<Word>) {
            self.start();
            let mut walks = ();
            let mut marker = match cap {
                Some(cap) => Marker::<TestModel>::with_cap(&self.spaces, &mut walks, cap),
                None => Marker::<TestModel>::new(&self.spaces, &mut walks),
            };
            for &root in roots {
                marker.pinned(root);
            }
            marker.drain();
            assert!(
                marker.stack.capacity() <= marker.cap,
                "the stack grew past its cap"
            );
            let counts = marker.counts();
            let (ids, words) = marker.hosts();
            let hosts = (ids.to_vec(), words.to_vec());
            let regions = self.spaces.regions();
            for b in 0..self.spaces.pool().committed_blocks() {
                let flags = regions.entry(BlockIndex::new(b)).flags();
                assert_eq!(flags & block_flags::RESCAN, 0, "block {b} left flagged");
            }
            (counts, hosts.0, hosts.1)
        }

        /// The granules the spaces have committed.
        fn committed_granules(&self) -> u64 {
            self.spaces.pool().committed_blocks() as u64 * GRANULES_PER_BLOCK as u64
        }

        fn marked(&self, object: Word) -> bool {
            let at = Address::new((object.raw() & !15) as usize);
            self.spaces.regions().meta(at).load() & STATE == self.spaces.epoch().get()
        }
    }

    #[test]
    fn a_long_list_is_marked_with_one_entry_on_the_stack() {
        let mut heap = Heap::new();
        let n = if cfg!(miri) { 300 } else { 10_000 };
        let mut list = Word::from_raw(0);
        let mut cells = Vec::new();
        for k in 0..n {
            list = heap.pair(fixnum(k), list);
            cells.push(list);
        }
        let counts = heap.mark(&[list], None);
        assert!(cells.iter().all(|&c| heap.marked(c)));
        assert_eq!(counts.marked_objects, n);
        assert_eq!(counts.marked_granules, n);
        assert!(counts.stack_peak <= 1, "{counts:?}");
        assert_eq!((counts.overflows, counts.refused_words), (0, 0));
    }

    #[test]
    fn a_list_nested_through_its_cars_is_marked_with_one_entry_too() {
        let mut heap = Heap::new();
        let n = if cfg!(miri) { 300 } else { 10_000 };
        let mut nest = fixnum(0);
        for _ in 0..n {
            nest = heap.pair(nest, Word::from_raw(0));
        }
        let counts = heap.mark(&[nest], None);
        assert_eq!(counts.marked_objects, n);
        assert!(counts.stack_peak <= 1, "{counts:?}");
    }

    #[test]
    fn what_no_root_reaches_stays_unmarked() {
        let mut heap = Heap::new();
        let kept = heap.pair(fixnum(1), fixnum(2));
        let lost = heap.pair(kept, fixnum(3));
        let root = heap.vector(&[kept, fixnum(4)]);
        let counts = heap.mark(&[root], None);
        assert!(heap.marked(root) && heap.marked(kept));
        assert!(!heap.marked(lost));
        assert_eq!(counts.marked_objects, 2);
    }

    #[test]
    fn a_tail_longer_than_a_chunk_is_scanned_in_chunks() {
        let mut heap = Heap::new();
        let n = CHUNK as usize * 3 + 7;
        let elements: Vec<Word> = (0..n)
            .map(|k| heap.pair(fixnum(k as u64), fixnum(0)))
            .collect();
        let v = heap.vector(&elements);
        let counts = heap.mark(&[v], None);
        assert!(elements.iter().all(|&e| heap.marked(e)));
        assert_eq!(counts.marked_objects, n as u64 + 1);
        // Each chunk pushes its rest, beside the pairs it pushes.
        assert!(counts.stack_peak <= CHUNK as usize + 1, "{counts:?}");
    }

    #[test]
    fn a_stack_of_one_entry_overflows_rescans_and_marks_all_the_same() {
        // A full binary tree of pairs: each pair pushes one child, so a
        // stack of one overflows at every second level.
        let mut heap = Heap::new();
        let depth = if cfg!(miri) { 6 } else { 11 };
        let mut level = vec![fixnum(0); 1 << depth];
        let mut all = Vec::new();
        while level.len() > 1 {
            level = level
                .chunks(2)
                .map(|two| heap.pair(two[0], two[1]))
                .collect();
            all.extend(&level);
        }
        let root = level[0];
        let wide: Vec<Word> = (0..CHUNK as usize + 9)
            .map(|_| heap.pair(root, fixnum(0)))
            .collect();
        let v = heap.vector(&wide);
        all.extend(&wide);
        all.push(v);
        let counts = heap.mark(&[v], Some(1));
        assert!(all.iter().all(|&o| heap.marked(o)));
        assert_eq!(counts.marked_objects, all.len() as u64);
        assert!(
            counts.overflows > 0 && counts.rescanned_blocks > 0,
            "{counts:?}"
        );
        assert_eq!(counts.stack_peak, 1);
        assert_eq!(
            counts.rescanned_granules,
            counts.rescanned_blocks * GRANULES_PER_BLOCK as u64
        );
        // A block whose own rescan overflowed is flagged and rescanned
        // again: more rescans than blocks.
        let blocks = u64::from(heap.spaces.pool().committed_blocks());
        assert!(
            counts.rescanned_blocks > blocks,
            "{counts:?}, {blocks} blocks"
        );
    }

    #[test]
    fn words_no_kind_reads_as_a_reference_are_not_followed() {
        let mut heap = Heap::new();
        let targets: Vec<Word> = (0..6).map(|k| heap.pair(fixnum(k), fixnum(0))).collect();
        // A string's and a bytevector's units, a flonum's bits, a code
        // descriptor's raw words and fixnums, an ephemeron's link.
        let string = heap.headered(Str::LAYOUT, STR, 2);
        heap.set(string, 1, targets[0]);
        let bytes = heap.headered(Bytes::LAYOUT, BYTES, 8);
        heap.set(bytes, 1, targets[1]);
        let flonum = heap.headered(Flonum::LAYOUT, OTHER, 0);
        heap.set(flonum, 1, targets[2]);
        let code = heap.headered(CodeDesc::LAYOUT, OTHER, 1);
        for k in 1..=5 {
            heap.set(code, k, targets[3]);
        }
        heap.set(code, 6, targets[4]);
        let ephemeron = heap.headered(Ephemeron::LAYOUT, OTHER, 0);
        heap.set(ephemeron, 3, targets[5]);
        let roots = [string, bytes, flonum, code, ephemeron];
        let counts = heap.mark(&roots, None);
        assert!(roots.iter().all(|&r| heap.marked(r)));
        let marked: Vec<bool> = targets.iter().map(|&t| heap.marked(t)).collect();
        // Only the code descriptor's constant, in its tail of values.
        assert_eq!(marked, [false, false, false, false, true, false]);
        assert_eq!(counts.marked_objects, roots.len() as u64 + 1);
    }

    #[test]
    fn an_ephemeron_is_strong_and_host_words_are_recorded_until_5a_7() {
        let mut heap = Heap::new();
        let (key, datum) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
        );
        let ephemeron = heap.headered(Ephemeron::LAYOUT, OTHER, 0);
        heap.set(ephemeron, 1, key);
        heap.set(ephemeron, 2, datum);
        heap.set(ephemeron, 3, fixnum(0));
        let host = heap.headered(HostHandle::LAYOUT, OTHER, 0);
        let decoy = heap.pair(fixnum(3), fixnum(0));
        heap.set(host, 1, decoy);
        let cell = heap.headered(Cell::LAYOUT, OTHER, 0);
        heap.set(cell, 1, host);
        let (_, ids, words) = heap.mark_hosts(&[ephemeron, cell], None);
        assert!(
            [ephemeron, key, datum, host, cell]
                .iter()
                .all(|&o| heap.marked(o))
        );
        // The marker leaves the ephemeron's link word at fixnum 0 (the
        // contract's fourth clause).
        assert_eq!(heap.get(ephemeron, 3), fixnum(0));
        // The host field's word is recorded, not followed.
        assert!(!heap.marked(decoy));
        assert_eq!((ids, words), (vec![], vec![decoy]));
        // A trace's report of an id is recorded as it came.
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        let id = HostId::from_parts(7, crate::host::Generation::default());
        marker.host(id);
        assert_eq!(marker.hosts(), (&[id][..], &[][..]));
    }

    /// A provider's report of an ephemeron's key and datum marks both,
    /// until 5a.7's fixpoint.
    #[test]
    fn a_reported_ephemeron_s_key_and_datum_are_both_marked() {
        let mut heap = Heap::new();
        let (key, datum) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
        );
        let holder = heap.vector(&[key, datum]);
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        let base = (holder.raw() & !15) as usize;
        let regions = heap.spaces.regions();
        let (k, d) = (
            regions.slot(Address::new(base + 8)),
            regions.slot(Address::new(base + 16)),
        );
        marker.ephemeron(Address::new(base), k, d);
        marker.drain();
        assert_eq!(marker.counts().marked_objects, 2);
        assert!(heap.marked(key) && heap.marked(datum) && !heap.marked(holder));
    }

    #[test]
    fn forged_and_immediate_roots_mark_nothing_and_forged_ones_are_counted() {
        let mut heap = Heap::new();
        let pair = heap.pair(fixnum(0), fixnum(0));
        let inside = Word::from_raw(pair.raw() + 8);
        let counts = heap.mark(
            &[
                fixnum(7),
                Word::from_raw(0),
                Word::from_raw(0x1234_5674),
                inside,
            ],
            None,
        );
        assert!(!heap.marked(pair));
        assert_eq!(counts.marked_objects, 0);
        assert_eq!(counts.refused_words, 2);
    }

    /// A rescan reads a headerless object by its granules, and a moved
    /// hash's trailing granule is not a value.
    #[test]
    fn a_rescan_skips_a_moved_hash_s_granule() {
        let mut heap = Heap::new();
        let decoy = heap.pair(fixnum(0), fixnum(0));
        let child = heap.pair(fixnum(1), fixnum(0));
        let first = heap.pair(child, fixnum(0));
        let only = heap.pair(fixnum(2), fixnum(0));
        let p = heap.spaces.alloc_small(&heap.buf, &heap.l, 32);
        // SAFETY: 32 new bytes of the spaces' data, unread.
        unsafe { init_pair(p, only, fixnum(0)) };
        let moved = Word::from_raw(p.addr().get() as u64 | PAIR as u64);
        heap.set(moved, 2, decoy);
        heap.set(moved, 3, decoy);
        let at = Address::new(p.addr().get());
        heap.spaces.regions().meta(at).fetch_or(HASH_MOVED);
        // The second root passes a cap of one, so its block is rescanned.
        let counts = heap.mark(&[first, moved], Some(1));
        assert!(counts.rescanned_blocks > 0, "{counts:?}");
        // Its car, which only the rescan reads, is marked; the hash's
        // granule is not followed.
        assert!(heap.marked(moved) && heap.marked(child) && heap.marked(only));
        assert!(!heap.marked(decoy));
    }

    /// A stale word that marks a granule inside a live vector plants an
    /// `END` there; the rescan still traces the vector to its header's
    /// extent.
    #[test]
    fn a_rescan_takes_a_header_s_extent_past_a_stale_end() {
        let mut heap = Heap::new();
        let child = heap.pair(fixnum(1), fixnum(0));
        let first = heap.pair(child, fixnum(0));
        let elements: Vec<Word> = (0..7).map(|k| heap.pair(fixnum(k), fixnum(0))).collect();
        let v = heap.vector(&elements);
        let stale = Word::from_raw(((v.raw() & !15) + 16) | PAIR as u64);
        // `v` passes a cap of one, so only the rescan scans it.
        let counts = heap.mark(&[first, v, stale], Some(1));
        assert!(counts.rescanned_blocks > 0, "{counts:?}");
        assert!(elements.iter().all(|&e| heap.marked(e)));
    }

    /// A model whose walk state holds words, each reported pinned when the
    /// marker drains it, as core's walks report what an `Rc` they took
    /// holds. Its pair is `TestModel`'s, on the same tag.
    mod walk_model {
        use crate::visit::{SlotVisitor, WalkState};
        use crate::word::Word;

        #[derive(Default)]
        pub(super) struct Queue {
            pub(super) words: Vec<Word>,
            pub(super) drains: usize,
        }

        impl WalkState<WalkModel> for Queue {
            fn drain<V: SlotVisitor<WalkModel> + ?Sized>(visitor: &mut V) -> bool {
                let Some(word) = visitor.walks().words.pop() else {
                    return false;
                };
                visitor.walks().drains += 1;
                visitor.pinned(word);
                true
            }
        }

        crate::declare_layouts! {
            pub(super) model WalkModel;
            pub(super) table WALK_TABLE;
            walks: Queue;
            kind WalkPair = 0 {
                tag: 0b0100,
                fields { car: value, cdr: value }
            }
        }
    }

    /// The walk state is drained once the stack and the rescans are empty,
    /// and what it reports is marked and scanned like a root's.
    #[test]
    fn what_only_the_walk_state_holds_is_marked() {
        let mut heap = Heap::new();
        let rooted = heap.pair(fixnum(0), fixnum(0));
        let deeper = heap.pair(fixnum(1), fixnum(0));
        let walked = heap.pair(deeper, fixnum(0));
        let also = heap.pair(fixnum(2), fixnum(0));
        heap.start();
        let mut walks = walk_model::Queue {
            words: vec![walked, also],
            drains: 0,
        };
        let mut marker = Marker::<walk_model::WalkModel>::with_cap(&heap.spaces, &mut walks, 1);
        marker.pinned(rooted);
        marker.drain();
        assert_eq!(marker.counts().marked_objects, 4);
        drop(marker);
        assert!(
            [rooted, walked, deeper, also]
                .iter()
                .all(|&o| heap.marked(o))
        );
        assert_eq!((walks.words.len(), walks.drains), (0, 2));
    }

    #[test]
    fn a_word_reached_twice_is_marked_once() {
        let mut heap = Heap::new();
        let shared = heap.pair(fixnum(0), fixnum(0));
        let a = heap.pair(shared, shared);
        let counts = heap.mark(&[a, shared, a], None);
        assert_eq!(counts.marked_objects, 2);
    }

    /// A small generator for the property test, with no dependency.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            (self.next() >> 33) % n
        }
    }

    /// Stale words over garbage (decision 3 of 5a.6's plan on #1053): the
    /// payloads of 8 KiB bytevectors hold real headers of every code, raw
    /// words and references of every tag into the garbage, and the roots
    /// name granules inside it. Marking at small caps, which rescans, never
    /// panics (an extent the rescan trusted from word 0 read past the
    /// block, and underflowed a tail's room) and never leaves a flag set.
    #[test]
    fn stale_words_over_garbage_never_panic_at_any_cap() {
        let rounds = if cfg!(miri) { 1 } else { 30 };
        let codes = [1u64, 40, 41, 42, 43, 44, 45, 46, 47];
        for round in 0..rounds {
            for cap in [1, 2, 8] {
                let mut rng = Lcg(round * 31 + cap as u64);
                let mut heap = Heap::new();
                let blobs: Vec<Word> = (0..if cfg!(miri) { 2 } else { 12 })
                    .map(|_| heap.headered(Bytes::LAYOUT, BYTES, 8192 - 16))
                    .collect();
                // Half of them pairs': a headerless tag, which validation
                // takes at its word, whatever word 0 holds.
                let aimed = |rng: &mut Lcg| {
                    let blob = blobs[rng.below(blobs.len() as u64) as usize].raw() & !15;
                    let tag = if rng.below(2) == 0 {
                        PAIR as u64
                    } else {
                        rng.below(16)
                    };
                    Word::from_raw((blob + 16 * (1 + rng.below(511))) | tag)
                };
                for &blob in &blobs {
                    for k in 1..1024 {
                        let r = rng.next();
                        // Word 0 of a granule is a header half the time.
                        let pick = if k % 2 == 0 && r & 1 == 0 { 0 } else { r % 4 };
                        let word = match pick {
                            0 => {
                                let length = match (r >> 2) % 3 {
                                    0 => (r >> 8) % 8,
                                    1 => (r >> 8) % 4096,
                                    _ => r >> 16,
                                };
                                let code = codes[((r >> 40) % codes.len() as u64) as usize];
                                Word::from_raw(length << 16 | code << 8 | 0x81)
                            }
                            1 => Word::from_raw(rng.next()),
                            2 => aimed(&mut rng),
                            _ => fixnum(r >> 8),
                        };
                        heap.set(blob, k, word);
                    }
                }
                let roots: Vec<Word> = (0..256).map(|_| aimed(&mut rng)).collect();
                heap.mark(&roots, Some(cap));
            }
        }
    }

    /// The kinds of [`TestModel`] as the property test builds them: the
    /// words of each object that are values, which it links, and the words
    /// it fills with references no marker may follow.
    #[derive(Clone, Copy, Debug)]
    enum Shape {
        Pair,
        Vector(usize),
        Str(usize),
        Bytes(usize),
        Flonum,
        Cell,
        Ephemeron,
        HostHandle,
        CodeDesc(usize),
        Cont(usize),
    }

    impl Shape {
        fn random(rng: &mut Lcg) -> Self {
            let len = |rng: &mut Lcg| {
                let most = if rng.below(8) == 0 { 300 } else { 6 };
                rng.below(most) as usize
            };
            match rng.below(10) {
                0 => Shape::Pair,
                1 => Shape::Vector(len(rng)),
                2 => Shape::Str(len(rng) + 1),
                3 => Shape::Bytes(len(rng) + 1),
                4 => Shape::Flonum,
                5 => Shape::Cell,
                6 => Shape::Ephemeron,
                7 => Shape::HostHandle,
                8 => Shape::CodeDesc(len(rng)),
                _ => Shape::Cont(len(rng)),
            }
        }

        fn build(self, heap: &Heap) -> Word {
            match self {
                Shape::Pair => heap.pair(fixnum(0), fixnum(0)),
                Shape::Vector(n) => heap.headered(Vector::LAYOUT, VECTOR, n),
                Shape::Str(n) => heap.headered(Str::LAYOUT, STR, n),
                Shape::Bytes(n) => heap.headered(Bytes::LAYOUT, BYTES, n),
                Shape::Flonum => heap.headered(Flonum::LAYOUT, OTHER, 0),
                Shape::Cell => heap.headered(Cell::LAYOUT, OTHER, 0),
                Shape::Ephemeron => heap.headered(Ephemeron::LAYOUT, OTHER, 0),
                Shape::HostHandle => heap.headered(HostHandle::LAYOUT, OTHER, 0),
                Shape::CodeDesc(n) => heap.headered(CodeDesc::LAYOUT, OTHER, n),
                Shape::Cont(n) => heap.headered(Cont::LAYOUT, OTHER, n),
            }
        }

        /// (the words that are values, the words no marker follows).
        fn words(self) -> (Vec<usize>, Vec<usize>) {
            let units = |bytes: usize| (1..bytes.div_ceil(16) * 2).collect();
            match self {
                Shape::Pair => (vec![0, 1], vec![]),
                Shape::Vector(n) | Shape::Cont(n) => ((1..=n).collect(), vec![]),
                Shape::Str(n) => (vec![], units(8 + 4 * n)),
                Shape::Bytes(n) => (vec![], units(8 + n)),
                Shape::Flonum | Shape::HostHandle => (vec![], vec![1]),
                Shape::Cell => (vec![1], vec![]),
                Shape::Ephemeron => (vec![1, 2], vec![3]),
                Shape::CodeDesc(n) => ((6..6 + n).collect(), (1..=5).collect()),
            }
        }
    }

    /// Random graphs over all ten kinds, on random roots: what the marker
    /// marks, at every cap, is what a search of the generator's own edges
    /// reaches, and a small cap rescans.
    #[test]
    fn the_marked_set_is_what_a_search_reaches_at_every_cap() {
        let rounds = if cfg!(miri) { 2 } else { 40 };
        let n = if cfg!(miri) { 40 } else { 2000 };
        // Rescans at each small cap, summed over the rounds.
        let mut rescanned = [0; 3];
        for round in 0..rounds {
            for cap in [Some(1), Some(2), Some(8), None] {
                let mut rng = Lcg(round);
                let mut heap = Heap::new();
                let shapes: Vec<Shape> = (0..n).map(|_| Shape::random(&mut rng)).collect();
                let objects: Vec<Word> = shapes.iter().map(|s| s.build(&heap)).collect();
                let mut edges = vec![Vec::new(); n];
                for (i, shape) in shapes.iter().enumerate() {
                    let (values, decoys) = shape.words();
                    for k in values {
                        if rng.below(3) != 0 {
                            let j = rng.below(n as u64) as usize;
                            heap.set(objects[i], k, objects[j]);
                            edges[i].push(j);
                        }
                    }
                    for k in decoys {
                        let j = rng.below(n as u64) as usize;
                        heap.set(objects[i], k, objects[j]);
                    }
                }
                let roots: Vec<usize> = (0..4).map(|_| rng.below(n as u64) as usize).collect();
                let mut reached = vec![false; n];
                let mut work = roots.clone();
                while let Some(i) = work.pop() {
                    if !std::mem::replace(&mut reached[i], true) {
                        work.extend(&edges[i]);
                    }
                }
                let words: Vec<Word> = roots.iter().map(|&i| objects[i]).collect();
                let counts = heap.mark(&words, cap);
                let marked: Vec<bool> = objects.iter().map(|&o| heap.marked(o)).collect();
                assert_eq!(marked, reached, "round {round}, cap {cap:?}");
                let expected = reached.iter().filter(|&&r| r).count() as u64;
                assert_eq!(
                    counts.marked_objects, expected,
                    "round {round}, cap {cap:?}"
                );
                assert_eq!(counts.refused_words, 0);
                if let Some(cap) = cap {
                    assert!(counts.stack_peak <= cap);
                }
                if let Some(k) = [Some(1), Some(2), Some(8)].iter().position(|&c| c == cap) {
                    rescanned[k] += counts.rescanned_blocks;
                }
            }
        }
        // Under Miri the graphs are too small to overflow a cap of 8.
        let must = if cfg!(miri) { 1 } else { 3 };
        assert!(
            rescanned[..must].iter().all(|&r| r > 0),
            "rescans at caps 1, 2, 8: {rescanned:?}"
        );
    }

    /// A list of a million pairs whose cars are pairs (§9.3's case for the
    /// order): at most two entries, and no rescan.
    #[test]
    fn a_million_pair_list_with_heap_cars_peaks_at_two_entries() {
        let n = if cfg!(miri) { 500 } else { 1 << 20 };
        let mut heap = Heap::of(if cfg!(miri) { 2 << 20 } else { 48 << 20 });
        let mut list = Word::from_raw(0);
        for k in 0..n {
            let car = heap.pair(fixnum(k), fixnum(0));
            list = heap.pair(car, list);
        }
        let counts = heap.mark(&[list], None);
        assert_eq!(counts.marked_objects, 2 * n);
        assert!(counts.stack_peak <= 2, "{counts:?}");
        assert_eq!((counts.overflows, counts.rescanned_blocks), (0, 0));
    }

    /// A chain a million deep through its cars, each cdr a pair: at a cap of
    /// 64 the stack holds 64 and the rescans walk at most four times the
    /// heap.
    #[test]
    fn a_million_deep_car_chain_at_a_cap_of_64_rescans_at_most_four_heaps() {
        let n = if cfg!(miri) { 500 } else { 1 << 20 };
        let mut heap = Heap::of(if cfg!(miri) { 2 << 20 } else { 48 << 20 });
        let mut chain = fixnum(0);
        for k in 0..n {
            let cdr = heap.pair(fixnum(k), fixnum(0));
            chain = heap.pair(chain, cdr);
        }
        let counts = heap.mark(&[chain], Some(64));
        assert_eq!(counts.marked_objects, 2 * n);
        assert!(counts.stack_peak <= 64, "{counts:?}");
        assert!(counts.rescanned_blocks > 0, "{counts:?}");
        assert!(
            counts.rescanned_granules <= 4 * heap.committed_granules(),
            "{counts:?}, {} granules",
            heap.committed_granules()
        );
    }

    #[test]
    fn the_default_cap_is_a_megabyte_of_entries_or_a_32nd_of_the_blocks() {
        let entries = |bytes: usize| bytes / size_of::<Entry>();
        assert_eq!(default_cap(0), entries(1 << 20));
        assert_eq!(default_cap(1024), entries(1 << 20));
        let blocks = 4096;
        assert_eq!(
            default_cap(blocks),
            entries(blocks as usize * crate::space::blocks::BLOCK / 32)
        );
        let _ = <TestModel as ObjectModel>::LAYOUT;
    }
}
