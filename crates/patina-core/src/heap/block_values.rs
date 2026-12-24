//! Multiple values in the collector's blocks (GC stage 5d.5, #1056;
//! `PRD/GC_PRD.md` §6): the object that carries what `values` returned where
//! that is not one value. A header, which counts them, then the values, a
//! word each, in the heap's small-object space, or, over its 8 KiB, 1,023
//! values, in a run of the large-object space's pages. Headered under `111`,
//! as the kinds of `heap/block_objects.rs` are.
//!
//! It is allocated apart (`Lane::Apart`): its consumer takes it to pieces at
//! once, so it is nearly always dead by the next major. Nothing writes one
//! after it is made. No reader is lent a slice of its values, as none is of
//! a vector's elements (5d.2), but the deprecated
//! [`Cx::get_values`](crate::Cx::get_values)'s, until 5e.

use super::block_objects::{Lane, VALUES};
use super::layouts::Values;
use super::{Heap, VectorElements, check_storable};
use crate::tagged_value::TaggedValue;
use patina_gc::Address;

/// The offset of the first value.
const FIRST: usize = 8;

/// The bytes an object of `len` values takes: §6's `8 + 8n`, rounded up to
/// a granule.
///
/// # Panics
///
/// For more values than an address space holds.
#[inline]
pub(crate) const fn values_bytes(len: usize) -> usize {
    match Values::LAYOUT.size_for(len) {
        Some(bytes) => bytes,
        None => panic!("more values than a header counts"),
    }
}

const _: () = assert!(values_bytes(0) == 16 && values_bytes(1) == 16 && values_bytes(2) == 32);

impl Heap {
    /// Allocate a native Values object (multiple return values)
    pub fn alloc_values(&mut self, values: Vec<TaggedValue>) -> TaggedValue {
        self.alloc_values_of(&values)
    }

    /// [`Self::alloc_values`], of values the caller keeps.
    fn alloc_values_of(&mut self, values: &[TaggedValue]) -> TaggedValue {
        let start = self.take_words(values_bytes(values.len()), Lane::Apart);
        // SAFETY: initializing stores into the bytes `take_words` just took,
        // the layout's size for as many values as there are, so the header
        // and each value are inside them, and where the values' number is
        // even one word more, the last granule's padding, which holds
        // fixnum 0 (Invariant W). No word names the object yet.
        unsafe {
            start.write((values.len() as u64) << 16 | VALUES);
            for (i, &value) in values.iter().enumerate() {
                check_storable(value, "values object");
                start.add(1 + i).write(value.raw());
            }
            if values.len().is_multiple_of(2) {
                start.add(1 + values.len()).write(0);
            }
        }
        let object = self.object_word(start.cast());
        #[cfg(feature = "gc-census")]
        self.census_alloc_run(object, crate::census::imp::V_VALUES, values.len());
        object
    }

    /// The single value that carries `values` — R7RS's multiple-value
    /// protocol as this implementation represents it: one value is itself,
    /// any other count (zero included) is a `#<values>` object.
    ///
    /// The rule has to be one function because it is applied in four places
    /// — the `values` primitive, the VM's `values` intercept, and each
    /// backend's continuation invocation — and when it was written out four
    /// times they did not agree: the primitive mapped zero values to
    /// `#<unspecified>`, so `(call-with-values (lambda () (values)) list)`
    /// answered `(#<unspecified>)` on the tree-walker where every other path
    /// and both references answer `()`.
    pub fn values_from(&mut self, values: Vec<TaggedValue>) -> TaggedValue {
        self.values_of(&values)
    }

    /// [`Self::values_from`], of values the caller keeps: a machine's
    /// arguments, copied once.
    pub fn values_of(&mut self, values: &[TaggedValue]) -> TaggedValue {
        match values {
            &[value] => value,
            values => self.alloc_values_of(values),
        }
    }

    /// Get native Values contents, read in place, if it is one
    #[inline]
    pub fn get_values(&self, tv: TaggedValue) -> Option<VectorElements<'_>> {
        let (len, _) = self.headered_as(tv, VALUES)?;
        let first = Address::new(Address::of_word(tv.to_word()).get() + FIRST);
        let slots = self.regions().word_slots(first, len as usize);
        Some(VectorElements::of(slots))
    }

    /// Check if value is a Values (multiple return values)
    #[inline]
    pub fn is_values(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, VALUES).is_some()
    }

    /// Get the Values contents as Vec<TaggedValue>, if it is one
    pub fn get_values_as_tagged(&self, tv: TaggedValue) -> Option<Vec<TaggedValue>> {
        Some(self.get_values(tv)?.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::HeapObjectType;
    use crate::heap::block_units::{is_large, refusal};
    use crate::heap::trace_sentinels::collect_from;
    use patina_gc::{GC_POISON, Word};

    fn fixnum(n: usize) -> TaggedValue {
        TaggedValue::fixnum(n as i64)
    }

    /// Every number of values is held, read alone and as a whole, before and
    /// after a major; its padding is fixnum 0; and it is large over 8 KiB
    /// alone.
    #[test]
    fn values_of_every_number_are_held() {
        #[cfg(not(miri))]
        const LENGTHS: [usize; 8] = [0, 1, 2, 3, 1022, 1023, 1024, 5000];
        // One of each way to allocate it, since Miri interprets every read.
        #[cfg(miri)]
        const LENGTHS: [usize; 4] = [0, 2, 3, 1024];
        let mut heap = Heap::new();
        let made = LENGTHS.map(|len| heap.alloc_values((0..len).map(fixnum).collect()));
        for _ in 0..2 {
            for (len, object) in LENGTHS.into_iter().zip(made) {
                assert!(object.is_object() && heap.is_values(object));
                assert!(!heap.is_record(object));
                assert_eq!(object.raw() & 0xF, 0b1111);
                assert_eq!(heap.get_object_type(object), HeapObjectType::Values);
                assert_eq!(heap.type_name(object), "values");
                let values = heap.get_values(object).unwrap();
                assert_eq!((values.len(), values.get(len)), (len, None));
                assert!(values.iter().eq((0..len).map(fixnum)));
                assert_eq!(heap.get_values_as_tagged(object), Some(values.to_vec()));
                assert_eq!(heap.block_object_size(object), values_bytes(len));
                assert_eq!(is_large(&heap, object), values_bytes(len) > 8192, "{len}");
                if len % 2 == 0 {
                    let start = Address::of_word(object.to_word()).get();
                    let padding = Address::new(start + 8 + 8 * len);
                    assert_eq!(heap.regions().slot(padding).load().raw(), 0);
                }
            }
            collect_from(&mut heap, &made);
        }
    }

    /// One value is itself, any other number an object; and no other word is
    /// several values.
    #[test]
    fn one_value_is_itself() {
        let mut heap = Heap::new();
        let pair = heap.alloc_pair(fixnum(1), fixnum(2));
        assert_eq!(heap.values_from(vec![pair]), pair);
        assert_eq!(heap.values_of(&[pair]), pair);
        for values in [vec![], vec![pair, pair]] {
            let object = heap.values_from(values.clone());
            assert_eq!(heap.get_values_as_tagged(object), Some(values));
        }
        let others = [
            pair,
            fixnum(1),
            heap.alloc_vector_fill(2, pair),
            heap.alloc_bytevector([1; 9]),
        ];
        for other in others {
            assert!(!heap.is_values(other) && heap.get_values(other).is_none());
        }
    }

    /// The release build's range check at the trust boundary (§11.3), as a
    /// pair's. In CI's controls step on the plain release build.
    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn a_values_word_outside_the_reservation_is_refused_in_every_build() {
        let mut heap = Heap::new();
        let tag = heap.alloc_values(vec![]).to_word().raw() & 0b1111;
        let below = heap.regions().data_base().get() as u64 - 64;
        // SAFETY: a forged word, read only by an accessor that must refuse
        // it.
        let forged = unsafe { TaggedValue::from_word(Word::from_raw(below | tag)) };
        heap.is_values(forged);
    }

    /// 5b.1's accessor assertion at the header and at a value.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poison is a check build's"
    )]
    fn a_values_read_refuses_gc_poison() {
        let mut heap = Heap::new();
        for word in [0, 2] {
            let object = heap.alloc_values(vec![fixnum(1); 3]);
            let start = Address::of_word(object.to_word()).get();
            let at = Address::new(start + 8 * word);
            heap.regions().slot(at).store(GC_POISON);
            let message = refusal(|| {
                let _ = heap.get_values(object).unwrap().at(1);
            });
            assert!(message.contains("holds GC_POISON"), "{message}");
        }
    }
}
