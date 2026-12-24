//! Stale-reference checks (#621): in a check build
//! ([`GC_CHECK`](super::GC_CHECK)), a heap reference that outlived its slot
//! panics where it is used, instead of reading as a legal value.
//!
//! Each arena keeps one word per slot. Its low 16 bits are the slot's
//! allocation generation, and [`FREED`] is set while the slot is on the free
//! list:
//! - sweep sets `FREED` and bumps the generation as it frees a slot
//!   ([`SlotChecks::free`]);
//! - the reuse branch of the arena's `alloc_*` clears `FREED`
//!   ([`SlotChecks::reuse`]);
//! - every reference built from an index carries the slot's generation in
//!   `TaggedValue` bits 48–63, which `heap_index` does not read.
//!
//! So a reference matches its slot's word exactly while the slot still holds
//! the object it was made for, and one comparison tells an accessor all it
//! needs: a mismatch with `FREED` set is a use after free, and a mismatch
//! without it is a reference to a slot that has since been freed and reused,
//! which no tombstone or poison can see because the slot holds a legal value
//! again. The marker checks the same word in `GcVisitor::visit`.
//!
//! The word is a freed-slot bitset and a generation table in one `Vec<u32>`,
//! so a check is one plain index and one compare. That matters in an
//! unoptimized build, where every accessor pays it.
//!
//! The stamp is a property of today's encoding: `PRD/GC_PRD.md` replaces it
//! at stage 5 with the poisoning sweep, the quarantine and the heap verifier.
//! In a build without the checks [`SlotChecks`] is zero-sized and every
//! method is an empty inline function, so a plain release build compiles none
//! of this and its values carry no stamp.
//!
//! **Where references are built from an index.** A reference that carried the
//! wrong stamp would be a false positive here, and would break `eq?`, which
//! compares raw bits. An audit of the workspace for every way to build a heap
//! `TaggedValue` from an index or raw bits found these, all in `heap/`:
//! - the four `alloc_*` returns, stamped by [`SlotChecks::reuse`] (a fresh
//!   slot's generation is 0, the unstamped value);
//! - the reference sweep builds for each freed slot, which only
//!   [`SlotChecks::free`] reads, and only for its index;
//! - `TaggedValue::split_flag`, which rebuilds a word that a table packed
//!   with its flag (`with_flag`, the host payload table's owners), stamp
//!   and all.
//!
//! The symbol and core-syntax lookups answer the word their intern table
//! holds, the allocator's (5a.0.7a). The one general way to build a
//! reference from raw bits, `TaggedValue`'s `from_raw`, went with the
//! raw-bits provenance table's prune (#793). The index constructors
//! (`TaggedValue::pair` and the rest) and `split_flag` are crate-private and
//! `unsafe` (5a.0.8c), so no other crate can mint a reference, and a site in
//! this one says why its word names its object. Every copy of a value carries the
//! same stamp, so the consumers of raw bits — `eq?`/`eqv?`/`equal?`'s fast
//! paths, identity hashing (which hashes the index), the datum writer's
//! labels, the desugarer's and parser's `seen` sets and the VM's primitive
//! table — see one key per object, as before.

#[cfg(any(debug_assertions, feature = "gc-check"))]
pub(crate) use checked::SlotChecks;
#[cfg(not(any(debug_assertions, feature = "gc-check")))]
pub(crate) use unchecked::SlotChecks;

/// Set in a slot's word while the slot is on its arena's free list.
#[cfg(any(debug_assertions, feature = "gc-check"))]
const FREED: u32 = 1 << 16;

#[cfg(any(debug_assertions, feature = "gc-check"))]
mod checked {
    use super::FREED;
    use crate::tagged_value::TaggedValue;

    /// One word per slot of an arena: the slot's generation, and `FREED`.
    #[derive(Debug)]
    pub(crate) struct SlotChecks {
        slots: Vec<u32>,
    }

    impl SlotChecks {
        /// The state of an empty arena.
        pub(crate) const fn new() -> Self {
            Self { slots: Vec::new() }
        }

        /// A slot was appended to the arena. Its generation is 0, so the
        /// reference `alloc_*` returns for it needs no stamp.
        #[cfg(test)]
        #[inline(always)]
        pub(crate) fn push(&mut self) {
            self.slots.push(0);
        }

        /// The reuse branch of `alloc_*` took `fresh`'s slot off the free
        /// list. Returns `fresh` stamped with the slot's current generation.
        #[cfg(test)]
        #[inline(always)]
        pub(crate) fn reuse(&mut self, fresh: TaggedValue) -> TaggedValue {
            let slot = &mut self.slots[fresh.heap_index() as usize];
            *slot &= !FREED;
            fresh.with_generation(*slot as u16)
        }

        /// Sweep frees `dead`'s slot: bump its generation and set `FREED`,
        /// so every reference to the dead object, which carries the
        /// generation the slot had until now, fails the accessors' check.
        #[inline]
        pub(crate) fn free(&mut self, dead: TaggedValue) {
            let slot = &mut self.slots[dead.heap_index() as usize];
            let generation = *slot as u16;
            *slot = u32::from(generation.wrapping_add(1)) | FREED;
        }

        /// The accessors' check: panic unless `tv` names a live slot of its
        /// own generation.
        #[inline(always)]
        pub(crate) fn check(&self, arena: &'static str, tv: TaggedValue) {
            let slot = self.slots[tv.heap_index() as usize];
            if slot != u32::from(tv.generation()) {
                stale_reference(arena, tv, slot);
            }
        }

        /// The marker's check (`GcVisitor::visit`): panic if a root or a
        /// traced edge names a slot that was freed and reused since the
        /// reference was made, which sweep cannot see because the slot is
        /// live again. A slot that is free now is left to sweep's pre-mark
        /// check, which reports it with its own message at the end of this
        /// collection, so that each check has a control of its own.
        #[inline(always)]
        pub(crate) fn check_reached(&self, arena: &'static str, tv: TaggedValue) {
            let slot = self.slots[tv.heap_index() as usize];
            if slot != u32::from(tv.generation()) && slot & FREED == 0 {
                reused_slot_reached_by_marking(arena, tv, slot);
            }
        }

        /// The verifier's reading of `tv` (`heap/verify.rs`, 5a.9): what
        /// [`Self::check`] would find, answered rather than panicked on,
        /// and an index past the arena answered too.
        #[inline]
        pub(crate) fn verdict(&self, tv: TaggedValue) -> super::Verdict {
            match self.slots.get(tv.heap_index() as usize) {
                None => super::Verdict::OutOfRange,
                Some(&slot) if slot == u32::from(tv.generation()) => super::Verdict::Live,
                Some(&slot) if slot & FREED != 0 => super::Verdict::Freed,
                Some(&slot) => super::Verdict::Reused {
                    was: tv.generation(),
                    now: slot as u16,
                },
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn stale_reference(arena: &str, tv: TaggedValue, slot: u32) -> ! {
        let index = tv.heap_index();
        if slot & FREED != 0 {
            panic!("use-after-free: {arena} slot {index} was reclaimed by the GC");
        }
        panic!(
            "stale {arena} reference, slot {index} generation {} (now {}): \
             freed and reused since this value was made",
            tv.generation(),
            slot as u16
        );
    }

    #[cold]
    #[inline(never)]
    fn reused_slot_reached_by_marking(arena: &str, tv: TaggedValue, slot: u32) -> ! {
        panic!(
            "dangling reference: {arena} slot {} generation {} (now {}) was freed and reused, \
             but marking reached it",
            tv.heap_index(),
            tv.generation(),
            slot as u16
        );
    }
}

/// The same interface with nothing behind it: what a plain release build
/// compiles. Zero-sized, so `Heap` keeps its layout, and every method is an
/// empty inline function, so no accessor gains a load or a branch.
#[cfg(not(any(debug_assertions, feature = "gc-check")))]
mod unchecked {
    use crate::tagged_value::TaggedValue;

    #[derive(Debug)]
    pub(crate) struct SlotChecks;

    impl SlotChecks {
        pub(crate) const fn new() -> Self {
            Self
        }

        #[cfg(test)]
        #[inline(always)]
        pub(crate) fn push(&mut self) {}

        #[cfg(test)]
        #[inline(always)]
        pub(crate) fn reuse(&mut self, fresh: TaggedValue) -> TaggedValue {
            fresh
        }

        #[inline(always)]
        pub(crate) fn free(&mut self, _dead: TaggedValue) {}

        #[inline(always)]
        pub(crate) fn check(&self, _arena: &'static str, _tv: TaggedValue) {}

        #[inline(always)]
        pub(crate) fn check_reached(&self, _arena: &'static str, _tv: TaggedValue) {}

        /// A plain build keeps no stamps: every reference reads as live,
        /// and the verifier's bounds check is all it has. `GcVerify`
        /// refuses the variables in such a build, so no lane runs blind.
        #[inline(always)]
        pub(crate) fn verdict(&self, _tv: TaggedValue) -> super::Verdict {
            super::Verdict::Live
        }
    }
}

/// What the stamps say of one reference, for the verifier
/// (`heap/verify.rs`, 5a.9 on #1053): the outcomes [`SlotChecks::check`]
/// tells apart, answered rather than panicked on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The slot holds the object the reference was made for.
    Live,
    /// The slot is on its arena's free list.
    Freed,
    /// The slot was freed and reused since the reference was made.
    Reused {
        /// The reference's generation.
        was: u16,
        /// The slot's generation now.
        now: u16,
    },
    /// The index is past the arena's end.
    OutOfRange,
}

/// A cell that only a check build keeps ([`GC_CHECK`](super::GC_CHECK)), for
/// state that exists to be asserted on (#904). In a check build it is a
/// `Cell`; in a plain one it is zero-sized, so a structure that holds one
/// keeps the plain build's layout, as [`SlotChecks`] keeps `Heap`'s. It is
/// for a crate that cannot name core's `gc-check` feature in a `#[cfg]`:
/// the VM's `ExecutionState` held its check-only word in every build, and
/// the 8 bytes reordered `VmState` around it, splitting the dispatch loop's
/// paired loads (`nucleic` +3.7% aligned cycles at equal instructions).
///
/// A plain build stores nothing, and [`get`](Self::get) answers `None`
/// there, so no build reads a value it never kept.
#[cfg(any(debug_assertions, feature = "gc-check"))]
pub struct CheckCell<T: Copy>(std::cell::Cell<T>);

/// A cell that only a check build keeps: in this build, a plain one,
/// nothing. `PhantomData<Cell<T>>` keeps the check build's auto traits, so
/// code that compiles in one build compiles in the other.
#[cfg(not(any(debug_assertions, feature = "gc-check")))]
pub struct CheckCell<T: Copy>(std::marker::PhantomData<std::cell::Cell<T>>);

impl<T: Copy> CheckCell<T> {
    /// A cell holding `value`, in a check build.
    #[inline(always)]
    pub fn new(value: T) -> Self {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            CheckCell(std::cell::Cell::new(value))
        }
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        {
            let _ = value;
            CheckCell(std::marker::PhantomData)
        }
    }

    /// The value, in a check build; `None` in a plain one.
    #[inline(always)]
    pub fn get(&self) -> Option<T> {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            Some(self.0.get())
        }
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        {
            None
        }
    }

    /// Store `value`, in a check build; a plain one stores nothing.
    #[inline(always)]
    pub fn set(&self, value: T) {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        self.0.set(value);
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        let _ = value;
    }
}

// What the type is for: a plain build's cell takes no space.
const _: () = assert!(super::GC_CHECK || std::mem::size_of::<CheckCell<u64>>() == 0);

// ============================================================================
// Positive controls
// ============================================================================
//
// One test per check, each expecting its check's message. They run in every
// check build — every debug `cargo test`, and a release one with `gc-check` —
// and a build without the checks reports them ignored rather than compiling
// them out, so a lane that meant to run the checks and did not shows it. The
// controls for sweep's pre-mark check (a root naming a free slot) are in
// `gc.rs`, beside the commit that introduced it.

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use crate::error::ExceptionKind;
    use crate::heap::gc::{Collector, MarkSweepCollector};
    use crate::heap::{Heap, PromiseState};
    use crate::tagged_value::TaggedValue;
    use crate::{CoreModel, DynSlotVisitor, RootPass, RootProvider};

    /// A control: a test that must panic with `$expected` in a check build.
    macro_rules! control {
        ($(#[$doc:meta])* $name:ident, $expected:literal, $body:block) => {
            $(#[$doc])*
            #[test]
            #[cfg_attr(
                not(any(debug_assertions, feature = "gc-check")),
                ignore = "needs a check build"
            )]
            #[should_panic(expected = $expected)]
            fn $name() $body
        };
    }

    struct Roots(Vec<TaggedValue>);

    // SAFETY: test-only. It reports every value it holds, pinned, and keeps
    // nothing of the visitor.
    unsafe impl RootProvider<CoreModel> for Roots {
        fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
            for &value in &self.0 {
                visitor.pinned(value.to_word());
            }
        }
    }

    fn collect(heap: &mut Heap, roots: &[TaggedValue]) {
        MarkSweepCollector::new().collect(heap, &[&Roots(roots.to_vec())]);
    }

    /// A fresh heap holding only the object `make` allocates, collected with
    /// an empty root set: the returned reference names a free slot.
    fn freed(make: impl FnOnce(&mut Heap) -> TaggedValue) -> (Heap, TaggedValue) {
        let mut heap = Heap::new();
        let dead = make(&mut heap);
        collect(&mut heap, &[]);
        (heap, dead)
    }

    /// A reference to a slot freed and reused since. As [`freed`], then
    /// allocate again with `make`, which takes the one free slot, and keep
    /// that tenant's reference; collect with an empty root set and allocate
    /// once more. The returned reference was made at generation 1, and the
    /// slot is now at generation 2 with another tenant in it.
    ///
    /// The non-zero stamp is the point: a reference that lost its stamp on
    /// the way — a reuse that did not stamp it, say — reads as generation 0, which is still refused but with a
    /// message the control does not expect, so the control fails.
    fn reused(make: impl Fn(&mut Heap) -> TaggedValue) -> (Heap, TaggedValue) {
        let (mut heap, first) = freed(&make);
        let dead = make(&mut heap);
        assert_eq!(dead.heap_index(), first.heap_index(), "the slot is reused");
        collect(&mut heap, &[]);
        let tenant = make(&mut heap);
        assert_eq!(tenant.heap_index(), dead.heap_index(), "and reused again");
        (heap, dead)
    }

    /// [`reused`] for a pair, in the collector's blocks since 5b.5
    /// (#1054): its granule freed by a collection, held through a check
    /// build's quarantine of two more, then taken by a pair allocated
    /// since. The returned word carries stamp 1, the granule's generation
    /// before the pair died; the granule is at 2, its tenant's.
    fn reused_pair() -> (Heap, TaggedValue) {
        reused_block(pair)
    }

    /// [`reused_pair`] for what `make` makes in the small-object space: a
    /// vector too, since 5d.2 (#1056).
    fn reused_block(make: fn(&mut Heap) -> TaggedValue) -> (Heap, TaggedValue) {
        let (mut heap, dead) = freed(make);
        collect(&mut heap, &[]);
        collect(&mut heap, &[]);
        let at = granule(dead);
        let tenant = (0..1 << 16)
            .map(|_| make(&mut heap))
            .find(|&tenant| granule(tenant) == at)
            .expect("the granule is reused");
        if crate::heap::GC_CHECK {
            let stamp = tenant.raw() >> patina_gc::STAMP_SHIFT;
            assert_eq!(stamp, 2, "a stamp of the next generation");
        }
        (heap, dead)
    }

    /// The address of the granule `pair` names.
    fn granule(pair: TaggedValue) -> usize {
        patina_gc::Address::of_word(pair.to_word()).get()
    }

    fn pair(heap: &mut Heap) -> TaggedValue {
        heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::fixnum(2))
    }

    fn parameter(heap: &mut Heap) -> TaggedValue {
        heap.alloc_parameter(TaggedValue::fixnum(1), None)
    }

    fn vector(heap: &mut Heap) -> TaggedValue {
        heap.alloc_vector(vec![TaggedValue::fixnum(1), TaggedValue::fixnum(2)])
    }

    fn string(heap: &mut Heap) -> TaggedValue {
        heap.alloc_str("ab")
    }

    fn bytevector(heap: &mut Heap) -> TaggedValue {
        heap.alloc_bytevector(vec![1, 2, 3])
    }

    fn record(heap: &mut Heap) -> TaggedValue {
        let record_type = heap.alloc_record_type("gone", &["x"]);
        heap.alloc_record(record_type, &[TaggedValue::fixnum(1)])
    }

    /// An object in the arena, a test's: no kind is left there (5d.6,
    /// #1056).
    fn object(heap: &mut Heap) -> TaggedValue {
        heap.alloc_arena_object(vec![])
    }

    /// A descriptor of no constants whose closures hold `nfree` free
    /// variables.
    fn closure_code(heap: &mut Heap, nfree: u16) -> TaggedValue {
        heap.alloc_vm_code(
            Box::new(()),
            Box::new([]),
            1,
            crate::link_table::LinkTable::empty(),
            nfree,
        )
    }

    /// A VM closure of one free variable, in the collector's blocks since
    /// 5c.4 (#1055), of a descriptor nothing else holds.
    fn vm_closure(heap: &mut Heap) -> TaggedValue {
        let code = closure_code(heap, 1);
        heap.alloc_vm_closure(code, &[TaggedValue::fixnum(1)])
    }

    /// [`reused_pair`] for a VM closure (5c.4, #1055): one granule, as a
    /// pair's, freed by a collection, held through a check build's
    /// quarantine of two more, then taken by a closure of the same
    /// descriptor, which the collections keep. The returned word carries
    /// stamp 1; the granule is at 2, its tenant's.
    fn reused_closure() -> (Heap, TaggedValue) {
        let mut heap = Heap::new();
        let code = closure_code(&mut heap, 1);
        let closure = |heap: &mut Heap| heap.alloc_vm_closure(code, &[TaggedValue::fixnum(1)]);
        let dead = closure(&mut heap);
        for _ in 0..3 {
            collect(&mut heap, &[code]);
        }
        let at = granule(dead);
        let tenant = (0..1 << 16)
            .map(|_| closure(&mut heap))
            .find(|&tenant| granule(tenant) == at)
            .expect("the granule is reused");
        if crate::heap::GC_CHECK {
            let stamp = tenant.raw() >> patina_gc::STAMP_SHIFT;
            assert_eq!(stamp, 2, "a stamp of the next generation");
        }
        (heap, dead)
    }

    // ------------------------------------------------------------------------
    // A reference to a freed slot, at each accessor (item 2 of #621)
    // ------------------------------------------------------------------------

    control!(
        /// A pair's granule moves a generation when the pair dies (5b.1 PR 3),
        /// so a word to it is stale at once: the block side of the slot check
        /// (5b.5, #1054).
        get_pair_of_a_freed_pair,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(pair);
            heap.get_pair(dead);
        }
    );

    control!(
        /// A pair's granule moves a generation when the pair dies (5b.1 PR 3),
        /// so a word to it is stale at once: the block side of the slot check
        /// (5b.5, #1054).
        set_car_of_a_freed_pair,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(pair);
            heap.set_car(dead, TaggedValue::NULL);
        }
    );

    control!(
        /// A pair's granule moves a generation when the pair dies (5b.1 PR 3),
        /// so a word to it is stale at once: the block side of the slot check
        /// (5b.5, #1054).
        set_cdr_of_a_freed_pair,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(pair);
            heap.set_cdr(dead, TaggedValue::NULL);
        }
    );

    control!(
        /// A record's granule too (5d.5, #1056): the stamp is asked before
        /// its type is read, from granules another object may hold.
        record_type_of_a_freed_record,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(record);
            heap.record_type_of(dead);
        }
    );

    control!(
        record_ref_of_a_freed_record,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(record);
            heap.record_ref(dead, 0);
        }
    );

    control!(
        write_record_field_of_a_freed_record,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(record);
            let _ = heap.write_record_field(dead, 0, TaggedValue::NULL);
        }
    );

    control!(
        /// And a `values` object's (5d.5).
        get_values_of_freed_values,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(|heap| heap.alloc_values(vec![TaggedValue::NULL; 2]));
            heap.get_values(dead);
        }
    );

    fn continuation(heap: &mut Heap) -> TaggedValue {
        heap.alloc_vm_continuation([TaggedValue::NULL; 3], std::iter::empty(), &[], |_, _| {})
    }

    control!(
        /// And a VM continuation's, of either kind (5d.6), whose words are
        /// lent as a slice once this read has passed.
        words_of_a_freed_continuation,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(continuation);
            heap.vm_continuation_words(dead);
        }
    );

    control!(
        words_of_a_freed_delimited_continuation,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(|heap| {
                heap.alloc_vm_delimited_continuation([TaggedValue::NULL; 3], &[], |_, _| {})
            });
            heap.vm_delimited_continuation_words(dead);
        }
    );

    control!(
        /// A vector's granule moves a generation when the vector dies, as a
        /// pair's does (5d.2, #1056). Before #621 a swept vector read back
        /// as `#()`, its arena's tombstone.
        vector_len_of_a_freed_vector,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(vector);
            heap.vector_len(dead);
        }
    );

    control!(
        vector_ref_of_a_freed_vector,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(vector);
            heap.vector_ref(dead, 0);
        }
    );

    control!(
        vector_set_of_a_freed_vector,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(vector);
            heap.vector_set(dead, 0, TaggedValue::NULL);
        }
    );

    control!(
        vector_elements_of_a_freed_vector,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(vector);
            heap.vector_elements(dead);
        }
    );

    control!(
        vector_init_of_a_freed_vector,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(vector);
            heap.vector_init(dead, 0, TaggedValue::NULL);
        }
    );

    control!(
        /// Read back as `""` before #621; a granule's stamp since strings
        /// moved into the blocks (5d.3, #1056).
        string_chars_of_a_freed_string,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(string);
            heap.string_chars(dead);
        }
    );

    control!(
        string_char_of_a_freed_string,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(string);
            heap.string_char(dead, 0);
        }
    );

    control!(
        string_copy_from_a_freed_string,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(string);
            let to = string(&mut heap);
            heap.string_copy_from(to, 0, dead, 0..1);
        }
    );

    control!(
        string_fill_chars_of_a_freed_string,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(string);
            heap.string_fill_chars(dead, 0..1, 'x');
        }
    );

    control!(
        string_copy_chars_into_a_freed_string,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(string);
            heap.string_copy_chars(dead, 0, &['x']);
        }
    );

    control!(
        string_set_char_of_a_freed_string,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(string);
            heap.string_set_char(dead, 0, 'x');
        }
    );

    control!(
        get_object_of_a_freed_object,
        "use-after-free: object slot 0 was reclaimed by the GC",
        {
            let (heap, dead) = freed(object);
            heap.get_object(dead);
        }
    );

    // The accessors that indexed the object arena directly, and answered
    // `None` or `false` for a freed slot before #621.

    control!(
        /// An error object (5c.10), whose words are its own string and list.
        get_exception_of_a_freed_exception,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) =
                freed(|heap| heap.alloc_exception(ExceptionKind::Error, "e".into(), vec![]));
            heap.get_exception(dead);
        }
    );

    control!(
        /// `inner` is read through `promise_box` before anything is written,
        /// so this is that read's check; without it a freed `inner` reads as
        /// no promise at all and the update silently does nothing. In the
        /// blocks since 5c.10 (#1055).
        promise_update_of_a_freed_promise,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let mut heap = Heap::new();
            let mut promise = || {
                heap.alloc_promise(PromiseState::Forced(TaggedValue::NULL))
            };
            let (outer, inner) = (promise(), promise());
            collect(&mut heap, &[outer]);
            heap.promise_update(outer, inner);
        }
    );

    control!(
        /// The write into `inner`'s words. With its granule taken by another
        /// promise, an unchecked `promise_box(inner)` would hand back the
        /// tenant's box and the write would re-point the tenant. The write
        /// checks too, but `promise_box(inner)`, which reads the same value
        /// before anything is written, refuses it first. The tenants are
        /// made directly over `outer`'s box, until one, and not a box, takes
        /// `inner`'s granule, which a check build's quarantine holds for two
        /// more collections.
        promise_update_of_a_stale_promise,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let promise = |heap: &mut Heap| {
                heap.alloc_promise(PromiseState::Forced(TaggedValue::NULL))
            };
            let mut heap = Heap::new();
            let (outer, inner) = (promise(&mut heap), promise(&mut heap));
            for _ in 0..3 {
                collect(&mut heap, &[outer]);
            }
            let outer_box = heap.promise_box(outer).expect("a promise");
            (0..1 << 16)
                .map(|_| heap.alloc_promise_over(outer_box))
                .find(|&tenant| granule(tenant) == granule(inner))
                .expect("the granule is reused");
            heap.promise_update(outer, inner);
        }
    );

    control!(
        /// The VM's eager release of a unit's body writes into the
        /// descriptor's words (#943): with its granules freed, and taken
        /// since by another descriptor, an unchecked release would poison
        /// the tenant. `Heap::release_vm_code`'s own check refuses the
        /// stale word before it writes, as the poison the sweep left in its
        /// header says (5b.1, 5c.3).
        release_vm_code_of_a_freed_descriptor,
        "whose word 0 is GC_POISON",
        {
            let mut heap = Heap::new();
            let dead = heap.alloc_vm_code(
                Box::new(0u32),
                Box::new([]),
                0,
                crate::link_table::LinkTable::empty(),
                0,
            );
            let body = heap.vm_code_parts(dead).expect("a descriptor").body;
            collect(&mut heap, &[]);
            drop(heap.take_dead_vm_code());
            heap.release_vm_code(dead, body);
        }
    );

    control!(
        /// A closure's granule moves a generation when it dies, as a pair's
        /// does, so a word to it is stale at once (5c.4, #1055).
        get_vm_closure_free_var_of_a_freed_closure,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(vm_closure);
            heap.get_vm_closure_free_var(dead, 0);
        }
    );

    control!(
        /// The same, through the store funnel's accessor.
        set_vm_closure_free_var_of_a_freed_closure,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(vm_closure);
            heap.set_vm_closure_free_var(dead, 0, TaggedValue::NULL);
        }
    );

    control!(
        /// A parameter, a small headered object of the blocks (5c.5, #1055):
        /// its granule's stamp moves on as it dies, as a pair's does.
        parameter_parts_of_a_freed_parameter,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(parameter);
            heap.parameter_parts(dead);
        }
    );

    control!(
        /// A tree-walker closure, a handle over a host payload (5c.5): the
        /// stale word is refused before the payload table is asked.
        closure_parts_of_a_freed_tree_walker_closure,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(|heap| {
                let env = Rc::new(crate::environment::Environment::namespace(heap));
                let shape = crate::heap::fixpoint_tests::shape(TaggedValue::NULL);
                heap.alloc_closure(shape, env)
            });
            heap.closure_parts(dead);
        }
    );

    control!(
        /// An environment specifier's, the same.
        get_environment_specifier_of_a_freed_specifier,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(|heap| {
                let env = Rc::new(crate::environment::Environment::namespace(heap));
                heap.alloc_environment_specifier(env, true)
            });
            heap.get_environment_specifier(dead);
        }
    );

    control!(
        /// The same, through the store funnel's accessor.
        write_parameter_of_a_freed_parameter,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(parameter);
            heap.write_parameter(dead, TaggedValue::NULL);
        }
    );

    control!(
        /// A captured variable's cell (5c.10, #1055), as the VM's `ReadCell`
        /// reads it.
        read_mutable_cell_of_a_freed_cell,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(|heap| heap.alloc_mutable_cell(TaggedValue::NULL));
            heap.read_mutable_cell(dead);
        }
    );

    control!(
        /// The same, through the store funnel's accessor.
        write_mutable_cell_of_a_freed_cell,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(|heap| heap.alloc_mutable_cell(TaggedValue::NULL));
            heap.write_mutable_cell(dead, TaggedValue::NULL);
        }
    );

    control!(
        /// A flonum (5c.10), as arithmetic reads one.
        get_real_of_a_freed_flonum,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(|heap| heap.alloc_real(1.5));
            heap.get_real(dead);
        }
    );

    control!(
        /// An identifier (5c.10), as the expander reads one.
        identifier_of_a_freed_identifier,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) =
                freed(|heap| heap.alloc_identifier("x".into(), crate::ScopeSet::new()));
            heap.identifier(dead);
        }
    );

    control!(
        /// A port (5c.10), as an operation on one reads it.
        get_port_of_a_freed_port,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(|heap| heap.alloc_port(crate::port::Port::new_output_string()));
            heap.get_port(dead);
        }
    );

    control!(
        /// A macro (5c.10), as the expander reads one.
        get_macro_of_a_freed_macro,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(|heap| {
                let body = crate::heap::host_payloads::tests::compiled_macro(None);
                heap.alloc_macro(body, vec![])
            });
            heap.get_macro(dead);
        }
    );

    control!(
        /// A record type (5c.10), in the non-moving space.
        record_type_name_of_a_freed_record_type,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(|heap| heap.alloc_record_type("gone", &["x"]));
            heap.record_type_name(dead);
        }
    );

    control!(
        /// A complex number (5c.10), through the read of any number.
        numeric_nan_of_a_freed_complex,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) =
                freed(|heap| heap.alloc_complex(TaggedValue::fixnum(1), TaggedValue::fixnum(2)));
            heap.is_numeric_nan(dead);
        }
    );

    control!(
        /// A promise read as `force` reads it (5c.10).
        promise_state_of_a_freed_promise,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) =
                freed(|heap| heap.alloc_promise(PromiseState::Forced(TaggedValue::NULL)));
            heap.promise_state(dead);
        }
    );

    control!(
        /// A prompt tag and a label placeholder (5c.10), each by its kind.
        is_prompt_tag_of_a_freed_tag,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(|heap| heap.alloc_prompt_tag("t"));
            heap.is_prompt_tag(dead);
        }
    );

    control!(
        label_placeholder_of_a_freed_placeholder,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(|heap| heap.alloc_label_placeholder(1));
            heap.label_placeholder(dead);
        }
    );

    control!(
        /// A retired register's fill is no promise's thunk (#625).
        a_promise_made_of_a_retired_register_panics,
        "store of a retired register into a promise",
        {
            Heap::new().alloc_promise(PromiseState::Delayed(TaggedValue::DEAD_SLOT));
        }
    );

    control!(
        /// The same, where only the kind is asked, as `procedure?` asks it.
        is_procedure_of_a_freed_parameter,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(parameter);
            heap.is_procedure(dead);
        }
    );

    control!(
        /// A retired register's fill is no parameter's value (#625).
        a_parameter_made_of_a_retired_register_panics,
        "store of a retired register into a parameter",
        {
            Heap::new().alloc_parameter(TaggedValue::DEAD_SLOT, None);
        }
    );

    control!(
        /// The same, through the call path's accessor.
        get_vm_closure_code_of_a_freed_closure,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(vm_closure);
            heap.get_vm_closure_code(dead);
        }
    );

    control!(
        bytevector_u8_ref_of_a_freed_bytevector,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = freed(bytevector);
            heap.bytevector_u8_ref(dead, 0);
        }
    );

    control!(
        bytevector_u8_set_of_a_freed_bytevector,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(bytevector);
            heap.bytevector_u8_set(dead, 0, 9);
        }
    );

    control!(
        bytevector_copy_into_a_freed_bytevector,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (mut heap, dead) = freed(bytevector);
            heap.bytevector_copy_into(dead, 0, &[9]);
        }
    );

    // ------------------------------------------------------------------------
    // A reference to a slot freed and reused since, read (item 3)
    // ------------------------------------------------------------------------

    control!(
        /// Before #621 this read the new tenant: `(1 . 2)` from a reference
        /// to a dead pair, with no report in any build. Its granule's since
        /// 5b.5 (#1054): another pair holds it now.
        stale_pair_read_after_its_granule_was_reused,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = reused_pair();
            heap.get_pair(dead);
        }
    );

    control!(
        stale_vector_read_after_its_granules_were_reused,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = reused_block(vector);
            heap.vector_ref(dead, 0);
        }
    );

    control!(
        stale_string_read_after_its_granule_was_reused,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = reused_block(string);
            heap.string_chars(dead);
        }
    );

    control!(
        stale_bytevector_read_after_its_granule_was_reused,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = reused_block(bytevector);
            heap.bytevector_len(dead);
        }
    );

    control!(
        stale_object_read_after_its_slot_was_reused,
        "stale object reference, slot 0 generation 1 (now 2): freed and reused since this value was made",
        {
            let (heap, dead) = reused(object);
            heap.get_object(dead);
        }
    );

    // ------------------------------------------------------------------------
    // A root naming a slot freed and reused since, reached by marking (item 3)
    // ------------------------------------------------------------------------

    control!(
        /// The marker's stamp check (5b.1 PR 3), which a pair meets since
        /// 5b.5 (#1054).
        marking_a_stale_pair_whose_granule_was_reused,
        "its stamp 1 is not its granule's 2, and the granule holds another object now",
        {
            let (mut heap, dead) = reused_pair();
            collect(&mut heap, &[dead]);
        }
    );

    control!(
        marking_a_stale_vector_whose_granules_were_reused,
        "its stamp 1 is not its granule's 2, and the granule holds another object now",
        {
            let (mut heap, dead) = reused_block(vector);
            collect(&mut heap, &[dead]);
        }
    );

    control!(
        marking_a_stale_string_whose_granule_was_reused,
        "its stamp 1 is not its granule's 2, and the granule holds another object now",
        {
            let (mut heap, dead) = reused_block(string);
            collect(&mut heap, &[dead]);
        }
    );

    control!(
        marking_a_stale_bytevector_whose_granule_was_reused,
        "its stamp 1 is not its granule's 2, and the granule holds another object now",
        {
            let (mut heap, dead) = reused_block(bytevector);
            collect(&mut heap, &[dead]);
        }
    );

    control!(
        marking_a_stale_object_whose_slot_was_reused,
        "dangling reference: object slot 0 generation 1 (now 2) was freed and reused, but marking reached it",
        {
            let (mut heap, dead) = reused(object);
            collect(&mut heap, &[dead]);
        }
    );

    // ------------------------------------------------------------------------
    // A `CallFrame.closure` whose slot was freed and reused (item 3)
    // ------------------------------------------------------------------------

    control!(
        /// What a VM frame holds, through the accessor `LoadClosure` uses:
        /// its granule's since 5c.4 (#1055), which another closure holds
        /// now.
        frame_closure_read_after_its_granule_was_reused,
        "its stamp 1 is not its granule's 2, so the object it was made for has been freed",
        {
            let (heap, dead) = reused_closure();
            heap.get_vm_closure_free_var(dead, 0);
        }
    );

    control!(
        /// What the VM's root provider does with each frame's closure: the
        /// marker's stamp check, which a closure meets since 5c.4 (#1055).
        marking_a_frame_closure_whose_granule_was_reused,
        "its stamp 1 is not its granule's 2, and the granule holds another object now",
        {
            struct Frame(crate::ValueSlot);
            // SAFETY: test-only. It reports the value it holds as the slot
            // where it lives, through its `Trace`, and keeps nothing of the
            // visitor.
            unsafe impl RootProvider<CoreModel> for Frame {
                fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
                    crate::Trace::trace(&self.0, visitor);
                }
            }
            let (mut heap, dead) = reused_closure();
            let frame = Frame(crate::ValueSlot::new(dead));
            MarkSweepCollector::new().collect(&mut heap, &[&frame]);
        }
    );

    // ------------------------------------------------------------------------
    // And the checks stay quiet where the references are good
    // ------------------------------------------------------------------------

    #[test]
    fn live_and_reused_references_pass_every_check() {
        let mut heap = Heap::new();
        let live = pair(&mut heap);
        let dead = pair(&mut heap);
        collect(&mut heap, &[live]);
        // Past a check build's quarantine, then into the dead pair's
        // granule (5b.5, #1054).
        collect(&mut heap, &[live]);
        collect(&mut heap, &[live]);
        let tenant = (0..1 << 16)
            .map(|_| pair(&mut heap))
            .find(|&tenant| granule(tenant) == granule(dead))
            .expect("the granule is reused");
        assert_eq!(
            heap.get_pair(tenant),
            (TaggedValue::fixnum(1), TaggedValue::fixnum(2))
        );
        // A collection marking the live pair and the slot's new tenant.
        collect(&mut heap, &[live, tenant]);
        assert_eq!(heap.car(live), TaggedValue::fixnum(1));
        assert_eq!(heap.cdr(tenant), TaggedValue::fixnum(2));
        // The intern table holds its symbols' words: each must carry the
        // stamp of the granule it names, or `eq?` on symbols would break,
        // while the symbol is held (the table is weak, 5c.6).
        let filler = bytevector(&mut heap);
        collect(&mut heap, &[]);
        let _ = filler;
        let symbol = heap.intern_symbol("s");
        assert_eq!(heap.intern_symbol("s"), symbol);
        collect(&mut heap, &[symbol]);
        assert_eq!(heap.intern_symbol("s"), symbol);
        assert_eq!(heap.get_symbol_name(symbol), Some("s"));
    }

    /// A closure's accessors answer `None` for any word not a closure's,
    /// an object of the arena among them, and refuse a closure word whose
    /// address is outside the blocks' data in every build: the trust
    /// boundary's range check (§11.3), as the pair accessors' (5c.4, #1055).
    #[test]
    fn closure_accessors_answer_a_word_of_another_kind() {
        let mut heap = Heap::new();
        let _ = vm_closure(&mut heap);
        for other in [object(&mut heap), bytevector(&mut heap), string(&mut heap)] {
            assert_eq!(heap.get_vm_closure_free_var(other, 0), None);
            assert!(!heap.set_vm_closure_free_var(other, 0, TaggedValue::NULL));
            assert_eq!(heap.get_vm_closure_code(other), None);
        }
    }

    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn a_closure_word_outside_the_data_is_refused_in_every_build() {
        let mut heap = Heap::new();
        let _ = vm_closure(&mut heap);
        // SAFETY: deliberately outside the contract: no closure is at
        // address 40, and the test is that the accessor refuses the word by
        // its range check before it reads anything.
        let past = unsafe { TaggedValue::closure(5) };
        heap.get_vm_closure_free_var(past, 0);
    }

    // ------------------------------------------------------------------------
    // A retired register's fill stored in the heap (#625)
    // ------------------------------------------------------------------------
    //
    // `TaggedValue::DEAD_SLOT` is what the VM writes into a register its
    // liveness map calls dead, in a check build. The VM panics where it reads
    // one; these write paths, the mutators and the constructors the VM moves
    // register values through, panic where one would be stored, so a dead
    // word that left a register some other way fails at the store rather
    // than at a read far from the wrong map.

    control!(
        set_car_of_a_retired_register_panics,
        "store of a retired register into a pair",
        {
            let mut heap = Heap::new();
            let p = pair(&mut heap);
            heap.set_car(p, TaggedValue::DEAD_SLOT);
        }
    );

    control!(
        set_cdr_of_a_retired_register_panics,
        "store of a retired register into a pair",
        {
            let mut heap = Heap::new();
            let p = pair(&mut heap);
            heap.set_cdr(p, TaggedValue::DEAD_SLOT);
        }
    );

    control!(
        vector_set_of_a_retired_register_panics,
        "store of a retired register into a vector",
        {
            let mut heap = Heap::new();
            let v = vector(&mut heap);
            heap.vector_set(v, 0, TaggedValue::DEAD_SLOT);
        }
    );

    control!(
        vector_range_store_of_a_retired_register_panics,
        "store of a retired register into a vector",
        {
            let mut heap = Heap::new();
            let v = vector(&mut heap);
            heap.vector_store_range(v, 0, [TaggedValue::DEAD_SLOT].into_iter());
        }
    );

    control!(
        vector_init_of_a_retired_register_panics,
        "store of a retired register into a vector",
        {
            let mut heap = Heap::new();
            let v = vector(&mut heap);
            heap.vector_init(v, 0, TaggedValue::DEAD_SLOT);
        }
    );

    control!(
        cell_write_of_a_retired_register_panics,
        "store of a retired register into a cell",
        {
            let mut heap = Heap::new();
            let cell = heap.alloc_mutable_cell(TaggedValue::NULL);
            heap.write_mutable_cell(cell, TaggedValue::DEAD_SLOT);
        }
    );

    control!(
        free_variable_write_of_a_retired_register_panics,
        "store of a retired register into a closure's free variable",
        {
            let mut heap = Heap::new();
            let closure = vm_closure(&mut heap);
            heap.set_vm_closure_free_var(closure, 0, TaggedValue::DEAD_SLOT);
        }
    );

    control!(
        a_pair_made_of_a_retired_register_panics,
        "store of a retired register into a pair",
        {
            let mut heap = Heap::new();
            heap.alloc_pair(TaggedValue::NULL, TaggedValue::DEAD_SLOT);
        }
    );

    control!(
        /// A call's rest list, consed from the caller's registers.
        a_list_made_of_a_retired_register_panics,
        "store of a retired register into a pair",
        {
            let mut heap = Heap::new();
            heap.list_from_iter([TaggedValue::fixnum(1), TaggedValue::DEAD_SLOT]);
        }
    );

    control!(
        a_vector_made_of_a_retired_register_panics,
        "store of a retired register into a vector",
        {
            let mut heap = Heap::new();
            heap.alloc_vector(vec![TaggedValue::fixnum(1), TaggedValue::DEAD_SLOT]);
        }
    );

    control!(
        /// `AllocCell`, which boxes a register.
        a_cell_made_of_a_retired_register_panics,
        "store of a retired register into a cell",
        {
            let mut heap = Heap::new();
            heap.alloc_mutable_cell(TaggedValue::DEAD_SLOT);
        }
    );

    control!(
        /// `MakeClosure`, which captures registers.
        a_closure_capturing_a_retired_register_panics,
        "store of a retired register into a closure's free variable",
        {
            let mut heap = Heap::new();
            let code = closure_code(&mut heap, 2);
            heap.alloc_vm_closure(code, &[TaggedValue::fixnum(1), TaggedValue::DEAD_SLOT]);
        }
    );

    control!(
        /// A macro object's literals (#718), through the allocator that
        /// also takes its carried relinks (#837).
        a_macro_literal_that_is_a_retired_register_panics,
        "store of a retired register into a macro",
        {
            use crate::compiled_macro::CompiledMacro;
            use std::collections::{HashMap, HashSet};
            use std::rc::Rc;

            let body = Rc::new(CompiledMacro {
                name: Rc::from("m"),
                rules: vec![],
                max_pvars: 0,
                definition_scopes: crate::ScopeSet::new(),
                template_symbols: HashSet::new(),
                inherited_identifiers: HashMap::new(),
                definition_env: None,
                foreign_expansions: vec![],
            });
            let mut heap = Heap::new();
            heap.alloc_macro(body, vec![TaggedValue::fixnum(1), TaggedValue::DEAD_SLOT]);
        }
    );
}
