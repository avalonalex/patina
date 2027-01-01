//! Identifiers, §6's, in the collector's blocks (`PRD/GC_PRD.md` §6; GC
//! stage 5c.10, #1055).
//!
//! **The object** is 32 B, headered under `1111` as the kinds of
//! `heap/block_objects.rs` are. Its header's payload holds its scope set's
//! id (#788) and its two flags, `written` and `relinked`; then come its
//! name's symbol and its location's id (#791), a fixnum. It goes to the
//! pairs' lane, since the lists that program text is hold it.
//!
//! **Its two ids name entries of core's tables**, which each table's sweep
//! keeps for the identifiers a marking reached. The location's word is
//! declared an `entry` ([`patina_gc::layout::FieldRole::Entry`]), so the
//! marker hands it and the header to [`note_entries`], which records both in
//! the walk state. The document tables' sweep renumbers the entries it keeps,
//! and each live identifier's word is rewritten by [`Heap::renumber_sources`]:
//! that, and the location an expansion stamps in the context that made the
//! identifier, are the only writes after it is made, neither of a reference.

use super::block_objects::{HEADER_CODE, IDENTIFIER, Lane, MACRO, SYNTAX, kind_bytes};
use super::documents::{Renumbering, SourceId};
use super::layouts::Identifier;
use super::scope_sets::ScopeSetId;
use super::walks::TreeWalks;
use super::{Heap, IdentifierData};
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, HeapSlot, Word};

pub(crate) const IDENTIFIER_BYTES: usize = kind_bytes(&Identifier::LAYOUT);
const SOURCE: usize = std::mem::offset_of!(Identifier, source);

// The words `alloc_words` writes are the kind's, in order.
const _: () = {
    assert!(std::mem::offset_of!(Identifier, name) == 8 && SOURCE == super::block_objects::SECOND);
    assert!(IDENTIFIER_BYTES == 32);
};

/// The header payload's bits past the set's id, 32 of them.
const WRITTEN: u64 = 1 << 32;
const RELINKED: u64 = 1 << 33;

/// The scope set's id in an identifier's header payload.
#[inline(always)]
fn set_of(payload: u64) -> ScopeSetId {
    ScopeSetId::from_bits(payload as u32)
}

/// The location's id in an identifier's word: a fixnum.
#[inline(always)]
fn source_of(word: Word) -> SourceId {
    SourceId::from_bits((word.raw() >> 3) as u32)
}

/// The word of a location's id.
#[inline(always)]
fn source_word(source: SourceId) -> Word {
    Word::from_raw((source.index() as u64) << 3)
}

/// `CoreModel`'s `note_entries:`: a marked identifier's scope set and
/// location, a marked macro's template scopes' set (`heap/block_macros.rs`),
/// or a marked syntax object's two sets and location
/// (`heap/block_syntax.rs`), recorded so that the tables' sweeps keep them.
#[inline]
pub(crate) fn note_entries(walks: &mut TreeWalks, header: Word, entry: Word) {
    if header.raw() & HEADER_CODE == MACRO {
        walks.note_scope_set(super::block_macros::set_of(entry).index());
        return;
    }
    if header.raw() & HEADER_CODE == SYNTAX {
        super::block_syntax::note_syntax_entries(walks, header, entry);
        return;
    }
    walks.note_scope_set(set_of(header.raw() >> 16).index());
    walks.note_source(source_of(entry).index());
}

impl Heap {
    /// An identifier of `data`'s: the one maker of the object, whose callers
    /// say what each field may be ([`IdentifierData`]).
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub(super) fn alloc_identifier_data(&self, data: IdentifierData) -> TaggedValue {
        let IdentifierData {
            name,
            scopes,
            source,
            written,
            relinked,
        } = data;
        let payload = scopes.index() as u64
            | if written { WRITTEN } else { 0 }
            | if relinked { RELINKED } else { 0 };
        let identifier = self.alloc_words(
            [
                IDENTIFIER | payload << 16,
                name.raw(),
                source_word(source).raw(),
                0,
            ],
            Lane::Pairs,
        );
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            identifier,
            crate::census::imp::V_IDENTIFIER,
            IDENTIFIER_BYTES,
            IDENTIFIER_BYTES,
        );
        identifier
    }

    /// The identifier `value`'s payload, copied out, or `None` if `value`
    /// is no identifier (#791).
    #[inline]
    pub(crate) fn identifier(&self, value: TaggedValue) -> Option<IdentifierData> {
        let (payload, name) = self.headered_as(value, IDENTIFIER)?;
        Some(IdentifierData {
            name: Self::read_object_word(value, name),
            scopes: set_of(payload),
            source: source_of(self.second_slot(value).load()),
            written: payload & WRITTEN != 0,
            relinked: payload & RELINKED != 0,
        })
    }

    /// The identifier `value`'s name and its set's id, without the rest.
    #[inline]
    pub(super) fn identifier_name(&self, value: TaggedValue) -> Option<(TaggedValue, ScopeSetId)> {
        let (payload, name) = self.headered_as(value, IDENTIFIER)?;
        Some((Self::read_object_word(value, name), set_of(payload)))
    }

    /// Check if value is an identifier
    #[inline]
    pub fn is_identifier(&self, value: TaggedValue) -> bool {
        self.headered_as(value, IDENTIFIER).is_some()
    }

    /// Whether `value` is an identifier relinking renamed (#837), whose name
    /// is bound nowhere. Raw (`docs/README.md`): the macro compiler's
    /// plumbing.
    pub fn is_relinked_identifier(&self, value: TaggedValue) -> bool {
        self.headered_as(value, IDENTIFIER)
            .is_some_and(|(payload, _)| payload & RELINKED != 0)
    }

    /// Whether `value` is an identifier the reader wrote, which has the
    /// binding behavior of a symbol.
    pub fn is_source_identifier(&self, value: TaggedValue) -> bool {
        self.headered_as(value, IDENTIFIER)
            .is_some_and(|(payload, _)| payload & WRITTEN != 0)
    }

    /// Give the identifier `value` the location `source`: its payload's one
    /// write after it is made, a renumbering apart. Only for an identifier
    /// made in the context that calls this, beneath which nothing collects:
    /// the reader's, a template's instantiation, and an expansion's stamp of
    /// the copies the expansion made (`heap/documents.rs`, "Ids are set
    /// before a collection sees them").
    pub(crate) fn set_identifier_source(&self, value: TaggedValue, source: SourceId) {
        assert!(
            self.is_identifier(value),
            "set_identifier_source on a non-identifier"
        );
        self.second_slot(value).store(source_word(source));
    }

    /// Give each live identifier its location's new id, after a sweep that
    /// moved an entry: `starts` hands over the start of each one the marking
    /// kept.
    pub(super) fn renumber_sources(
        &self,
        renumbering: &Renumbering,
        starts: impl FnOnce(&mut dyn FnMut(Address)),
    ) {
        starts(&mut |start| {
            let slot: &HeapSlot = self.regions().word_slot(Address::new(start.get() + SOURCE));
            slot.store(source_word(renumbering.apply(source_of(slot.load()))));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::HeapObjectType;

    /// Each combination of the ids and flags reads back, and nothing else
    /// answers as an identifier.
    #[test]
    fn an_identifier_reads_back() {
        let heap = Heap::new();
        let name = heap.intern_symbol("x");
        for (scopes, source) in [(0, 0), (1, 7), (u32::MAX, u32::MAX)] {
            for (written, relinked) in [(false, false), (true, false), (false, true), (true, true)]
            {
                let id = heap.alloc_identifier_data(IdentifierData {
                    name,
                    scopes: ScopeSetId::from_bits(scopes),
                    source: SourceId::from_bits(source),
                    written,
                    relinked,
                });
                assert!(id.is_object() && heap.is_identifier(id));
                assert_eq!(heap.get_object_type(id), HeapObjectType::Identifier);
                assert_eq!(heap.is_source_identifier(id), written);
                assert_eq!(heap.is_relinked_identifier(id), relinked);
                let read = heap.identifier(id).unwrap();
                assert_eq!(read.name, name);
                assert_eq!(
                    (read.scopes.index(), read.source.index()),
                    (scopes as usize, source as usize)
                );
                assert_eq!((read.written, read.relinked), (written, relinked));
                heap.set_identifier_source(id, SourceId::from_bits(3));
                assert_eq!(heap.identifier(id).unwrap().source.index(), 3);
                assert_eq!(heap.identifier(id).unwrap().scopes.index(), scopes as usize);
            }
        }
        let pair = heap.alloc_pair(name, TaggedValue::NULL);
        for other in [name, pair, TaggedValue::NULL, TaggedValue::fixnum(4)] {
            assert!(!heap.is_identifier(other) && !heap.is_source_identifier(other));
            assert!(!heap.is_relinked_identifier(other));
            assert!(heap.identifier(other).is_none());
        }
    }
}
