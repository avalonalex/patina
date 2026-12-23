//! Vectors: their constructors, their accessors, and the view their
//! elements are read through (GC stage 5d.2, #1056).
//!
//! **No accessor lends a slice of elements.** A reader takes one element,
//! an owned copy, or a [`VectorElements`], which reads each element as it is
//! asked for: a `&[TaggedValue]` into an object's words would be undefined
//! behaviour beside a store through the object's slots, which stage 5e's
//! `&Cx` allows (#1057). On a context the view is [`Elements`], whose
//! borrow of the context keeps an allocation and a store out while it is
//! held, as the slice's did.
//!
//! **No constructor takes an owned buffer**, since an object's elements are
//! its own words: each writes them from a slice, a fill, or a function of
//! the index.

use super::account::{self, VECTOR_SLOT_BYTES};
use super::{GC_CHECK, Heap, HeapIndex, check_storable, store_word};
use crate::census::Site;
use crate::tagged_value::TaggedValue;
use crate::value::Value;
use std::cell::Ref;
use std::marker::PhantomData;
use std::ops::Range;

/// A vector's elements, read in place: what [`Heap::vector_elements`]
/// answers. It borrows the heap, and each element is read by value as it is
/// asked for.
#[derive(Clone, Copy)]
pub struct VectorElements<'h> {
    slots: &'h [TaggedValue],
}

impl<'h> VectorElements<'h> {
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
        self.slots.get(index).copied()
    }

    /// Element `index`. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn at(self, index: usize) -> TaggedValue {
        self.slots[index]
    }

    /// The `N` elements from `start`. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn array<const N: usize>(self, start: usize) -> [TaggedValue; N] {
        let run = &self.slots[start..start + N];
        std::array::from_fn(|k| run[k])
    }

    /// Each element, in order.
    #[inline]
    pub fn iter(
        self,
    ) -> impl DoubleEndedIterator<Item = TaggedValue> + ExactSizeIterator + Clone + 'h {
        self.slots.iter().copied()
    }

    /// Each element of `range`, in order. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn range(
        self,
        range: Range<usize>,
    ) -> impl DoubleEndedIterator<Item = TaggedValue> + ExactSizeIterator + Clone + 'h {
        self.slots[range].iter().copied()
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
    slots: Ref<'c, [TaggedValue]>,
    /// Invariant in `'gc`, as [`Cx`](crate::Cx)'s brand is.
    brand: PhantomData<fn(&'gc ()) -> &'gc ()>,
}

impl<'c, 'gc> Elements<'c, 'gc> {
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
    pub fn alloc_vector(&mut self, elements: impl AsRef<[TaggedValue]>) -> TaggedValue {
        let elements = elements.as_ref();
        self.alloc_vector_with(elements.len(), |i| elements[i])
    }

    /// Allocate a vector of `len` elements, each `fill`.
    pub fn alloc_vector_fill(&mut self, len: usize, fill: TaggedValue) -> TaggedValue {
        self.alloc_vector_with(len, |_| fill)
    }

    /// Allocate a vector of the `len` elements `element` answers for each
    /// index, in order.
    pub fn alloc_vector_with(
        &mut self,
        len: usize,
        element: impl FnMut(usize) -> TaggedValue,
    ) -> TaggedValue {
        let elements: Vec<TaggedValue> = (0..len).map(element).collect();
        if GC_CHECK {
            elements.iter().for_each(|&e| check_storable(e, "vector"));
        }
        self.note_alloc(VECTOR_SLOT_BYTES + account::vector_payload(&elements));
        let vector = if let Some(free) = self.free_vectors.pop() {
            self.vectors[free as usize] = elements;
            // SAFETY: `free` is the vector arena's slot just written with
            // the new vector, in this heap.
            self.vector_checks
                .reuse(unsafe { TaggedValue::vector(free) })
        } else {
            let index = self.vectors.len() as HeapIndex;
            self.vectors.push(elements);
            self.vector_checks.push();
            // SAFETY: `index` is the vector arena's slot just pushed with
            // the new vector, in this heap.
            unsafe { TaggedValue::vector(index) }
        };
        #[cfg(feature = "gc-census")]
        self.census_alloc(vector);
        vector
    }

    /// Get vector length
    #[inline(always)]
    pub fn vector_len(&self, ptr: TaggedValue) -> usize {
        debug_assert!(ptr.is_vector());
        self.vector_checks.check("vector", ptr);
        self.vectors[ptr.heap_index() as usize].len()
    }

    /// Get vector element
    #[inline(always)]
    pub fn vector_ref(&self, ptr: TaggedValue, index: usize) -> TaggedValue {
        debug_assert!(ptr.is_vector());
        self.vector_checks.check("vector", ptr);
        self.vectors[ptr.heap_index() as usize][index]
    }

    /// The element at `index`, or `None` past the end: the VM's inline
    /// `vector-ref` reads through it.
    #[inline(always)]
    pub fn vector_get(&self, ptr: TaggedValue, index: usize) -> Option<TaggedValue> {
        debug_assert!(ptr.is_vector());
        self.vector_checks.check("vector", ptr);
        self.vectors[ptr.heap_index() as usize].get(index).copied()
    }

    /// Set vector element (for vector-set!)
    #[inline(always)]
    pub(crate) fn vector_set(&mut self, ptr: TaggedValue, index: usize, value: TaggedValue) {
        self.vector_store(Site::VectorSet, ptr, index, value);
    }

    /// [`Self::vector_set`], counted in the census at `site`: the funnel's
    /// vector stores, the VM's inline `vector-set!` apart (#708).
    #[inline(always)]
    pub(crate) fn vector_store(
        &mut self,
        site: Site,
        ptr: TaggedValue,
        index: usize,
        value: TaggedValue,
    ) {
        debug_assert!(ptr.is_vector());
        self.vector_checks.check("vector", ptr);
        check_storable(value, "vector");
        crate::census::store(site, Some(ptr), value);
        store_word(&mut self.vectors[ptr.heap_index() as usize][index], value);
    }

    /// The vector `ptr`'s elements, read in place.
    #[inline]
    pub fn vector_elements(&self, ptr: TaggedValue) -> VectorElements<'_> {
        debug_assert!(ptr.is_vector());
        self.vector_checks.check("vector", ptr);
        VectorElements {
            slots: &self.vectors[ptr.heap_index() as usize],
        }
    }

    /// An initializing store into element `index` of a vector no one else
    /// has seen yet: [`Fresh::init`](crate::Fresh::init)'s write. Checked as
    /// a store is, and not counted in the census, which counts the stores
    /// into objects already made. Panics past the end.
    #[inline]
    pub(crate) fn vector_init(&mut self, ptr: TaggedValue, index: usize, value: TaggedValue) {
        debug_assert!(ptr.is_vector());
        self.vector_checks.check("vector", ptr);
        check_storable(value, "vector");
        store_word(&mut self.vectors[ptr.heap_index() as usize][index], value);
    }
}
