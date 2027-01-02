//! Syntax objects in the collector's blocks (#1640, stage 1 of syntax-case;
//! `PRD/macro/SYNTAX_CASE_DESIGN.md`, "Syntax Objects").
//!
//! **The object** is 32 B, headered under `1111` as the kinds of
//! `heap/block_objects.rs` are, for an identifier and for a list alike. Its
//! datum and its home are values. Three ids name entries of core's tables: its
//! scopes' set and its pending change's (`syntax_sets.rs`), and its location's
//! (`documents.rs`). Two words have room for the three:
//!
//! | Word | Bits |
//! |---|---|
//! | the header's payload, 48 | the scopes, 32, then the low half of the pending change |
//! | `entries`, a fixnum of 61 | the location, 32, then the high half of the pending change |
//!
//! `entries` is declared an `entry` ([`patina_gc::layout::FieldRole::Entry`]),
//! so the marker hands both words to [`note_syntax_entries`]. Nothing is
//! written after the object is made but the location's new number, when a sweep
//! has renumbered the document tables, and that is no reference.
//!
//! It goes to the pairs' lane, as an identifier does.

use super::block_objects::{Lane, SYNTAX, kind_bytes};
use super::documents::{Renumbering, SourceId};
use super::layouts::Syntax;
use super::syntax_sets::SetId;
use super::walks::TreeWalks;
use super::{GC_CHECK, Heap, check_storable};
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, HeapSlot, Word};

pub(crate) const SYNTAX_BYTES: usize = kind_bytes(&Syntax::LAYOUT);
const ENTRIES: usize = std::mem::offset_of!(Syntax, entries);

// The words `alloc_syntax_data` writes are the kind's, in order.
const _: () = {
    assert!(std::mem::offset_of!(Syntax, datum) == 8);
    assert!(std::mem::offset_of!(Syntax, home) == super::block_objects::SECOND);
    assert!(ENTRIES == 24 && SYNTAX_BYTES == 32);
};

/// What a syntax object holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SyntaxData {
    /// A symbol, a pair or a vector.
    pub(crate) datum: TaggedValue,
    /// A namespace's mutable specifier, or an immediate that says why there
    /// is none (`cx::syntax::Home`).
    pub(crate) home: TaggedValue,
    pub(crate) scopes: SetId,
    pub(crate) pending: SetId,
    pub(crate) source: SourceId,
}

/// The three ids as an object's two words have them: the header's payload, and
/// the fixnum in `entries`.
#[inline(always)]
fn pack(scopes: SetId, pending: SetId, source: SourceId) -> (u64, Word) {
    let (pending, source) = (u64::from(pending.bits()), source.index() as u64);
    let payload = u64::from(scopes.bits()) | (pending & 0xFFFF) << 32;
    (
        payload,
        Word::from_raw((source | (pending >> 16) << 32) << 3),
    )
}

/// [`pack`]'s three ids.
#[inline(always)]
fn unpack(payload: u64, entries: Word) -> (SetId, SetId, SourceId) {
    let entries = entries.raw() >> 3;
    (
        SetId::from_bits(payload as u32),
        SetId::from_bits((payload >> 32) as u32 & 0xFFFF | ((entries >> 32) as u32) << 16),
        SourceId::from_bits(entries as u32),
    )
}

/// `CoreModel`'s `note_entries:` for this kind: a marked object's two sets and
/// its location, recorded so that the tables' sweeps keep them.
#[inline]
pub(super) fn note_syntax_entries(walks: &mut TreeWalks, header: Word, entries: Word) {
    let (scopes, pending, source) = unpack(header.raw() >> 16, entries);
    walks.note_syntax_set(scopes.index());
    walks.note_syntax_set(pending.index());
    walks.note_source(source.index());
}

impl Heap {
    /// A syntax object of `data`'s.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub(crate) fn alloc_syntax_data(&self, data: SyntaxData) -> TaggedValue {
        let SyntaxData {
            datum,
            home,
            scopes,
            pending,
            source,
        } = data;
        if GC_CHECK {
            check_storable(datum, "syntax object");
            check_storable(home, "syntax object");
        }
        let (payload, entries) = pack(scopes, pending, source);
        let object = self.alloc_words(
            [
                SYNTAX | payload << 16,
                datum.raw(),
                home.raw(),
                entries.raw(),
            ],
            Lane::Pairs,
        );
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            object,
            crate::census::imp::V_SYNTAX,
            SYNTAX_BYTES,
            SYNTAX_BYTES,
        );
        object
    }

    /// What the syntax object `value` holds, or `None` if it is none.
    #[inline]
    pub(crate) fn syntax_data(&self, value: TaggedValue) -> Option<SyntaxData> {
        let (payload, datum) = self.headered_as(value, SYNTAX)?;
        let start = Address::of_word(value.to_word()).get();
        let entries: &HeapSlot = self.regions().word_slot(Address::new(start + ENTRIES));
        let (scopes, pending, source) = unpack(payload, entries.load());
        Some(SyntaxData {
            datum: Self::read_object_word(value, datum),
            home: Self::read_object_word(value, self.second_slot(value)),
            scopes,
            pending,
            source,
        })
    }

    /// The name of the syntax object `value`, if it is an identifier.
    pub(crate) fn syntax_name(&self, value: TaggedValue) -> Option<&str> {
        self.get_symbol_name(self.syntax_data(value)?.datum)
    }

    /// Give each live syntax object its location's new id, as
    /// [`Heap::renumber_sources`] does for the identifiers.
    pub(super) fn renumber_syntax_sources(
        &self,
        renumbering: &Renumbering,
        starts: impl FnOnce(&mut dyn FnMut(Address)),
    ) {
        starts(&mut |start| {
            let slot: &HeapSlot = self
                .regions()
                .word_slot(Address::new(start.get() + ENTRIES));
            let entries = slot.load().raw() >> 3;
            let source = renumbering.apply(SourceId::from_bits(entries as u32));
            let pending = entries & !u64::from(u32::MAX);
            slot.store(Word::from_raw((source.index() as u64 | pending) << 3));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::HeapObjectType;

    /// The three ids share two words, and each reads back whatever the others
    /// are.
    #[test]
    fn a_syntax_object_reads_back() {
        let heap = Heap::new();
        let datum = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let home = heap.intern_symbol("home");
        for bits in [0, 1, 0x1234_5678, 0xFFFF, 0x1_0000, 0xFFFF_0000, u32::MAX] {
            for at in 0..3 {
                let id = |n| if n == at { bits } else { 0x8001_7FFE };
                let data = SyntaxData {
                    datum,
                    home,
                    scopes: SetId::from_bits(id(0)),
                    pending: SetId::from_bits(id(1)),
                    source: SourceId::from_bits(id(2)),
                };
                let object = heap.alloc_syntax_data(data);
                assert_eq!(heap.syntax_data(object), Some(data));
                assert_eq!(heap.get_object_type(object), HeapObjectType::Syntax);
            }
        }
        for other in [datum, home, TaggedValue::NULL, TaggedValue::fixnum(4)] {
            assert_eq!(heap.syntax_data(other), None);
        }
    }
}
