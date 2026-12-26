//! Error objects, §6's conditions, in the collector's blocks
//! (`PRD/GC_PRD.md` §6; GC stage 5c.10, #1055).
//!
//! **The object** is 32 B, headered under `1111` as the kinds of
//! `heap/block_objects.rs` are. Its header's payload says which kind of
//! condition it is; then come its message, a string, its irritants, a list,
//! and a custom kind's name, a string, `#f` in every other. It goes to the
//! apart lane (5c.4): most of them are caught and dropped at once.
//!
//! **The string and the list are its own.** No accessor hands either out:
//! [`Heap::get_exception`] copies them, so a program that changes the string
//! or the list `error-object-message` or `error-object-irritants` answered
//! changes neither the object nor what they answer next. Nothing writes the
//! object after it is made.

use super::Heap;
use super::block_objects::{CONDITION, Lane, SECOND, kind_bytes};
use super::layouts::Condition;
use crate::error::ExceptionKind;
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, HeapSlot};

pub(crate) const CONDITION_BYTES: usize = kind_bytes(&Condition::LAYOUT);
const EXTRA: usize = std::mem::offset_of!(Condition, extra);

// The words `alloc_words` writes are the kind's, in order.
const _: () = {
    assert!(std::mem::offset_of!(Condition, message) == 8 && CONDITION_BYTES == 32);
    assert!(std::mem::offset_of!(Condition, irritants) == SECOND && EXTRA == 24);
};

/// The header payloads of the kinds, by [`ExceptionKind`].
const ERROR: u64 = 0;
const FILE_ERROR: u64 = 1;
const READ_ERROR: u64 = 2;
const INTERRUPT: u64 = 3;
const STACK_EXHAUSTED: u64 = 4;
const CUSTOM: u64 = 5;
const HEAP_EXHAUSTED: u64 = 6;

impl Heap {
    /// Allocate an exception object
    ///
    /// Creates a native TaggedValue exception with the given kind, message, and irritants.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_exception(
        &self,
        kind: ExceptionKind,
        message: String,
        irritants: Vec<TaggedValue>,
    ) -> TaggedValue {
        let (code, extra) = match kind {
            ExceptionKind::Error => (ERROR, TaggedValue::FALSE),
            ExceptionKind::FileError => (FILE_ERROR, TaggedValue::FALSE),
            ExceptionKind::ReadError => (READ_ERROR, TaggedValue::FALSE),
            ExceptionKind::Interrupt => (INTERRUPT, TaggedValue::FALSE),
            ExceptionKind::StackExhausted => (STACK_EXHAUSTED, TaggedValue::FALSE),
            ExceptionKind::HeapExhausted => (HEAP_EXHAUSTED, TaggedValue::FALSE),
            ExceptionKind::Custom(name) => (CUSTOM, self.alloc_string(name)),
        };
        // Each stays reachable from this frame alone until the object holds
        // it: nothing beneath an allocation collects.
        let message = self.alloc_string(message);
        let irritants = self.list_from_iter(irritants);
        self.alloc_condition(code, message, irritants, extra)
    }

    /// The object of [`Self::alloc_exception`], over words it made.
    pub(super) fn alloc_condition(
        &self,
        code: u64,
        message: TaggedValue,
        irritants: TaggedValue,
        extra: TaggedValue,
    ) -> TaggedValue {
        let words = [
            CONDITION | code << 16,
            message.raw(),
            irritants.raw(),
            extra.raw(),
        ];
        let condition = self.alloc_words(words, Lane::Apart);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            condition,
            crate::census::imp::V_EXCEPTION,
            CONDITION_BYTES,
            CONDITION_BYTES,
        );
        condition
    }

    /// The kind of the error object `tv`, or `None` if it is none: what a
    /// predicate asks, which copies neither the message nor the irritants.
    #[inline]
    pub fn exception_kind(&self, tv: TaggedValue) -> Option<ExceptionKind> {
        let (code, _) = self.headered_as(tv, CONDITION)?;
        Some(match code {
            ERROR => ExceptionKind::Error,
            FILE_ERROR => ExceptionKind::FileError,
            READ_ERROR => ExceptionKind::ReadError,
            INTERRUPT => ExceptionKind::Interrupt,
            STACK_EXHAUSTED => ExceptionKind::StackExhausted,
            HEAP_EXHAUSTED => ExceptionKind::HeapExhausted,
            CUSTOM => {
                let name = Self::read_object_word(tv, self.extra_slot(tv));
                ExceptionKind::Custom(self.get_string_as_utf8(name))
            }
            _ => unreachable!("a condition of no kind: {code}"),
        })
    }

    /// Get exception data from a TaggedValue (if it's an Exception object):
    /// its kind, its message and its irritants, copied out.
    pub fn get_exception(
        &self,
        tv: TaggedValue,
    ) -> Option<(ExceptionKind, String, Vec<TaggedValue>)> {
        Some((
            self.exception_kind(tv)?,
            self.exception_message(tv)?,
            self.exception_irritants(tv)?,
        ))
    }

    /// The error object `tv`'s message, copied out.
    pub fn exception_message(&self, tv: TaggedValue) -> Option<String> {
        let (_, message) = self.headered_as(tv, CONDITION)?;
        Some(self.get_string_as_utf8(Self::read_object_word(tv, message)))
    }

    /// The error object `tv`'s irritants, copied out of its list.
    pub fn exception_irritants(&self, tv: TaggedValue) -> Option<Vec<TaggedValue>> {
        self.headered_as(tv, CONDITION)?;
        let mut rest = Self::read_object_word(tv, self.second_slot(tv));
        let mut irritants = Vec::new();
        while rest.is_pair() {
            irritants.push(self.car(rest));
            rest = self.cdr(rest);
        }
        Some(irritants)
    }

    /// The error object `tv`'s message, its irritants' list and its custom
    /// kind's name, or `#f`: the words it holds.
    pub(super) fn condition_words(
        &self,
        tv: TaggedValue,
    ) -> Option<(TaggedValue, TaggedValue, TaggedValue)> {
        let (_, message) = self.headered_as(tv, CONDITION)?;
        Some((
            Self::read_object_word(tv, message),
            Self::read_object_word(tv, self.second_slot(tv)),
            Self::read_object_word(tv, self.extra_slot(tv)),
        ))
    }

    /// Check if value is an exception object
    #[inline]
    pub fn is_exception(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, CONDITION).is_some()
    }

    /// The last field's slot of the error object `tv`, whose header its
    /// caller has read.
    fn extra_slot(&self, tv: TaggedValue) -> &HeapSlot {
        let start = Address::of_word(tv.to_word()).get();
        self.regions().word_slot(Address::new(start + EXTRA))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::HeapObjectType;
    use crate::heap::trace_sentinels::collect_from;

    /// Every kind of error object reads back as it was made, before and
    /// after a collection that only the object keeps its parts through, and
    /// what an accessor answers is a copy.
    #[test]
    fn an_error_object_reads_back() {
        let mut heap = Heap::new();
        let kinds = [
            ExceptionKind::Error,
            ExceptionKind::FileError,
            ExceptionKind::ReadError,
            ExceptionKind::Interrupt,
            ExceptionKind::StackExhausted,
            ExceptionKind::HeapExhausted,
            ExceptionKind::Custom("härte".into()),
        ];
        let made: Vec<_> = (kinds.iter().enumerate())
            .map(|(i, kind)| {
                let irritants: Vec<_> = (0..i as i64).map(TaggedValue::fixnum).collect();
                let message = "é".repeat(i);
                let e = heap.alloc_exception(kind.clone(), message.clone(), irritants.clone());
                (e, (kind.clone(), message, irritants))
            })
            .collect();
        let roots: Vec<_> = made.iter().map(|(e, _)| *e).collect();
        for _ in 0..2 {
            for (e, parts) in &made {
                assert!(e.is_object() && heap.is_exception(*e));
                assert_eq!(heap.get_object_type(*e), HeapObjectType::Exception);
                assert_eq!(heap.type_name(*e), "error-object");
                assert_eq!(heap.exception_kind(*e).as_ref(), Some(&parts.0));
                assert_eq!(heap.get_exception(*e).as_ref(), Some(parts));
                assert_eq!(heap.exception_message(*e).as_ref(), Some(&parts.1));
                assert_eq!(heap.exception_irritants(*e).as_ref(), Some(&parts.2));
            }
            collect_from(&mut heap, &roots);
        }
        let pair = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        for other in [pair, TaggedValue::FALSE, heap.alloc_real(1e300)] {
            assert!(!heap.is_exception(other));
            assert_eq!(heap.exception_kind(other), None);
            assert_eq!(heap.get_exception(other), None);
            assert_eq!(heap.exception_message(other), None);
            assert_eq!(heap.exception_irritants(other), None);
        }
    }
}
