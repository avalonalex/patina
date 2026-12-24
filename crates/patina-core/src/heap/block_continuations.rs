//! The VM's captured continuations in the collector's blocks (GC stage 5d.6,
//! #1056; `PRD/GC_PRD.md` §6, §13): a header, which counts the words, then
//! the words, in the heap's small-object space, or, over its 8 KiB, 1,023
//! words, in a run of the large-object space's pages. Two kinds of one
//! layout, a full continuation and a delimited one, each headered under
//! `111` as the kinds of `heap/block_objects.rs` are.
//!
//! The VM lays the words out (its `types::continuation`): a head of its
//! captured extents and of fixnums, then a copy of its register stack's
//! words, frames and registers (#908). Every word is a value or reads as a
//! fixnum (Invariant W), so the marker traces one word by word, as it does a
//! vector, with no knowledge of frames. The registers a frame's map calls
//! dead hold what the VM retires them with (`DEAD_SLOT` in a check build),
//! an immediate, which the marker passes over and no store into the heap
//! accepts: the allocation does not check the words, and only the VM makes
//! an object of either kind.
//!
//! One is written once, while no word names it, straight from the stack it
//! copies, with no copy between. Nothing writes it after that. Its words are
//! read as a vector's elements are, in place and by value
//! ([`VectorElements`], 5d's gate rule: no slice of values is lent of an
//! object's words).
//!
//! It is allocated apart (`Lane::Apart`): most captures are escapes, dead by
//! the next major.

use super::block_objects::{Lane, VM_CONTINUATION, VM_DELIMITED_CONTINUATION};
use super::layouts::{VmContinuation, VmDelimitedContinuation};
use super::{Heap, VectorElements};
use crate::tagged_value::TaggedValue;
use crate::value_slot::ValueSlot;
use patina_gc::Address;

/// The offset of the first word of the payload.
const FIRST: usize = 8;

/// The bytes a continuation of `len` words takes, either kind: §6's
/// `8 + 8n`, rounded up to a granule. What a capture is charged.
///
/// # Panics
///
/// For more words than a header counts.
#[inline]
pub const fn vm_continuation_bytes(len: usize) -> usize {
    match VmContinuation::LAYOUT.size_for(len) {
        Some(bytes) => bytes,
        None => panic!("more words than a header counts"),
    }
}

const _: () = {
    assert!(vm_continuation_bytes(0) == 16 && vm_continuation_bytes(8) == 80);
    // One size for both kinds: they differ in their header's code alone.
    assert!(matches!(
        VmDelimitedContinuation::LAYOUT.size_for(8),
        Some(80)
    ));
};

impl Heap {
    /// Allocate a full VM continuation (#945) of the words `head`, `more`
    /// and `stack`, in that order: the VM's head, its re-entry boundaries'
    /// ids and the frames it copies. `finish` is then lent the payload as
    /// slots, before any word names the object, to write what depends on the
    /// copy: the head's base, the bottom frame's link, and the retired
    /// registers. Charged its layout's bytes ([`vm_continuation_bytes`]).
    ///
    /// The object is unrooted until the caller stores it. Allocation polls
    /// nowhere, so what the words name needs no root but the caller's
    /// `AssertNoGc`.
    ///
    /// # Panics
    ///
    /// If `more` answers fewer items than its length says.
    #[inline]
    pub fn alloc_vm_continuation<const N: usize>(
        &mut self,
        head: [TaggedValue; N],
        more: impl ExactSizeIterator<Item = TaggedValue>,
        stack: &[ValueSlot],
        finish: impl FnOnce(&Heap, &[ValueSlot]),
    ) -> TaggedValue {
        self.fill_continuation(VM_CONTINUATION, head, more, stack, finish)
    }

    /// Allocate a delimited VM continuation of the words `head` and
    /// `stack`, as [`Self::alloc_vm_continuation`] does a full one.
    #[inline]
    pub fn alloc_vm_delimited_continuation<const N: usize>(
        &mut self,
        head: [TaggedValue; N],
        stack: &[ValueSlot],
        finish: impl FnOnce(&Heap, &[ValueSlot]),
    ) -> TaggedValue {
        let none = std::iter::empty();
        self.fill_continuation(VM_DELIMITED_CONTINUATION, head, none, stack, finish)
    }

    #[inline]
    fn fill_continuation<const N: usize>(
        &mut self,
        code: u64,
        head: [TaggedValue; N],
        mut more: impl ExactSizeIterator<Item = TaggedValue>,
        stack: &[ValueSlot],
        finish: impl FnOnce(&Heap, &[ValueSlot]),
    ) -> TaggedValue {
        let ids = more.len();
        let len = N + ids + stack.len();
        let start = self.take_words(vm_continuation_bytes(len), Lane::Apart);
        // SAFETY: initializing stores into the bytes `take_words` just took,
        // the layout's size for `len` words, so the header and each word are
        // inside them, and where `len` is even one word more, the last
        // granule's padding, which holds fixnum 0 (Invariant W): `N` words,
        // `ids` words whatever `more` answers, and one for each slot of
        // `stack`, which is no part of the object. No word names it yet.
        unsafe {
            start.write((len as u64) << 16 | code);
            let words = start.add(1);
            for (i, word) in head.into_iter().enumerate() {
                words.add(i).write(word.raw());
            }
            for i in 0..ids {
                let word = more.next().expect("as many as its length says");
                words.add(N + i).write(word.raw());
            }
            let copy = words.add(N + ids);
            for (i, slot) in stack.iter().enumerate() {
                copy.add(i).write(slot.get().raw());
            }
            if len.is_multiple_of(2) {
                words.add(len).write(0);
            }
        }
        let first = Address::new(start.addr().get() + FIRST);
        // SAFETY: each word was just written from a `TaggedValue`.
        let payload = unsafe { ValueSlot::of_slots(self.regions().word_slots(first, len)) };
        finish(self, payload);
        let object = self.object_word(start.cast());
        #[cfg(feature = "gc-census")]
        {
            let variant = if code == VM_CONTINUATION {
                crate::census::imp::V_VM_CONTINUATION
            } else {
                crate::census::imp::V_VM_DELIMITED_CONTINUATION
            };
            self.census_alloc_run(object, variant, len);
        }
        object
    }

    /// The payload of the full VM continuation `tv`, if it is one, read in
    /// place: no slice of values is lent of it (the gate rule of #1056).
    ///
    /// ```
    /// use patina_core::{Heap, TaggedValue};
    ///
    /// let heap = Heap::new();
    /// let words = heap.vm_continuation_words(TaggedValue::NULL);
    /// assert!(words.is_none());
    /// ```
    ///
    /// ```compile_fail,E0308
    /// use patina_core::{Heap, TaggedValue};
    ///
    /// let heap = Heap::new();
    /// let words: Option<&[TaggedValue]> = heap.vm_continuation_words(TaggedValue::NULL);
    /// ```
    #[inline]
    pub fn vm_continuation_words(&self, tv: TaggedValue) -> Option<VectorElements<'_>> {
        self.continuation_words(tv, VM_CONTINUATION)
    }

    /// The payload of the delimited VM continuation `tv`, if it is one.
    #[inline]
    pub fn vm_delimited_continuation_words(&self, tv: TaggedValue) -> Option<VectorElements<'_>> {
        self.continuation_words(tv, VM_DELIMITED_CONTINUATION)
    }

    #[inline]
    fn continuation_words(&self, tv: TaggedValue, code: u64) -> Option<VectorElements<'_>> {
        let (len, _) = self.headered_as(tv, code)?;
        let first = Address::new(Address::of_word(tv.to_word()).get() + FIRST);
        let slots = self.regions().word_slots(first, len as usize);
        Some(VectorElements::of(slots))
    }

    /// Returns true if `tv` is a VM continuation (full or delimited).
    #[inline]
    pub fn is_vm_continuation(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, VM_CONTINUATION).is_some()
            || self.headered_as(tv, VM_DELIMITED_CONTINUATION).is_some()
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

    /// A continuation of the words `0..len`, two of them its head and up to
    /// three after them, if a full one, its `more`.
    fn counting(heap: &mut Heap, len: usize, delimited: bool) -> TaggedValue {
        let head = [fixnum(0), fixnum(1)];
        let ids = if delimited { 0 } else { (len - 2).min(3) };
        let mut rest: Vec<_> = (2 + ids..len).map(fixnum).collect();
        let stack = ValueSlot::from_mut_slice(&mut rest);
        if delimited {
            heap.alloc_vm_delimited_continuation(head, stack, |_, _| {})
        } else {
            heap.alloc_vm_continuation(head, (2..2 + ids).map(fixnum), stack, |_, _| {})
        }
    }

    /// Every number of words is held, by either kind, before and after a
    /// major; its padding is fixnum 0; it is charged its layout's bytes, and
    /// is large over 8 KiB alone; and neither kind reads as the other.
    #[test]
    fn continuations_of_every_length_hold_their_words() {
        #[cfg(not(miri))]
        const LENGTHS: [usize; 8] = [2, 3, 8, 9, 1022, 1023, 1024, 5000];
        // One of each way to allocate it, since Miri interprets every read.
        #[cfg(miri)]
        const LENGTHS: [usize; 3] = [2, 3, 1024];
        let mut heap = Heap::new();
        let mut made = Vec::new();
        for len in LENGTHS {
            for delimited in [false, true] {
                let before = heap.bytes_allocated();
                let object = counting(&mut heap, len, delimited);
                let bytes = vm_continuation_bytes(len);
                assert_eq!(heap.bytes_allocated() - before, bytes as u64);
                made.push((len, delimited, object));
            }
        }
        for _ in 0..2 {
            for &(len, delimited, object) in &made {
                assert!(object.is_object() && heap.is_vm_continuation(object));
                assert!(heap.is_procedure(object) && heap.is_continuation(object));
                assert_eq!(object.raw() & 0xF, 0b1111);
                assert_eq!(heap.type_name(object), "continuation");
                let (kind, words, other) = if delimited {
                    (
                        HeapObjectType::VmDelimitedContinuation,
                        heap.vm_delimited_continuation_words(object),
                        heap.vm_continuation_words(object),
                    )
                } else {
                    (
                        HeapObjectType::VmContinuation,
                        heap.vm_continuation_words(object),
                        heap.vm_delimited_continuation_words(object),
                    )
                };
                assert_eq!(heap.get_object_type(object), kind);
                assert!(words.unwrap().iter().eq((0..len).map(fixnum)));
                assert!(other.is_none());
                let bytes = vm_continuation_bytes(len);
                assert_eq!(heap.block_object_size(object), bytes);
                assert_eq!(is_large(&heap, object), bytes > 8192, "{len}");
                if len % 2 == 0 {
                    let start = Address::of_word(object.to_word()).get();
                    let padding = Address::new(start + 8 + 8 * len);
                    assert_eq!(heap.regions().slot(padding).load().raw(), 0);
                }
            }
            let roots: Vec<_> = made.iter().map(|&(.., object)| object).collect();
            collect_from(&mut heap, &roots);
        }
    }

    /// `finish` is lent the whole payload, copied already, and what it
    /// writes is what the object holds; the slots copied from keep theirs.
    #[test]
    fn a_captures_last_writes_are_in_its_payload() {
        let mut heap = Heap::new();
        let mut frames = [fixnum(7), fixnum(8), fixnum(9)];
        let stack = ValueSlot::from_mut_slice(&mut frames);
        let ids = [fixnum(5)].into_iter();
        let object = heap.alloc_vm_continuation([fixnum(4)], ids, stack, |_, payload| {
            assert!(
                payload
                    .iter()
                    .map(ValueSlot::get)
                    .eq([4, 5, 7, 8, 9].map(fixnum))
            );
            payload[0].set(fixnum(40));
            payload[3].set(TaggedValue::DEAD_SLOT);
        });
        let words = heap.vm_continuation_words(object).unwrap();
        let wrote = [
            fixnum(40),
            fixnum(5),
            fixnum(7),
            TaggedValue::DEAD_SLOT,
            fixnum(9),
        ];
        assert_eq!(
            words.iter().map(|w| w.raw()).collect::<Vec<_>>(),
            wrote.map(|w| w.raw())
        );
        assert_eq!(frames, [7, 8, 9].map(fixnum));
    }

    /// An iterator that says one more than it has.
    struct Short(usize);

    impl Iterator for Short {
        type Item = TaggedValue;
        fn next(&mut self) -> Option<TaggedValue> {
            self.0 = self.0.checked_sub(1)?;
            Some(TaggedValue::NULL)
        }
        fn size_hint(&self) -> (usize, Option<usize>) {
            (self.0 + 1, Some(self.0 + 1))
        }
    }

    impl ExactSizeIterator for Short {}

    #[test]
    #[should_panic(expected = "as many as its length says")]
    fn a_short_iterator_of_ids_is_refused() {
        Heap::new().alloc_vm_continuation([fixnum(0)], Short(1), &[], |_, _| {});
    }

    /// A word of another kind is no continuation.
    #[test]
    fn an_accessor_answers_a_word_of_another_kind() {
        let mut heap = Heap::new();
        let record_type = heap.alloc_record_type("t", &["x"]);
        let others = [
            TaggedValue::NULL,
            fixnum(75),
            heap.alloc_pair(fixnum(1), TaggedValue::NULL),
            heap.alloc_vector_fill(3, TaggedValue::NULL),
            heap.alloc_values(vec![fixnum(1), fixnum(2)]),
            heap.alloc_record(record_type, &[fixnum(1)]),
        ];
        for other in others {
            assert!(!heap.is_vm_continuation(other), "{other:?}");
            assert!(heap.vm_continuation_words(other).is_none());
            assert!(heap.vm_delimited_continuation_words(other).is_none());
        }
    }

    /// The release build's range check at the trust boundary (§11.3), as a
    /// pair's. In CI's controls step on the plain release build.
    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn a_continuation_word_outside_the_reservation_is_refused_in_every_build() {
        let mut heap = Heap::new();
        let tag = counting(&mut heap, 3, false).to_word().raw() & 0b1111;
        let below = heap.regions().data_base().get() as u64 - 64;
        // SAFETY: a forged word, read only by an accessor that must refuse
        // it.
        let forged = unsafe { TaggedValue::from_word(Word::from_raw(below | tag)) };
        heap.vm_continuation_words(forged);
    }

    /// 5b.1's accessor assertion, at the header by each accessor, and at a
    /// word as it is read.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poison is a check build's"
    )]
    fn a_continuation_read_refuses_gc_poison() {
        let mut heap = Heap::new();
        let object = counting(&mut heap, 4, false);
        let start = Address::of_word(object.to_word()).get();
        let word = heap.regions().slot(Address::new(start + FIRST + 8));
        let held = word.load();
        word.store(GC_POISON);
        let read = refusal(|| _ = heap.vm_continuation_words(object).unwrap().at(1));
        assert!(read.contains("holds GC_POISON"), "{read}");
        word.store(held);
        heap.regions().slot(Address::new(start)).store(GC_POISON);
        let heap = &heap;
        for message in [
            refusal(|| _ = heap.vm_continuation_words(object)),
            refusal(|| _ = heap.vm_delimited_continuation_words(object)),
            refusal(|| _ = heap.is_vm_continuation(object)),
        ] {
            assert!(message.contains("holds GC_POISON"), "{message}");
        }
    }
}
