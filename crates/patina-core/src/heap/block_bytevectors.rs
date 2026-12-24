//! Bytevectors in the collector's blocks (GC stage 5d.3, #1056;
//! `PRD/GC_PRD.md` §6): a header, which counts the bytes, then the bytes, in
//! the small-object space, or over its 8 KiB, 8,184 bytes, in the
//! large-object space. `heap/block_units.rs` says what is a string's too:
//! what an accessor checks, that none lends a `&[u8]`, and how one is made.
//!
//! **The word** is the object's address with the tag `111`, as every other
//! headered object's until 5f, and in a check build its granule's stamp: a
//! bytevector is told from them by its header's type code. It is counted
//! with them too, as a block object.

use super::Heap;
use super::block_objects::{BYTEVECTOR, Lane};
use super::block_units::{
    Extent, copy_units, start_of, unit_array_bytes, unit_array_header, units_equal, write_run,
};
use super::layouts::Bytevector;
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, UnitSlot};
use std::ops::Range;

/// What a panic calls one.
const WHAT: &str = "bytevector";

/// The bytes a bytevector of `len` bytes takes: §6's `8 + n`, rounded up to
/// a granule. What it is charged at its allocation, and what L counts it by.
///
/// # Panics
///
/// For more bytes than an address space holds.
#[inline]
pub const fn bytevector_bytes(len: usize) -> usize {
    unit_array_bytes(&Bytevector::LAYOUT, len)
}

const _: () = {
    assert!(bytevector_bytes(0) == 16 && bytevector_bytes(8) == 16 && bytevector_bytes(9) == 32);
    assert!(unit_array_header(&Bytevector::LAYOUT, 3) == 3 << 16 | BYTEVECTOR);
};

impl Heap {
    /// Allocate a bytevector of `bytes`.
    pub fn alloc_bytevector(&mut self, bytes: impl AsRef<[u8]>) -> TaggedValue {
        let bytes = bytes.as_ref();
        let units = self.take_units::<u8>(&Bytevector::LAYOUT, bytes.len(), Lane::Pairs);
        // SAFETY: the `bytes.len()` bytes `take_units` took, which no
        // reference covers: a slice of the caller's is none of the heap's.
        unsafe { units.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
        self.bytevector_made(units)
    }

    /// Allocate a bytevector of `len` bytes, each `fill`.
    pub fn alloc_bytevector_fill(&mut self, len: usize, fill: u8) -> TaggedValue {
        let units = self.take_units::<u8>(&Bytevector::LAYOUT, len, Lane::Pairs);
        // SAFETY: the `len` bytes `take_units` took.
        unsafe { units.write_bytes(fill, len) };
        self.bytevector_made(units)
    }

    /// Allocate a bytevector of the bytes `range` of the bytevector
    /// `source`: `bytevector-copy`, each read from its place and written
    /// once. `None` where `source` is no bytevector.
    ///
    /// # Panics
    ///
    /// Where the range passes the end of `source`.
    #[track_caller]
    pub fn bytevector_copy(
        &mut self,
        source: TaggedValue,
        range: Range<usize>,
    ) -> Option<TaggedValue> {
        let extent = self.bytevector_extent(source)?;
        let units = self.take_units::<u8>(&Bytevector::LAYOUT, range.len(), Lane::Pairs);
        // SAFETY: `take_units`', of as many bytes as the run has.
        unsafe { write_run(units, 0, self.units_in(WHAT, extent, range)) };
        Some(self.bytevector_made(units))
    }

    /// Allocate a bytevector of the bytes of `sources`, one's after
    /// another's: `bytevector-append`, each read from its place and written
    /// once. `None` where one of them is no bytevector.
    pub fn bytevector_append(&mut self, sources: &[TaggedValue]) -> Option<TaggedValue> {
        // A sum past `usize` saturates, and `take_units` refuses it.
        let mut len = 0usize;
        for &source in sources {
            len = len.saturating_add(self.bytevector_len(source)?);
        }
        let units = self.take_units::<u8>(&Bytevector::LAYOUT, len, Lane::Pairs);
        let mut at = 0;
        for &source in sources {
            let run = self.bytevector_units(source)?;
            // SAFETY: `take_units`', of as many bytes as the sources have
            // together, whose lengths nothing changes under this
            // `&mut self`; `at` counts the sources' before this one.
            unsafe { write_run(units, at, run) };
            at += run.len();
        }
        Some(self.bytevector_made(units))
    }

    /// The word of the bytevector whose bytes are at `units`, `take_units`'
    /// answer.
    #[inline(always)]
    fn bytevector_made(&mut self, units: *mut u8) -> TaggedValue {
        self.block_objects_since_gc += 1;
        let object = self.object_word(start_of(units));
        #[cfg(feature = "gc-census")]
        {
            let bytes = bytevector_bytes(self.bytevector_len(object).expect("just made"));
            self.census_alloc_block(object, crate::census::imp::V_BYTEVECTOR, bytes, bytes);
        }
        object
    }

    /// The length of the bytevector `tv` and its first byte's address, or
    /// `None` for any other value.
    #[inline(always)]
    #[track_caller]
    fn bytevector_extent(&self, tv: TaggedValue) -> Option<Extent> {
        let (header, _) = self.headered(tv)?;
        (header & super::block_objects::HEADER_CODE == BYTEVECTOR)
            .then(|| Self::extent(Address::of_word(tv.to_word()), header))
    }

    /// The bytevector `tv`'s bytes, read in place, or `None` for any other
    /// value.
    #[inline]
    #[track_caller]
    fn bytevector_units(&self, tv: TaggedValue) -> Option<&[UnitSlot<u8>]> {
        let extent = self.bytevector_extent(tv)?;
        Some(self.units_in(WHAT, extent, 0..extent.0))
    }

    /// Check if value is a bytevector
    #[inline]
    pub fn is_bytevector(&self, tv: TaggedValue) -> bool {
        self.bytevector_extent(tv).is_some()
    }

    /// Check if value is a bytevector
    #[inline]
    pub fn is_any_bytevector(&self, tv: TaggedValue) -> bool {
        self.is_bytevector(tv)
    }

    /// Get bytevector length, None if not a bytevector
    #[inline]
    pub fn bytevector_len(&self, tv: TaggedValue) -> Option<usize> {
        self.bytevector_extent(tv).map(|(len, _)| len)
    }

    /// Get byte at index, None if not bytevector or out of bounds
    #[inline]
    pub fn bytevector_u8_ref(&self, tv: TaggedValue, index: usize) -> Option<u8> {
        let extent = self.bytevector_extent(tv)?;
        self.unit_in(extent, index).map(UnitSlot::get)
    }

    /// The bytes of a bytevector, copied out, or `None` for any other value.
    ///
    /// ```
    /// use patina_core::Heap;
    ///
    /// let mut heap = Heap::new();
    /// let bytes = heap.alloc_bytevector([1, 2]);
    /// assert_eq!(heap.get_bytevector_bytes(bytes), Some(vec![1, 2]));
    /// ```
    ///
    /// Never lent, since `bytevector-u8-set!` writes them in place (the gate
    /// rule of 5d.3, #1056):
    ///
    /// ```compile_fail,E0308
    /// use patina_core::Heap;
    ///
    /// let mut heap = Heap::new();
    /// let bytes = heap.alloc_bytevector([1, 2]);
    /// let lent: Option<&[u8]> = heap.get_bytevector_bytes(bytes);
    /// ```
    pub fn get_bytevector_bytes(&self, tv: TaggedValue) -> Option<Vec<u8>> {
        let units = self.bytevector_units(tv)?;
        Some(units.iter().map(UnitSlot::get).collect())
    }

    /// The bytes `range` of a bytevector, copied out, or `None` for any
    /// other value. Panics past the end.
    #[track_caller]
    pub fn bytevector_range(&self, tv: TaggedValue, range: Range<usize>) -> Option<Vec<u8>> {
        let extent = self.bytevector_extent(tv)?;
        let units: &[UnitSlot<u8>] = self.units_in(WHAT, extent, range);
        Some(units.iter().map(UnitSlot::get).collect())
    }

    /// Whether `a` and `b` are bytevectors of the same bytes, or `None`
    /// where either is another value.
    #[inline]
    pub(super) fn bytevectors_equal(&self, a: TaggedValue, b: TaggedValue) -> Option<bool> {
        let (a, b) = (self.bytevector_units(a)?, self.bytevector_units(b)?);
        Some(units_equal(a, b))
    }

    /// The hash `equal-hash` gives a bytevector: FNV-1a over its bytes.
    pub(super) fn bytevector_hash(&self, tv: TaggedValue) -> Option<u64> {
        let units = self.bytevector_units(tv)?;
        Some(units.iter().fold(0xcbf29ce484222325, |hash: u64, byte| {
            (hash ^ u64::from(byte.get())).wrapping_mul(0x100000001b3)
        }))
    }

    /// Set byte at index for a bytevector.
    /// Returns true if successful, false if not a bytevector.
    /// Panics if index is out of bounds (caller should validate).
    #[track_caller]
    pub fn bytevector_u8_set(&mut self, tv: TaggedValue, index: usize, byte: u8) -> bool {
        let Some(extent) = self.bytevector_extent(tv) else {
            return false;
        };
        match self.unit_in(extent, index) {
            Some(unit) => unit.set(byte),
            None => super::block_units::past_the_end(WHAT, index, extent.0),
        }
        true
    }

    /// Copy bytes into a bytevector at a given offset.
    /// Returns true if successful, false if not a bytevector. Panics past
    /// the end, with nothing written.
    #[track_caller]
    pub fn bytevector_copy_into(&mut self, tv: TaggedValue, at: usize, src: &[u8]) -> bool {
        let Some(extent) = self.bytevector_extent(tv) else {
            return false;
        };
        let range = at..at.saturating_add(src.len());
        for (unit, &byte) in self.units_in(WHAT, extent, range).iter().zip(src) {
            unit.set(byte);
        }
        true
    }

    /// Copy the bytes `range` of the bytevector `from` into the bytevector
    /// `to` from `at`: `bytevector-copy!`'s write, right where the two are
    /// one and the ranges overlap. Returns true if successful, false if one
    /// of them is no bytevector. Panics past either's end, with nothing
    /// written.
    #[track_caller]
    pub fn bytevector_copy_from(
        &mut self,
        to: TaggedValue,
        at: usize,
        from: TaggedValue,
        range: Range<usize>,
    ) -> bool {
        let (Some(to), Some(from)) = (self.bytevector_extent(to), self.bytevector_extent(from))
        else {
            return false;
        };
        let source: &[UnitSlot<u8>] = self.units_in(WHAT, from, range);
        let target = at..at.saturating_add(source.len());
        copy_units(self.units_in(WHAT, to, target), source);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::block_units::{LENGTHS_OF_BYTES as LENGTHS, is_large, refusal};
    use patina_gc::{GC_POISON, Word};

    /// Byte `i` of the tests' bytevectors.
    fn nth(i: usize) -> u8 {
        (i % 251) as u8
    }

    fn bytes(range: Range<usize>) -> Vec<u8> {
        range.map(nth).collect()
    }

    fn address(object: TaggedValue) -> Address {
        Address::of_word(object.to_word())
    }

    fn held(heap: &Heap, object: TaggedValue) -> Vec<u8> {
        heap.get_bytevector_bytes(object).expect("a bytevector")
    }

    /// Every length holds what it was made of, each byte read alone, as a
    /// whole and through a range; its word is a headered object's `1111` at a
    /// granule; its padding is 0; and it is large over 8 KiB alone.
    #[test]
    fn a_bytevector_of_every_length_holds_its_bytes_after_its_header() {
        let mut heap = Heap::new();
        for len in LENGTHS {
            let object = heap.alloc_bytevector(bytes(0..len));
            assert!(object.is_block_object() && heap.is_bytevector(object));
            assert_eq!(object.raw() & 0xF, 0b1111, "{len}");
            assert_eq!(heap.bytevector_len(object), Some(len));
            assert_eq!(is_large(&heap, object), bytevector_bytes(len) > 8192);
            for i in 0..len {
                assert_eq!(heap.bytevector_u8_ref(object, i), Some(nth(i)));
            }
            assert_eq!(heap.bytevector_u8_ref(object, len), None);
            assert_eq!(held(&heap, object), bytes(0..len));
            let half = heap.bytevector_range(object, len / 2..len);
            assert_eq!(half, Some(bytes(len / 2..len)));
            for at in 8 + len..bytevector_bytes(len) {
                let at = Address::new(address(object).get() + at);
                assert_eq!(heap.regions().unit::<u8>(at).get(), 0, "{len}: the padding");
            }
            assert!(heap.block_word_is_live(object));
        }
    }

    /// Each constructor makes the same bytevector, charged its bytes.
    #[test]
    fn the_constructors_agree_and_charge_the_bytevector_s_bytes() {
        let mut heap = Heap::new();
        for len in LENGTHS {
            let before = heap.bytes_allocated();
            let filled = heap.alloc_bytevector_fill(len, 7);
            let made = heap.alloc_bytevector(vec![7; len]);
            let copy = heap.bytevector_copy(made, 0..len).unwrap();
            let append = heap.bytevector_append(&[copy]).unwrap();
            let charged = heap.bytes_allocated() - before;
            assert_eq!(charged, 4 * bytevector_bytes(len) as u64, "{len}");
            for object in [filled, made, copy, append] {
                assert_eq!(held(&heap, object), vec![7; len]);
                assert!(heap.tagged_values_equal(object, filled));
            }
        }
    }

    /// A copy holds its range of the source and no more, and a concatenation
    /// its sources in order, one of them twice and one empty; the sources
    /// keep theirs. Neither is made of another kind's object.
    #[test]
    fn a_copy_and_a_concatenation_hold_their_sources_bytes() {
        let mut heap = Heap::new();
        for len in LENGTHS {
            let whole = heap.alloc_bytevector(bytes(0..len));
            for range in [0..len, len / 3..len, 0..len / 2, len..len] {
                let copy = heap.bytevector_copy(whole, range.clone()).unwrap();
                assert_eq!(held(&heap, copy), bytes(range));
            }
            let empty = heap.bytevector_append(&[]).unwrap();
            let few = heap.alloc_bytevector(bytes(0..3));
            let all = heap.bytevector_append(&[few, whole, empty, few]);
            let expected = [bytes(0..3), bytes(0..len), bytes(0..3)].concat();
            assert_eq!(held(&heap, all.unwrap()), expected);
            assert_eq!(held(&heap, whole), bytes(0..len));
        }
        let (few, string) = (heap.alloc_bytevector([1]), heap.alloc_str("a"));
        assert_eq!(heap.bytevector_copy(string, 0..1), None);
        assert_eq!(heap.bytevector_append(&[few, string]), None);
    }

    /// Each store changes its bytes alone: one, a run from a slice, and a
    /// run from a bytevector, within one either way too, as if its bytes had
    /// been read first (R7RS 6.9, `bytevector-copy!`).
    #[test]
    fn a_store_changes_its_bytes_alone() {
        for len in [100, if cfg!(miri) { 101 } else { 9_000 }] {
            let mut heap = Heap::new();
            let object = heap.alloc_bytevector_fill(len, 0xFF);
            let next = heap.alloc_bytevector(bytes(0..len));
            assert!(heap.bytevector_u8_set(object, len - 1, 1));
            assert!(heap.bytevector_copy_into(object, 1, &[2, 3]));
            assert!(heap.bytevector_copy_from(object, 3, next, 7..9));
            let mut expected = vec![0xFF; len];
            expected[1..5].copy_from_slice(&[2, 3, nth(7), nth(8)]);
            expected[len - 1] = 1;
            assert_eq!(held(&heap, object), expected);
            assert_eq!(held(&heap, next), bytes(0..len));
            for (at, from) in [(5, 0..60), (0, 5..60), (40, 0..60), (3, 3..9)] {
                let object = heap.alloc_bytevector(bytes(0..len));
                let mut expected = bytes(0..len);
                expected.copy_within(from.clone(), at);
                assert!(heap.bytevector_copy_from(object, at, object, from));
                assert_eq!(held(&heap, object), expected);
            }
        }
    }

    /// Two bytevectors are equal by their bytes, and hash alike: a
    /// difference is found at every place of a run the comparison steps over
    /// and of what is left after it.
    #[test]
    fn bytevectors_compare_by_their_bytes() {
        let mut heap = Heap::new();
        for len in [0, 1, 15, 16, 17, 40] {
            let one = heap.alloc_bytevector_fill(len, 5);
            let longer = heap.alloc_bytevector_fill(len + 1, 5);
            assert!(!heap.tagged_values_equal(one, longer));
            for i in 0..len {
                let other = heap.bytevector_copy(one, 0..len).unwrap();
                assert!(heap.tagged_values_equal(one, other) && heap.values_equal(one, other));
                assert_eq!(heap.tagged_value_hash(one), heap.tagged_value_hash(other));
                heap.bytevector_u8_set(other, i, 6);
                assert!(!heap.tagged_values_equal(one, other), "{len}: {i}");
                assert!(!heap.values_equal(one, other), "{len}: {i}");
                assert_ne!(heap.tagged_value_hash(one), heap.tagged_value_hash(other));
            }
        }
    }

    /// Each access past the end is refused, with nothing written by a run
    /// that starts inside.
    #[test]
    fn an_access_past_the_end_is_refused_before_it_writes() {
        let mut heap = Heap::new();
        let object = heap.alloc_bytevector([1, 2]);
        let longer = heap.alloc_bytevector([3, 4, 5, 6]);
        type Access = fn(&mut Heap, TaggedValue, TaggedValue);
        let accesses: [(usize, Access); 7] = [
            (2, |heap, b, _| assert!(!heap.bytevector_u8_set(b, 2, 9))),
            (3, |heap, b, _| {
                heap.bytevector_copy_into(b, 1, &[9, 9]);
            }),
            (3, |heap, b, l| {
                heap.bytevector_copy_from(b, 1, l, 0..2);
            }),
            (3, |heap, b, l| {
                heap.bytevector_copy_from(l, 0, b, 1..3);
            }),
            (3, |heap, b, _| {
                heap.bytevector_copy(b, 1..3);
            }),
            (3, |heap, b, _| drop(heap.bytevector_range(b, 1..3))),
            (usize::MAX, |heap, b, _| {
                heap.bytevector_copy_into(b, usize::MAX, &[9]);
            }),
        ];
        for (index, access) in accesses {
            let message = refusal(|| access(&mut heap, object, longer));
            let expected = format!("the bytevector's length is 2 but the index is {index}");
            assert!(message.contains(&expected), "{message}");
            assert_eq!(held(&heap, object), [1, 2]);
            assert_eq!(held(&heap, longer), [3, 4, 5, 6]);
        }
    }

    /// Every accessor answers "no bytevector" for a word of another kind, in
    /// the blocks, the arena or neither.
    #[test]
    fn an_accessor_answers_a_word_of_another_kind() {
        let mut heap = Heap::new();
        let others = [
            TaggedValue::fixnum(1),
            heap.alloc_str("ab"),
            heap.alloc_vector_fill(2, TaggedValue::NULL),
            heap.alloc_real(1.5),
            heap.alloc_vm_continuation(vec![]),
        ];
        for other in others {
            assert!(!heap.is_bytevector(other) && !heap.is_any_bytevector(other));
            assert_eq!(heap.bytevector_len(other), None);
            assert_eq!(heap.bytevector_u8_ref(other, 0), None);
            assert_eq!(heap.get_bytevector_bytes(other), None);
            assert_eq!(heap.bytevector_range(other, 0..0), None);
            assert!(!heap.bytevector_u8_set(other, 0, 1));
            assert!(!heap.bytevector_copy_into(other, 0, &[1]));
            assert!(!heap.bytevector_copy_from(other, 0, other, 0..0));
        }
    }

    /// The release build's range check at the trust boundary (§11.3), as a
    /// pair's. In CI's controls step on the plain release build.
    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn a_bytevector_word_outside_the_reservation_is_refused_in_every_build() {
        let mut heap = Heap::new();
        let object = heap.alloc_bytevector([1]);
        let tag = object.to_word().raw() & 0b1111;
        let below = heap.regions().data_base().get() as u64 - 64;
        // SAFETY: a forged word, read only by an accessor that must refuse
        // it.
        let forged = unsafe { TaggedValue::from_word(Word::from_raw(below | tag)) };
        heap.bytevector_len(forged);
    }

    /// 5b.1's accessor assertion at a bytevector's header, whose poison
    /// would read as another kind's.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poison is a check build's"
    )]
    fn a_read_refuses_gc_poison() {
        let mut heap = Heap::new();
        let object = heap.alloc_bytevector([1, 2, 3]);
        heap.regions().slot(address(object)).store(GC_POISON);
        let message = refusal(|| assert_eq!(heap.bytevector_len(object), None));
        assert!(message.contains("GC_POISON"), "{message}");
    }

    /// A collection counts the bytevectors it kept and freed, and their
    /// bytes, small and large, in the account's live bytes.
    #[test]
    fn a_collection_counts_bytevectors_and_their_bytes() {
        let mut heap = Heap::new();
        crate::heap::trace_sentinels::collect_from(&mut heap, &[]);
        let before = (heap.stats().gc_live_objects, heap.live_bytes());
        let kept: Vec<TaggedValue> = LENGTHS
            .iter()
            .map(|&len| heap.alloc_bytevector(bytes(0..len)))
            .collect();
        for len in LENGTHS {
            heap.alloc_bytevector_fill(len, 2);
        }
        crate::heap::trace_sentinels::collect_from(&mut heap, &kept);
        assert_eq!(heap.stats().gc_live_objects, before.0 + LENGTHS.len());
        assert_eq!(heap.stats().gc_last_swept, LENGTHS.len());
        let live: usize = LENGTHS.iter().map(|&len| bytevector_bytes(len)).sum();
        assert_eq!(heap.live_bytes(), before.1 + live);
        for (&object, len) in kept.iter().zip(LENGTHS) {
            assert_eq!(held(&heap, object), bytes(0..len));
        }
        crate::heap::trace_sentinels::collect_from(&mut heap, &[]);
        assert_eq!((heap.stats().gc_live_objects, heap.live_bytes()), before);
    }
}
