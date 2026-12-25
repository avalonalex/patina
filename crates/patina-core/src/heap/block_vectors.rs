//! Vectors in the collector's blocks (GC stage 5d.2, #1056; `PRD/GC_PRD.md`
//! §6): a header, which counts the elements, then the elements, a word each,
//! in the heap's small-object space, or, over its 8 KiB, 1,023 elements, in a
//! run of the large-object space's pages. Every vector is here since 5d.2,
//! which deleted the vector arena and its free list.
//!
//! **The word.** The object's address with the tag `100`, and in a check
//! build its granule's stamp in bits 48–63, as a pair's
//! (`heap/block_pairs.rs`). Only the allocation makes one. Its low four bits
//! read `0100`, §5's final pair tag, which core's layout table maps to the
//! vector's `0110` until 5f (`heap/layouts.rs`).
//!
//! **What each accessor checks.** Every build refuses a word whose address
//! is not in the reservation's data, at the trust boundary (§11.3), and an
//! index past the length, and reads each element through a slot that is
//! range-checked too. A check build also refuses a stale stamp, #621's block
//! side, and a word that is `GC_POISON`, as the pair accessors do. That a
//! word of tag `100` names a vector is the allocation's: no accessor reads
//! the header's type code, which a debug build asserts.
//!
//! **No accessor lends a slice of elements.** A reader takes one element,
//! an owned copy, or a [`VectorElements`], which reads each element as it is
//! asked for: a `&[TaggedValue]` into an object's words would be undefined
//! behaviour beside a store through the object's slots, which stage 5e's
//! `&Cx` allows (#1057). On a context the view is [`Elements`], whose
//! borrow of the context keeps an allocation and a store out while it is
//! held. The one exception is the deprecated
//! [`Cx::vector_slice`](crate::Cx::vector_slice), a promised method, which
//! keeps the heap borrowed as its slice is held, and goes at 5e.
//!
//! **Allocation.** Every constructor takes its bytes from the spaces for the
//! heap's carrier (`take_vector`) and writes every word once, as an
//! initializing store: the header, the elements, and fixnum 0 in the
//! padding (Invariant W). The elements come from a slice, a fill or a
//! function of the index ([`Heap::alloc_vector_with`]), or straight from
//! other vectors' slots ([`Heap::vector_copy`], [`Heap::vector_append`]):
//! gathered in a buffer first, a copy of 100,000 elements cost a quarter
//! more cycles than the arena's. The vector is young and no one has seen it
//! (§10), so the stores owe no barrier. It charges the account the vector's
//! bytes, its pages' slack apart, and core counts its vectors as it counts
//! its pairs, kept by a major (the marker's count by kind) and made since.

use super::block_objects::HEADER_CODE;
use super::block_pairs::{another_kind, collector_out};
use super::layouts::Vector;
use super::{GC_CHECK, Heap, add, check_storable};
use crate::census::Site;
use crate::tagged_value::TaggedValue;
use crate::value::Value;
use crate::value_slot::ValueSlot;
use patina_gc::{Address, GC_POISON, HeapSlot, Word};
use std::cell::Ref;
use std::marker::PhantomData;
use std::ops::Range;

/// A vector's tag: `100`, the transitional tag map's (`PRD/GC_PRD.md` §5).
const VECTOR_TAG: u64 = 0b100;

/// The bytes a vector of `len` elements takes: §6's `8 + 8n`, rounded up to
/// a granule. What it is charged at its allocation, and what L counts it by.
///
/// # Panics
///
/// For more elements than an address space holds.
#[inline]
pub const fn vector_bytes(len: usize) -> usize {
    match Vector::LAYOUT.size_for(len) {
        Some(bytes) => bytes,
        None => panic!("a vector of more elements than a header counts"),
    }
}

/// The header of a vector of `len` elements.
#[inline(always)]
const fn header_word(len: usize) -> u64 {
    match Vector::LAYOUT.header_word(len as u64) {
        Some(header) => header.raw(),
        None => panic!("a vector of more elements than a header counts"),
    }
}

/// The offset of a vector's first element.
const ELEMENTS: usize = 8;

const _: () = {
    assert!(vector_bytes(0) == 16 && vector_bytes(1) == 16 && vector_bytes(2) == 32);
    assert!(header_word(3) >> 16 == 3);
};

/// The panic of an accessor that read `GC_POISON`.
#[cold]
#[inline(never)]
#[track_caller]
fn read_poison() -> ! {
    panic!(
        "a vector, record, values object or continuation holds GC_POISON: a stale reference read granules \
         the poisoning sweep freed (5b.1)"
    )
}

/// The panic of an index past a vector's end.
#[cold]
#[inline(never)]
#[track_caller]
fn past_the_end(index: usize, len: usize) -> ! {
    panic!("index out of bounds: the vector's length is {len} but the index is {index}")
}

/// The value `slot`, an element of a vector, holds; in a check build,
/// refused where it is `GC_POISON`.
#[inline(always)]
#[track_caller]
fn read_element(slot: &HeapSlot) -> TaggedValue {
    let word = slot.load();
    if GC_CHECK && word == GC_POISON {
        read_poison();
    }
    // SAFETY: an element of a vector the allocation made, which only this
    // module writes, each time with a value of this heap (`to_word`), or a
    // word `VectorElements::of` was handed, a record's field, one of
    // several values, a continuation's word or a `ValueSlot`'s, which their
    // modules write so.
    unsafe { TaggedValue::from_word(word) }
}

/// Write the values of `run`, elements of a vector, as the elements from
/// `at` of the vector being made at `start`.
///
/// # Safety
///
/// `start` is [`Heap::take_vector`]'s answer, its vector not named yet, and
/// of `at + run.len()` elements at least; `run` is of the same heap.
#[inline]
#[track_caller]
unsafe fn write_run(start: *mut u64, at: usize, run: &[HeapSlot]) {
    for (i, slot) in run.iter().enumerate() {
        let value = read_element(slot);
        // SAFETY: element `at + i` of the vector being made (this function's
        // contract), an initializing store as `take_vector`'s.
        unsafe { start.add(1 + at + i).write(value.raw()) };
    }
}

/// A vector's elements, read in place: what [`Heap::vector_elements`]
/// answers. It borrows the heap, and each element is read by value as it is
/// asked for.
///
/// It is no slice of values, nor can one be had from it (the gate rule of
/// 5d.2, #1056): the elements are an object's words, which a store writes
/// through a slot.
///
/// ```
/// use patina_core::{Heap, TaggedValue};
///
/// let mut heap = Heap::new();
/// let vector = heap.alloc_vector_fill(2, TaggedValue::fixnum(7));
/// let elements = heap.vector_elements(vector);
/// assert_eq!(elements.at(1), TaggedValue::fixnum(7));
/// ```
///
/// ```compile_fail,E0308
/// use patina_core::{Heap, TaggedValue};
///
/// let mut heap = Heap::new();
/// let vector = heap.alloc_vector_fill(2, TaggedValue::fixnum(7));
/// let elements: &[TaggedValue] = &heap.vector_elements(vector);
/// ```
#[derive(Clone, Copy)]
pub struct VectorElements<'h> {
    slots: &'h [HeapSlot],
}

impl<'h> VectorElements<'h> {
    /// The values of `slots`, words of one object, each a value: a record's
    /// fields and a `values` object's values, which are read as a vector's
    /// elements are (5d.5, #1056).
    #[inline(always)]
    pub(super) fn of(slots: &'h [HeapSlot]) -> Self {
        Self { slots }
    }

    /// The values of `run`, a run of slots outside the heap: a copy of a
    /// stack as a continuation's payload lends one, for the VM's tests of
    /// what reads it.
    #[inline(always)]
    pub fn of_run(run: &'h [ValueSlot]) -> Self {
        Self::of(ValueSlot::slots(run))
    }

    /// No elements: an empty vector's, for a holder that has none.
    pub const EMPTY: VectorElements<'static> = VectorElements { slots: &[] };

    /// How many elements there are.
    #[inline]
    pub fn len(self) -> usize {
        self.slots.len()
    }

    /// Whether there are none.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.slots.is_empty()
    }

    /// Element `index`, or `None` past the end.
    #[inline]
    pub fn get(self, index: usize) -> Option<TaggedValue> {
        self.slots.get(index).map(read_element)
    }

    /// Element `index`. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn at(self, index: usize) -> TaggedValue {
        read_element(&self.slots[index])
    }

    /// The `N` elements from `start`. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn array<const N: usize>(self, start: usize) -> [TaggedValue; N] {
        let run = &self.slots[start..start + N];
        std::array::from_fn(|k| read_element(&run[k]))
    }

    /// Each element, in order.
    #[inline]
    pub fn iter(
        self,
    ) -> impl DoubleEndedIterator<Item = TaggedValue> + ExactSizeIterator + Clone + 'h {
        self.slots.iter().map(read_element)
    }

    /// Each element of `range`, in order. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn range(
        self,
        range: Range<usize>,
    ) -> impl DoubleEndedIterator<Item = TaggedValue> + ExactSizeIterator + Clone + 'h {
        self.slots[range].iter().map(read_element)
    }

    /// The elements from `start` on. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn after(self, start: usize) -> Self {
        Self {
            slots: &self.slots[start..],
        }
    }

    /// The elements, copied out.
    pub fn to_vec(self) -> Vec<TaggedValue> {
        self.iter().collect()
    }
}

/// A vector's elements, as values of a context: what
/// [`Cx::vector_elements`](crate::Cx::vector_elements) answers. It borrows
/// the context, so nothing allocates or stores while it is held.
pub struct Elements<'c, 'gc> {
    slots: Ref<'c, [HeapSlot]>,
    /// Invariant in `'gc`, as [`Cx`](crate::Cx)'s brand is.
    brand: PhantomData<fn(&'gc ()) -> &'gc ()>,
}

impl<'c, 'gc> Elements<'c, 'gc> {
    /// The values of the `values` object `object`, or `None` if it is none.
    pub(super) fn of_values(heap: Ref<'c, Heap>, object: Value<'gc>) -> Option<Self> {
        let slots = Ref::filter_map(heap, |heap| {
            heap.get_values(object.tagged()).map(|values| values.slots)
        });
        Some(Self {
            slots: slots.ok()?,
            brand: PhantomData,
        })
    }

    /// The elements of `vector`, a value of the context whose heap `heap`
    /// borrows. Panics if it is no vector.
    #[inline]
    #[track_caller]
    pub(super) fn new(heap: Ref<'c, Heap>, vector: Value<'gc>) -> Self {
        assert!(vector.is_vector(), "the elements of a non-vector");
        Self {
            slots: Ref::map(heap, |heap| heap.vector_elements(vector.tagged()).slots),
            brand: PhantomData,
        }
    }

    #[inline]
    fn elements(&self) -> VectorElements<'_> {
        VectorElements { slots: &self.slots }
    }

    /// The elements as a slice of values, under the same borrow of the
    /// heap: the deprecated [`Cx::vector_slice`](crate::Cx::vector_slice)'s,
    /// until stage 5e.
    pub(super) fn into_slice(self) -> Ref<'c, [Value<'gc>]> {
        if GC_CHECK {
            // Each read, for the refusal of `GC_POISON`.
            self.elements().iter().for_each(drop);
        }
        Ref::map(self.slots, |slots| {
            // SAFETY: a `HeapSlot` and a `Value` are each `repr(transparent)`
            // over a word of 8 bytes, the first of every alignment the
            // second asks, and each word is a value of the context's heap
            // (`Self::brand`). No slot is written while the slice is held:
            // the `Ref` it is answered in holds the heap's `RefCell`
            // borrowed, and a store takes `&mut Heap` (until stage 5e, which
            // removes this).
            unsafe { &*(std::ptr::from_ref(slots) as *const [Value<'gc>]) }
        })
    }

    /// `word`, one of the elements, as a value.
    #[inline]
    fn brand(word: TaggedValue) -> Value<'gc> {
        // SAFETY: an element of a live vector of the context, which outlives
        // this view: a value of its heap, and nothing beneath the context
        // collects.
        unsafe { Value::from_tagged(word) }
    }

    /// How many elements there are.
    #[inline]
    pub fn len(&self) -> usize {
        self.elements().len()
    }

    /// Whether there are none.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.elements().is_empty()
    }

    /// Element `index`, or `None` past the end.
    #[inline]
    pub fn get(&self, index: usize) -> Option<Value<'gc>> {
        self.elements().get(index).map(Self::brand)
    }

    /// Element `index`. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn at(&self, index: usize) -> Value<'gc> {
        Self::brand(self.elements().at(index))
    }

    /// Each element, in order.
    #[inline]
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = Value<'gc>> + ExactSizeIterator + Clone {
        self.elements().iter().map(Self::brand)
    }

    /// Each element of `range`, in order. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn range(
        &self,
        range: Range<usize>,
    ) -> impl DoubleEndedIterator<Item = Value<'gc>> + ExactSizeIterator + Clone {
        self.elements().range(range).map(Self::brand)
    }

    /// The elements, copied out: for a caller that allocates or stores as it
    /// reads them.
    pub fn to_vec(&self) -> Vec<Value<'gc>> {
        self.iter().collect()
    }
}

impl Heap {
    /// Allocate a vector of `elements`.
    pub fn alloc_vector(&self, elements: impl AsRef<[TaggedValue]>) -> TaggedValue {
        let elements = elements.as_ref();
        self.alloc_vector_with(elements.len(), |i| elements[i])
    }

    /// Allocate a vector of `len` elements, each `fill`.
    pub fn alloc_vector_fill(&self, len: usize, fill: TaggedValue) -> TaggedValue {
        self.alloc_vector_with(len, |_| fill)
    }

    /// Allocate a vector of the `len` elements `element` answers for each
    /// index, in order.
    pub fn alloc_vector_with(
        &self,
        len: usize,
        mut element: impl FnMut(usize) -> TaggedValue,
    ) -> TaggedValue {
        let start = self.take_vector(len);
        for i in 0..len {
            let value = element(i);
            check_storable(value, "vector");
            // SAFETY: element `i` of the `len` that `take_vector` took.
            unsafe { start.add(1 + i).write(value.raw()) };
        }
        // SAFETY: `take_vector`'s, its `len` elements written above.
        unsafe { self.vector_made(start) }
    }

    /// Allocate a vector of the elements `range` of the vector `source`:
    /// `vector-copy`, each element read from its slot and written once.
    ///
    /// # Panics
    ///
    /// Where the range passes the end of `source`.
    #[track_caller]
    pub fn vector_copy(&self, source: TaggedValue, range: Range<usize>) -> TaggedValue {
        let start = self.take_vector(range.len());
        let run = self.vector_slots(source, range);
        // SAFETY: `take_vector`'s, of as many elements as the run has, all
        // written here.
        unsafe {
            write_run(start, 0, run);
            self.vector_made(start)
        }
    }

    /// Allocate a vector of the elements of `sources`, one vector's after
    /// another's: `vector-append`, each element read from its slot and
    /// written once.
    #[track_caller]
    pub fn vector_append(&self, sources: &[TaggedValue]) -> TaggedValue {
        // A sum past `usize` saturates, and `take_vector` refuses it.
        let lengths = sources.iter().map(|&source| self.vector_len(source));
        let start = self.take_vector(lengths.fold(0, usize::saturating_add));
        let mut at = 0;
        for &source in sources {
            let run = self.vector_slots(source, 0..self.vector_len(source));
            // SAFETY: `take_vector`'s, of as many elements as the sources
            // have together, whose lengths nothing changes under this
            // `&self`; `at` counts the sources' before this one.
            unsafe { write_run(start, at, run) };
            at += run.len();
        }
        // SAFETY: `take_vector`'s, every source's elements written above.
        unsafe { self.vector_made(start) }
    }

    /// Take the space of a vector of `len` elements, charge it, and write
    /// its header and its padding: its address, whose words 1 to `len` the
    /// caller writes before [`Self::vector_made`] names it. Where the caller
    /// unwinds first, no word names it, and the next collection frees it.
    #[inline(always)]
    fn take_vector(&self, len: usize) -> *mut u64 {
        let bytes = vector_bytes(len);
        self.note_sized_alloc(bytes);
        add(&self.vectors_since_gc, 1);
        add(&self.block_bytes_since_gc, bytes);
        let Some(region) = self.region.as_ref() else {
            collector_out()
        };
        // SAFETY: the heap's carrier, bound to this collector when the heap
        // was made (`Carrier::new_bound`), and never unbound.
        let start = unsafe { region.alloc_bound(&self.mutator, bytes) }.cast::<u64>();
        // SAFETY: initializing stores into the `bytes` bytes `alloc_bound`
        // just took for this heap's carrier: 16-aligned, of the data,
        // reached through the reservation's provenance, and named by no word
        // until `vector_made` (the raw access `HeapSlot::at`'s contract
        // allows for an object's words written as it is made). `bytes` is
        // the layout's size for `len` elements, so words 0 to `len` are
        // inside it; a word past the last is padding, which `size_for`
        // rounded up to a granule, and holds fixnum 0.
        unsafe {
            start.write(header_word(len));
            if len.is_multiple_of(2) {
                start.add(1 + len).write(0);
            }
        }
        start.as_ptr()
    }

    /// The word of the vector at `start`.
    ///
    /// # Safety
    ///
    /// `start` is [`Self::take_vector`]'s answer on this heap, with no
    /// collection since, and each of its elements has been written with a
    /// value of this heap.
    #[inline(always)]
    unsafe fn vector_made(&self, start: *mut u64) -> TaggedValue {
        let word = Word::from_raw(start.addr() as u64 | VECTOR_TAG);
        // SAFETY: the word names the vector just made in this heap's spaces
        // (this function's contract), stamped as its granule is.
        let vector = unsafe { TaggedValue::from_word(self.regions().stamped(word)) };
        #[cfg(feature = "gc-census")]
        self.census_alloc(vector);
        vector
    }

    /// The length of the vector `ptr`, and its first element's address: its
    /// address checked to be in the data in every build, and its stamp in a
    /// check build.
    ///
    /// # Panics
    ///
    /// In a check build, where `ptr` is stale; in every build, where it is
    /// no vector, or its address is outside the data.
    #[inline(always)]
    #[track_caller]
    fn vector_start(&self, ptr: TaggedValue) -> (usize, Address) {
        if !ptr.is_vector() {
            another_kind("vector", ptr);
        }
        let regions = self.regions();
        let word = ptr.to_word();
        regions.check_stamp(word);
        let (header, _) = regions.granule_slots_of(word);
        let header = header.load();
        if GC_CHECK && header == GC_POISON {
            read_poison();
        }
        debug_assert_eq!(header.raw() & HEADER_CODE, header_word(0), "{ptr:?}");
        let first = Address::of_word(word).get() + ELEMENTS;
        ((header.raw() >> 16) as usize, Address::new(first))
    }

    /// The slot of element `index` of the vector `ptr`, or `Err` with its
    /// length past the end.
    #[inline(always)]
    #[track_caller]
    fn vector_slot(&self, ptr: TaggedValue, index: usize) -> Result<&HeapSlot, usize> {
        let (len, first) = self.vector_start(ptr);
        if index >= len {
            return Err(len);
        }
        Ok(self
            .regions()
            .word_slot(Address::new(first.get() + 8 * index)))
    }

    /// Get vector length
    #[inline(always)]
    #[track_caller]
    pub fn vector_len(&self, ptr: TaggedValue) -> usize {
        self.vector_start(ptr).0
    }

    /// Get vector element. Panics past the end.
    #[inline(always)]
    #[track_caller]
    pub fn vector_ref(&self, ptr: TaggedValue, index: usize) -> TaggedValue {
        match self.vector_slot(ptr, index) {
            Ok(slot) => read_element(slot),
            Err(len) => past_the_end(index, len),
        }
    }

    /// The element at `index`, or `None` past the end: the VM's inline
    /// `vector-ref` reads through it.
    #[inline(always)]
    #[track_caller]
    pub fn vector_get(&self, ptr: TaggedValue, index: usize) -> Option<TaggedValue> {
        self.vector_slot(ptr, index).ok().map(read_element)
    }

    /// Set vector element (for vector-set!)
    #[inline(always)]
    #[track_caller]
    pub(crate) fn vector_set(&mut self, ptr: TaggedValue, index: usize, value: TaggedValue) {
        self.vector_store(Site::VectorSet, ptr, index, value);
    }

    /// [`Self::vector_set`], counted in the census at `site`: the funnel's
    /// vector stores, the VM's inline `vector-set!` apart (#708). Every store
    /// into a vector takes the heap whole, where another object's takes it
    /// shared (5e.2, #1057), while [`VectorElements::into_slice`] lends the
    /// elements as a plain slice.
    #[inline(always)]
    #[track_caller]
    pub(crate) fn vector_store(
        &mut self,
        site: Site,
        ptr: TaggedValue,
        index: usize,
        value: TaggedValue,
    ) {
        if !self.try_vector_store(site, ptr, index, value) {
            past_the_end(index, self.vector_len(ptr));
        }
    }

    /// [`Self::vector_store`], or `false`, with nothing written, past the
    /// end: one read of the header for the funnel's check and its store.
    #[inline(always)]
    #[track_caller]
    pub(crate) fn try_vector_store(
        &mut self,
        site: Site,
        ptr: TaggedValue,
        index: usize,
        value: TaggedValue,
    ) -> bool {
        let Ok(slot) = self.vector_slot(ptr, index) else {
            return false;
        };
        check_storable(value, "vector");
        crate::census::store(site, Some(ptr), value);
        slot.store(value.to_word());
        true
    }

    /// The slots of `range` of the vector `ptr`'s elements, for the
    /// funnel's range stores. Panics past the end.
    #[inline]
    #[track_caller]
    fn vector_slots(&self, ptr: TaggedValue, range: Range<usize>) -> &[HeapSlot] {
        let (len, first) = self.vector_start(ptr);
        if range.start > range.end || range.end > len {
            past_the_end(range.end, len);
        }
        let at = Address::new(first.get() + 8 * range.start);
        self.regions().word_slots(at, range.len())
    }

    /// Store what `values` answers into the vector `ptr`'s elements from
    /// `start`: the funnel's range stores ([`Cx::store_range`](crate::Cx),
    /// `fill_range`), each element counted in the census as a store is.
    /// Panics where the run passes the end, with nothing written.
    #[track_caller]
    pub(crate) fn vector_store_range(
        &mut self,
        ptr: TaggedValue,
        start: usize,
        values: impl ExactSizeIterator<Item = TaggedValue>,
    ) {
        let end = start.saturating_add(values.len());
        for (slot, value) in self.vector_slots(ptr, start..end).iter().zip(values) {
            check_storable(value, "vector");
            crate::census::store(Site::VectorSet, Some(ptr), value);
            slot.store(value.to_word());
        }
    }

    /// The vector `ptr`'s elements, read in place.
    #[inline]
    #[track_caller]
    pub fn vector_elements(&self, ptr: TaggedValue) -> VectorElements<'_> {
        let (len, first) = self.vector_start(ptr);
        VectorElements {
            slots: self.regions().word_slots(first, len),
        }
    }

    /// An initializing store into element `index` of a vector no one else
    /// has seen yet: [`Fresh::init`](crate::Fresh::init)'s write. Checked as
    /// a store is, and not counted in the census, which counts the stores
    /// into objects already made. Panics past the end.
    #[inline]
    #[track_caller]
    pub(crate) fn vector_init(&mut self, ptr: TaggedValue, index: usize, value: TaggedValue) {
        check_storable(value, "vector");
        match self.vector_slot(ptr, index) {
            Ok(slot) => slot.store(value.to_word()),
            Err(len) => past_the_end(index, len),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::cx::VectorElem;
    use crate::heap::new_shared_heap;
    use crate::{GcDriver, Instance};
    use patina_gc::space::blocks::space_id;

    fn fixnum(n: i64) -> TaggedValue {
        TaggedValue::fixnum(n)
    }

    /// The lengths each way of allocating meets: the granule rounding, the
    /// inline bump's last and the slow path's first (256 B, 257), the
    /// small-object space's last (8 KiB, 1,023 elements) and the large-object
    /// space's first, one page of it, and more than a block of it. Under Miri,
    /// one length of each way.
    #[cfg(not(miri))]
    const LENGTHS: [usize; 13] = [
        0, 1, 2, 3, 30, 31, 32, 500, 1_022, 1_023, 1_024, 2_048, 9_000,
    ];
    #[cfg(miri)]
    const LENGTHS: [usize; 6] = [0, 1, 2, 31, 32, 1_024];

    fn address(vector: TaggedValue) -> Address {
        Address::of_word(vector.to_word())
    }

    /// Whether `vector` is in the large-object space.
    fn is_large(heap: &Heap, vector: TaggedValue) -> bool {
        let regions = heap.regions();
        let block = regions.block_of(address(vector)).expect("of the data");
        regions.entry(block).space() == space_id::LOS
    }

    /// Every length holds what it was made of, each element read alone, as a
    /// whole and through a range; its word is the transitional `100` at a
    /// granule; its padding is fixnum 0; and it is large over 8 KiB alone.
    #[test]
    fn a_vector_of_every_length_holds_its_elements_after_its_header() {
        let heap = Heap::new();
        for len in LENGTHS {
            let vector = heap.alloc_vector_with(len, |i| fixnum(i as i64));
            assert!(vector.is_vector() && vector.is_heap_pointer() && vector.is_heap_pointer());
            assert_eq!(vector.raw() & 0xF, VECTOR_TAG, "{len}");
            assert_eq!(heap.vector_len(vector), len);
            assert_eq!(is_large(&heap, vector), vector_bytes(len) > 8192, "{len}");
            for i in 0..len {
                assert_eq!(heap.vector_ref(vector, i), fixnum(i as i64));
            }
            assert_eq!(heap.vector_get(vector, len), None);
            let elements = heap.vector_elements(vector);
            assert_eq!((elements.len(), elements.get(len)), (len, None));
            assert!(elements.iter().eq((0..len as i64).map(fixnum)));
            assert!(
                elements
                    .range(len / 2..len)
                    .eq((len as i64 / 2..len as i64).map(fixnum))
            );
            let regions = heap.regions();
            for k in 1 + len..vector_bytes(len) / 8 {
                let at = Address::new(address(vector).get() + 8 * k);
                assert_eq!(regions.slot(at).load().raw(), 0, "{len}: the padding");
            }
            assert!(heap.block_word_is_live(vector));
        }
        assert_eq!(heap.stats().vectors, LENGTHS.len());
    }

    /// Each constructor makes the same vector, charged its bytes.
    #[test]
    fn the_constructors_agree_and_charge_the_vector_s_bytes() {
        let heap = Heap::new();
        for len in LENGTHS {
            let elements = vec![fixnum(7); len];
            let before = heap.bytes_allocated();
            let made = [
                heap.alloc_vector(&elements),
                heap.alloc_vector_fill(len, fixnum(7)),
                heap.alloc_vector_with(len, |_| fixnum(7)),
            ];
            let copy = heap.vector_copy(made[0], 0..len);
            let made = [made[0], made[1], made[2], copy, heap.vector_append(&[copy])];
            let charged = heap.bytes_allocated() - before;
            assert_eq!(charged, 5 * vector_bytes(len) as u64, "{len}");
            for vector in made {
                assert_eq!(heap.vector_elements(vector).to_vec(), elements);
            }
        }
    }

    /// A copy holds its range of the source and no more, and a concatenation
    /// its sources in order, one of them twice and one empty; the sources
    /// keep theirs.
    #[test]
    fn a_copy_and_a_concatenation_hold_their_sources_elements() {
        let heap = Heap::new();
        let expect = |range: Range<usize>| range.map(|i| fixnum(i as i64)).collect::<Vec<_>>();
        for len in LENGTHS {
            let whole = heap.alloc_vector_with(len, |i| fixnum(i as i64));
            for range in [0..len, len / 3..len, 0..len / 2, len..len] {
                let copy = heap.vector_copy(whole, range.clone());
                assert_eq!(heap.vector_elements(copy).to_vec(), expect(range));
            }
            let empty = heap.vector_append(&[]);
            let few = heap.alloc_vector_with(3, |i| fixnum(i as i64));
            let all = heap.vector_append(&[few, whole, empty, few]);
            let expected = [expect(0..3), expect(0..len), expect(0..3)].concat();
            assert_eq!(heap.vector_elements(all).to_vec(), expected);
            assert_eq!(heap.vector_elements(whole).to_vec(), expect(0..len));
        }
    }

    #[test]
    #[should_panic(expected = "the vector's length is 3 but the index is 4")]
    fn a_copy_past_the_end_is_refused() {
        let heap = Heap::new();
        let vector = heap.alloc_vector_fill(3, fixnum(1));
        heap.vector_copy(vector, 1..4);
    }

    /// A store changes its element alone, through the funnel's one element
    /// and its ranges, up to the last element of a large vector.
    #[test]
    fn a_store_changes_its_elements_alone() {
        for len in [4, 40, 1_500] {
            let heap = new_shared_heap();
            let vector = heap.borrow_mut().alloc_vector_with(len, |_| fixnum(0));
            let next = heap.borrow_mut().alloc_vector_with(len, |_| fixnum(9));
            let instance = Instance::default();
            let mut driver = GcDriver::acquire(&heap).unwrap();
            driver.mutate(&instance, |cx| {
                // SAFETY: the word is live in the context's heap for the
                // test's extent.
                let vector = unsafe { Value::from_tagged(vector) };
                cx.store(VectorElem(vector, len - 1), Value::fixnum(1));
                cx.store_range(vector, 1, [2, 3].map(Value::fixnum).into_iter());
                cx.fill_range(vector, 0, 1, Value::fixnum(4));
            });
            drop(driver);
            let heap = heap.borrow();
            let mut expected = vec![fixnum(0); len];
            expected[..3].copy_from_slice(&[4, 2, 3].map(fixnum));
            expected[len - 1] = fixnum(1);
            assert_eq!(heap.vector_elements(vector).to_vec(), expected);
            assert_eq!(heap.vector_elements(next).to_vec(), vec![fixnum(9); len]);
        }
    }

    /// The end of a vector's elements is its length and not its padding's.
    #[test]
    #[should_panic(expected = "the vector's length is 2 but the index is 2")]
    fn a_read_of_a_vector_s_padding_is_refused() {
        let heap = Heap::new();
        let vector = heap.alloc_vector_fill(2, fixnum(1));
        heap.vector_ref(vector, 2);
    }

    #[test]
    #[should_panic(expected = "the vector's length is 2 but the index is 3")]
    fn a_range_store_past_the_end_is_refused_before_it_writes() {
        let mut heap = Heap::new();
        let vector = heap.alloc_vector_fill(2, fixnum(1));
        heap.vector_store_range(vector, 1, [fixnum(5), fixnum(6)].into_iter());
    }

    /// The release build's range check at the trust boundary (§11.3), as a
    /// pair's: a vector word whose address is outside the reservation's data
    /// is refused in every build. In CI's controls step on the plain
    /// release build.
    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn a_vector_word_outside_the_reservation_is_refused_in_every_build() {
        let heap = Heap::new();
        let below = heap.regions().data_base().get() as u64 - 64;
        // SAFETY: a forged word, read only by an accessor that must refuse
        // it.
        let forged = unsafe { TaggedValue::from_word(Word::from_raw(below | VECTOR_TAG)) };
        heap.vector_len(forged);
    }

    /// A word of another kind is refused by each accessor, in every build
    /// (#1196), as a pair's: a string's characters are no elements.
    #[test]
    fn an_accessor_refuses_another_kind_in_every_build() {
        let mut heap = Heap::new();
        let vector = heap.alloc_vector_fill(1, fixnum(1));
        let others = [
            fixnum(1),
            heap.alloc_pair(fixnum(1), fixnum(2)),
            heap.alloc_str("abcd"),
            heap.alloc_bytevector([1; 9]),
        ];
        type Access = fn(&mut Heap, TaggedValue, TaggedValue);
        let accesses: [Access; 9] = [
            |heap, v, _| assert_eq!(heap.vector_len(v), 0),
            |heap, v, _| {
                let _ = heap.vector_ref(v, 0);
            },
            |heap, v, _| {
                let _ = heap.vector_get(v, 0);
            },
            |heap, v, _| assert!(heap.vector_elements(v).is_empty()),
            |heap, v, _| heap.vector_set(v, 0, fixnum(1)),
            |heap, v, _| heap.vector_init(v, 0, fixnum(1)),
            |heap, v, _| heap.vector_store_range(v, 0, [fixnum(1)].into_iter()),
            |heap, v, _| {
                let _ = heap.vector_copy(v, 0..1);
            },
            |heap, v, vector| {
                let _ = heap.vector_append(&[vector, v]);
            },
        ];
        for other in others {
            for access in accesses {
                let message =
                    crate::heap::block_units::refusal(|| access(&mut heap, other, vector));
                assert!(message.contains("a vector is expected"), "{message}");
            }
        }
    }

    /// 5b.1's accessor assertion at an element, read alone, through the view
    /// and by a copy.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poison is a check build's"
    )]
    fn an_element_read_refuses_gc_poison() {
        let mut heap = Heap::new();
        let vector = heap.alloc_vector_fill(3, fixnum(1));
        let at = Address::new(address(vector).get() + 16);
        heap.regions().slot(at).store(GC_POISON);
        assert_eq!(heap.vector_ref(vector, 0), fixnum(1));
        // A header the poisoning sweep filled reads as a length no accessor
        // may use.
        let headless = heap.alloc_vector_fill(3, fixnum(1));
        heap.regions().slot(address(headless)).store(GC_POISON);
        type Read = fn(&mut Heap, TaggedValue) -> TaggedValue;
        let reads: [(TaggedValue, Read); 4] = [
            (vector, |heap, v| heap.vector_ref(v, 1)),
            (vector, |heap, v| heap.vector_elements(v).at(1)),
            (vector, |heap, v| heap.vector_copy(v, 0..3)),
            (headless, |heap, v| fixnum(heap.vector_len(v) as i64)),
        ];
        for (vector, read) in reads {
            let read = std::panic::AssertUnwindSafe(|| read(&mut heap, vector));
            let refused = std::panic::catch_unwind(read).unwrap_err();
            let message = refused.downcast_ref::<String>().cloned();
            let message = message.or(refused.downcast_ref::<&str>().map(|s| s.to_string()));
            assert!(message.unwrap().contains("holds GC_POISON"));
        }
    }

    /// A collection counts the vectors it kept and freed, and their bytes,
    /// small and large, in the account's live bytes.
    #[test]
    fn a_collection_counts_vectors_and_their_bytes() {
        let mut heap = Heap::new();
        let kept: Vec<TaggedValue> = LENGTHS
            .iter()
            .map(|&len| heap.alloc_vector_fill(len, fixnum(1)))
            .collect();
        for &len in &LENGTHS {
            heap.alloc_vector_fill(len, fixnum(2));
        }
        crate::heap::trace_sentinels::collect_from(&mut heap, &kept);
        assert_eq!(heap.stats().vectors, LENGTHS.len());
        assert_eq!(heap.stats().gc_last_swept, LENGTHS.len());
        let bytes: usize = LENGTHS.iter().map(|&len| vector_bytes(len)).sum();
        assert_eq!(heap.live_bytes(), bytes);
        for (&vector, len) in kept.iter().zip(LENGTHS) {
            assert_eq!(heap.vector_elements(vector).to_vec(), vec![fixnum(1); len]);
        }
        crate::heap::trace_sentinels::collect_from(&mut heap, &[]);
        assert_eq!((heap.stats().vectors, heap.live_bytes()), (0, 0));
    }
}
