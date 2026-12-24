//! A program's records in the collector's blocks (GC stage 5d.5, #1056;
//! `PRD/GC_PRD.md` §6): the type's word, then the fields, a word each, in
//! the heap's small-object space, or, over its 8 KiB, 1,023 fields, in a run
//! of the large-object space's pages. Every record is here since 5d.5, which
//! deleted its arena variant. (A *binding* record, which no program holds,
//! is `heap/block_records.rs`'s.)
//!
//! **No header.** A record has as many fields as its type's `nfields` says
//! (`heap/block_record_types.rs`), which the collector reads to size it (the
//! kind's `length:` clause), as it reads a closure's count in its code
//! descriptor. So a record is made only of a type whose count is its own,
//! which the allocation asserts in every build, and nothing writes a type's
//! count or a record's type after. A type is in the non-moving space, and
//! the record holds it, so it is there to be read while the record is.
//!
//! **The word.** The object's address with the tag `111` that every object
//! shares until 5f, and bit 3 clear, where every other block object's word
//! sets it: a block address is 16-aligned, so the bit is free. The low four
//! bits, `0111`, are §5's final tag for a record, and the others' `1111`
//! theirs. In a check build its granule's stamp is in bits 48–63.
//!
//! **What each accessor checks.** Every build refuses an address outside the
//! reservation's data, at the trust boundary (§11.3), and an index past the
//! type's count, and reads the type, its count and each field through slots
//! that are range-checked too. A check build also refuses a stale stamp and
//! a word that is `GC_POISON`. A field is written by
//! [`Heap::write_record_field`] alone, beneath the funnel
//! ([`RecordField`](crate::RecordField), #1024).

use super::block_objects::Lane;
use super::layouts::Record;
use super::{GC_CHECK, Heap, VectorElements, check_storable};
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, GC_POISON, HeapSlot, Word};

/// A record's tag: `111`, with bit 3 clear.
const RECORD_TAG: u64 = 0b0111;

/// The offset of a record's first field.
const FIELDS: usize = 8;

/// The bytes a record of `len` fields takes: §6's `8 + 8n`, rounded up to a
/// granule.
///
/// # Panics
///
/// For more fields than an address space holds.
#[inline(always)]
pub(crate) const fn record_bytes(len: usize) -> usize {
    match Record::LAYOUT.size_for(len) {
        Some(bytes) => bytes,
        None => panic!("a record of more fields than a type counts"),
    }
}

const _: () = {
    assert!(std::mem::offset_of!(Record, record_type) == 0);
    assert!(record_bytes(0) == 16 && record_bytes(1) == 16 && record_bytes(2) == 32);
};

/// The panic of a record made of a type whose count is not its own.
#[cold]
#[inline(never)]
#[track_caller]
fn record_of_another_type(record_type: TaggedValue, len: usize, count: Option<usize>) -> ! {
    match count {
        None => panic!("alloc_record: {record_type:?} is no record type"),
        Some(count) => panic!("a record of {len} fields of a type of {count}"),
    }
}

/// The panic of an accessor that read `GC_POISON`.
#[cold]
#[inline(never)]
#[track_caller]
fn read_poison(record: TaggedValue) -> ! {
    panic!(
        "a record {:#018x} holds GC_POISON: a stale reference read granules the poisoning \
         sweep freed (5b.1)",
        record.raw()
    )
}

impl Heap {
    /// Allocate a native record instance of the type `record_type`, a
    /// `RecordType` object, its fields copied from `fields`: only the funnel
    /// writes them afterwards, through `&mut Heap` (#708, #1024).
    ///
    /// # Panics
    ///
    /// If `record_type` is no record type, or its count of fields is not
    /// `fields.len()`; while a collection has the collector out.
    pub fn alloc_record(
        &mut self,
        record_type: TaggedValue,
        fields: &[TaggedValue],
    ) -> TaggedValue {
        // The collector sizes the record by its type's count: one that is
        // not its own would have it trace past the record, or stop short.
        let count = self.record_type_len(record_type);
        if count != Some(fields.len()) {
            record_of_another_type(record_type, fields.len(), count);
        }
        let start = self.take_words(record_bytes(fields.len()), Lane::Pairs);
        // SAFETY: initializing stores into the bytes `take_words` just took,
        // the layout's size for as many fields as there are, so the type's
        // word and each field's are inside them, and where the fields' number
        // is even one word more, the last granule's padding, which holds
        // fixnum 0 (Invariant W). No word names the object yet.
        unsafe {
            start.write(record_type.raw());
            for (i, &field) in fields.iter().enumerate() {
                check_storable(field, "record");
                start.add(1 + i).write(field.raw());
            }
            if fields.len().is_multiple_of(2) {
                start.add(1 + fields.len()).write(0);
            }
        }
        let address = start.addr().get() as u64;
        // As `Heap::object_word`'s: an arena `111` word is told from this
        // one by a bit no address of Miri's reservation sets.
        #[cfg(miri)]
        assert!(address < TaggedValue::MIRI_ARENA);
        let word = self.regions().stamped(Word::from_raw(address | RECORD_TAG));
        // SAFETY: the word names the record just made in this heap's spaces,
        // stamped as its granule is.
        let record = unsafe { TaggedValue::from_word(word) };
        #[cfg(feature = "gc-census")]
        self.census_alloc_run(record, crate::census::imp::V_RECORD, fields.len());
        record
    }

    /// The type of the record `tv`, and the record's address: its address
    /// checked to be in the data in every build, and its stamp in a check
    /// build. `None` for any other word.
    #[inline(always)]
    #[track_caller]
    fn record_start(&self, tv: TaggedValue) -> Option<(TaggedValue, Address)> {
        if !tv.is_record_word() {
            return None;
        }
        let regions = self.regions();
        let word = tv.to_word();
        regions.check_stamp(word);
        let (first, _) = regions.granule_slots_of(word);
        let first = first.load();
        if GC_CHECK && first == GC_POISON {
            read_poison(tv);
        }
        // SAFETY: word 0 of a record the allocation made, its type's word,
        // which nothing writes after.
        Some((
            unsafe { TaggedValue::from_word(first) },
            Address::of_word(word),
        ))
    }

    /// Whether `tv` is a record.
    #[inline]
    pub fn is_record(&self, tv: TaggedValue) -> bool {
        self.record_start(tv).is_some()
    }

    /// The type of the record `tv`, the record-type object it was made with
    /// (4g.4, #1022), or `None` if `tv` is no record.
    #[inline]
    pub(crate) fn record_type_of(&self, tv: TaggedValue) -> Option<TaggedValue> {
        Some(self.record_start(tv)?.0)
    }

    /// The record `tv`'s type word and its fields, if it is a record.
    /// Crate-private, as the funnel's: a record's field is written through
    /// [`RecordField`](crate::RecordField) (#708).
    #[inline]
    pub(crate) fn get_record(&self, tv: TaggedValue) -> Option<(TaggedValue, VectorElements<'_>)> {
        let (record_type, start) = self.record_start(tv)?;
        let len = self.fields_counted_by(record_type);
        let first = Address::new(start.get() + FIELDS);
        let fields = VectorElements::of(self.regions().word_slots(first, len));
        Some((record_type, fields))
    }

    /// How many fields the record `tv` has, or `None` if `tv` is no record:
    /// its type's count, read with no view of the fields, since a store asks
    /// it of the record it is about to write.
    #[inline]
    pub(crate) fn record_len(&self, tv: TaggedValue) -> Option<usize> {
        let (record_type, _) = self.record_start(tv)?;
        Some(self.fields_counted_by(record_type))
    }

    /// The slot of field `index` of the record `tv`, or `None` where `tv` is
    /// no record, or `Some(None)` where it has no such field.
    #[inline(always)]
    fn field_slot(&self, tv: TaggedValue, index: usize) -> Option<Option<&HeapSlot>> {
        let (record_type, start) = self.record_start(tv)?;
        Some((index < self.fields_counted_by(record_type)).then(|| {
            let at = Address::new(start.get() + FIELDS + 8 * index);
            self.regions().word_slot(at)
        }))
    }

    /// Field `index` of the record `tv`, or `None` if `tv` is no record or
    /// has no such field.
    #[inline]
    pub(crate) fn record_ref(&self, tv: TaggedValue, index: usize) -> Option<TaggedValue> {
        let slot = self.field_slot(tv, index)??;
        Some(Self::read_object_word(tv, slot))
    }

    /// The funnel's write of the record `record`'s field `index` (4g.6,
    /// #1024), as [`Self::write_mutable_cell`] writes a cell's value.
    pub(crate) fn write_record_field(
        &mut self,
        record: TaggedValue,
        index: usize,
        value: TaggedValue,
    ) -> Result<(), &'static str> {
        let Some(slot) = self.field_slot(record, index) else {
            return Err("a record's field of a non-record");
        };
        let Some(slot) = slot else {
            return Err("a record's field past its last");
        };
        check_storable(value, "record");
        crate::census::store(crate::census::Site::RecordSet, Some(record), value);
        slot.store(value.to_word());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::HeapObjectType;
    use crate::heap::block_units::{is_large, refusal};
    use crate::heap::trace_sentinels::collect_from;

    /// Either side of a granule, of the small-object space's largest object
    /// and of a page.
    const LENGTHS: [usize; 9] = [0, 1, 2, 3, 31, 1022, 1023, 1024, 5000];

    fn fixnum(n: usize) -> TaggedValue {
        TaggedValue::fixnum(n as i64)
    }

    /// A record of `len` fields, each its index, and its type.
    fn record_of(heap: &mut Heap, len: usize) -> (TaggedValue, TaggedValue) {
        let record_type = heap.alloc_record_type("t", &vec!["f"; len]);
        let fields: Vec<_> = (0..len).map(fixnum).collect();
        (heap.alloc_record(record_type, &fields), record_type)
    }

    fn address(record: TaggedValue) -> usize {
        Address::of_word(record.to_word()).get()
    }

    /// Every length holds its type and its fields, each read alone and as a
    /// whole, before and after a major that only the record is rooted
    /// through; its word is `111` with bit 3 clear, where its type's sets
    /// it; its padding is fixnum 0; and it is large over 8 KiB alone.
    #[test]
    fn a_record_of_every_length_holds_its_type_and_its_fields() {
        let mut heap = Heap::new();
        let made = LENGTHS.map(|len| record_of(&mut heap, len));
        for _ in 0..2 {
            for (len, (record, record_type)) in LENGTHS.into_iter().zip(made) {
                assert!(record.is_block_object() && heap.is_record(record));
                assert_eq!(
                    (record.raw() & 0xF, record_type.raw() & 0xF),
                    (0b0111, 0b1111)
                );
                assert_eq!(heap.get_object_type(record), HeapObjectType::Record);
                assert_eq!(heap.type_name(record), "record");
                assert_eq!(heap.record_type_of(record), Some(record_type));
                assert_eq!(heap.record_type_len(record_type), Some(len));
                let (read_type, fields) = heap.get_record(record).unwrap();
                assert_eq!((read_type, fields.len()), (record_type, len));
                assert_eq!(heap.record_len(record), Some(len));
                assert!(fields.iter().eq((0..len).map(fixnum)));
                assert_eq!(heap.record_ref(record, len), None);
                for i in 0..len {
                    assert_eq!(heap.record_ref(record, i), Some(fixnum(i)));
                }
                assert_eq!(heap.block_object_size(record), record_bytes(len));
                assert_eq!(is_large(&heap, record), record_bytes(len) > 8192, "{len}");
                if len % 2 == 0 {
                    let padding = Address::new(address(record) + 8 + 8 * len);
                    assert_eq!(heap.regions().slot(padding).load().raw(), 0);
                }
            }
            collect_from(&mut heap, &made.map(|(record, _)| record));
        }
    }

    /// A field is written, read back and kept, the last of a large record's
    /// too, and a write past the end or to no record is refused with nothing
    /// written.
    #[test]
    fn a_field_is_written_in_place() {
        let mut heap = Heap::new();
        let objects = [2, 3000].map(|len| (record_of(&mut heap, len).0, len));
        for (record, len) in objects {
            let value = heap.alloc_pair(fixnum(len), TaggedValue::NULL);
            assert_eq!(heap.write_record_field(record, len - 1, value), Ok(()));
            let past = heap.write_record_field(record, len, value);
            assert_eq!(past, Err("a record's field past its last"));
        }
        let no_record = heap.write_record_field(TaggedValue::NULL, 0, fixnum(1));
        assert_eq!(no_record, Err("a record's field of a non-record"));
        collect_from(&mut heap, &objects.map(|(record, _)| record));
        for (record, len) in objects {
            let value = heap.record_ref(record, len - 1).unwrap();
            assert_eq!(heap.car(value), fixnum(len));
            assert_eq!(heap.record_ref(record, 0), Some(fixnum(0)));
        }
    }

    /// Every accessor answers "no record" for a word of another kind, in the
    /// blocks, the arena (at an even index and an odd one, whose words'
    /// fourth bits differ) or neither.
    #[test]
    fn an_accessor_answers_a_word_of_another_kind() {
        let mut heap = Heap::new();
        let (record, record_type) = record_of(&mut heap, 1);
        let others = [
            fixnum(1),
            TaggedValue::NULL,
            record_type,
            heap.alloc_pair(record, record),
            heap.alloc_vector_fill(2, record),
            heap.alloc_values(vec![record, record]),
            heap.alloc_real(1.5),
            heap.alloc_vm_continuation(vec![record]),
            heap.alloc_vm_continuation(vec![record]),
        ];
        for other in others {
            assert!(!heap.is_record(other) && heap.record_type_of(other).is_none());
            assert!(heap.get_record(other).is_none() && heap.record_ref(other, 0).is_none());
            assert_eq!(heap.record_len(other), None);
            assert!(heap.write_record_field(other, 0, fixnum(1)).is_err());
            assert_ne!(heap.type_name(other), "record");
        }
        assert!(!heap.is_values(record) && !heap.is_record_type(record));
    }

    /// The collector sizes a record by its type, so one is made of a type of
    /// its own count alone, in every build.
    #[test]
    fn a_record_of_another_count_or_of_no_type_is_refused_in_every_build() {
        let mut heap = Heap::new();
        let (record, record_type) = record_of(&mut heap, 2);
        for len in [1, 3] {
            let fields = vec![TaggedValue::NULL; len];
            let message = refusal(|| {
                let _ = heap.alloc_record(record_type, &fields);
            });
            assert!(message.contains("fields of a type of 2"), "{message}");
        }
        for no_type in [record, fixnum(2), TaggedValue::FALSE] {
            let message = refusal(|| {
                let _ = heap.alloc_record(no_type, &[]);
            });
            assert!(message.contains("is no record type"), "{message}");
        }
    }

    /// The release build's range check at the trust boundary (§11.3), as a
    /// pair's. In CI's controls step on the plain release build.
    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn a_record_word_outside_the_reservation_is_refused_in_every_build() {
        let heap = Heap::new();
        let below = heap.regions().data_base().get() as u64 - 64;
        // SAFETY: a forged word, read only by an accessor that must refuse
        // it.
        let forged = unsafe { TaggedValue::from_word(Word::from_raw(below | RECORD_TAG)) };
        heap.is_record(forged);
    }

    /// 5b.1's accessor assertion at a record's type and at a field.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poison is a check build's"
    )]
    fn a_record_read_refuses_gc_poison() {
        let mut heap = Heap::new();
        for (word, reads_type) in [(0, true), (2, false)] {
            let (record, record_type) = record_of(&mut heap, 3);
            let at = Address::new(address(record) + 8 * word);
            heap.regions().slot(at).store(GC_POISON);
            if reads_type {
                let message = refusal(|| {
                    let _ = heap.record_type_of(record);
                });
                assert!(message.contains("a record 0x"), "{message}");
            } else {
                assert_eq!(heap.record_type_of(record), Some(record_type));
            }
            for read in [
                (|heap, r| {
                    let _ = heap.record_ref(r, 1);
                }) as fn(&Heap, TaggedValue),
                |heap, r| {
                    let _ = heap.get_record(r).unwrap().1.at(1);
                },
            ] {
                let message = refusal(|| read(&heap, record));
                assert!(message.contains("holds GC_POISON"), "{message}");
            }
        }
    }

    /// `equal?` and its hash look into a record as they did in the arena:
    /// by type and field by field, and a cycle ends.
    #[test]
    fn equal_looks_into_a_record() {
        let mut heap = Heap::new();
        let t = heap.alloc_record_type("t", &["a", "b"]);
        let u = heap.alloc_record_type("t", &["a", "b"]);
        let texts = [0; 3].map(|_| heap.alloc_str("same"));
        let made = |heap: &mut Heap, t, text| heap.alloc_record(t, &[fixnum(1), text]);
        let a = made(&mut heap, t, texts[0]);
        let b = made(&mut heap, t, texts[1]);
        let of_another_type = made(&mut heap, u, texts[2]);
        assert!(heap.tagged_values_equal(a, b) && heap.values_equal(a, b));
        assert_eq!(heap.tagged_value_hash(a), heap.tagged_value_hash(b));
        assert!(!heap.tagged_values_equal(a, of_another_type));
        assert!(!heap.values_equal(a, of_another_type));
        heap.write_record_field(b, 0, fixnum(2)).unwrap();
        assert!(!heap.tagged_values_equal(a, b) && !heap.values_equal(a, b));
        for record in [a, b] {
            heap.write_record_field(record, 0, fixnum(1)).unwrap();
            heap.write_record_field(record, 1, record).unwrap();
        }
        assert!(heap.tagged_values_equal(a, b));
    }
}
