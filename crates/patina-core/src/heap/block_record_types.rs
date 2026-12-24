//! Record types in the collector's blocks (`PRD/GC_PRD.md` §6; GC stage
//! 5c.10, #1055), in the non-moving space.
//!
//! **The object** is §6's, 64 B, headered under `111` as the kinds of
//! `heap/block_objects.rs` are: its name, a symbol, its parent and its uid,
//! its fields' names, a vector of symbols, how many they are, its flags,
//! and its pointer mask. Nothing reads the parent, the uid, the flags or
//! the mask yet: they are `#f`, `#f` and fixnum 0 twice until something
//! does, as a binding's cell's name is (5c.8), so that the layout is §6's
//! once. The vector is the type's own, and no accessor hands it out.
//!
//! **Its identity is its address**, which never changes: each
//! [`Heap::alloc_record_type`] answers a type no other is `eq?` to
//! (`define-record-type` is generative). Nothing writes it after it is made.

use super::block_objects::{RECORD_TYPE, SECOND, kind_bytes};
use super::layouts::RecordType;
use super::{Heap, VectorElements};
use crate::tagged_value::TaggedValue;
use patina_gc::Address;

pub(crate) const RECORD_TYPE_BYTES: usize = kind_bytes(&RecordType::LAYOUT);
const FIELD_NAMES: usize = std::mem::offset_of!(RecordType, field_names);
const NFIELDS: usize = std::mem::offset_of!(RecordType, nfields);

// The words `alloc_record_type_over` writes are the kind's, in order.
const _: () = {
    assert!(std::mem::offset_of!(RecordType, name) == 8 && RECORD_TYPE_BYTES == 64);
    assert!(std::mem::offset_of!(RecordType, parent) == SECOND);
    assert!(std::mem::offset_of!(RecordType, uid) == 24 && FIELD_NAMES == 32);
    assert!(NFIELDS == 40);
    assert!(std::mem::offset_of!(RecordType, flags) == 48);
    assert!(std::mem::offset_of!(RecordType, pointer_mask) == 56);
};

impl Heap {
    /// A new record type named `name` with the fields `fields`, each
    /// interned as a symbol (4g.5, #1023). Generative: each call answers a
    /// type no other is `eq?` to, whatever its name and fields.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_record_type(&mut self, name: &str, fields: &[&str]) -> TaggedValue {
        let name = self.intern_symbol(name);
        let fields: Vec<_> = (fields.iter())
            .map(|field| self.intern_symbol(field))
            .collect();
        let fields = self.alloc_vector(fields);
        self.alloc_record_type_over(name, fields)
    }

    /// The object of [`Self::alloc_record_type`], over the name and the
    /// vector of fields' names it made.
    pub(super) fn alloc_record_type_over(
        &mut self,
        name: TaggedValue,
        fields: TaggedValue,
    ) -> TaggedValue {
        let nfields = TaggedValue::fixnum(self.vector_len(fields) as i64);
        let zero = TaggedValue::fixnum(0);
        let none = TaggedValue::FALSE;
        let record_type = self.alloc_old_words([
            RECORD_TYPE,
            name.raw(),
            none.raw(),
            none.raw(),
            fields.raw(),
            nfields.raw(),
            zero.raw(),
            zero.raw(),
        ]);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            record_type,
            crate::census::imp::V_RECORD_TYPE,
            RECORD_TYPE_BYTES,
            RECORD_TYPE_BYTES,
        );
        record_type
    }

    /// How many fields a record of the type `tv` has, or `None` if `tv` is no
    /// record type.
    #[inline(always)]
    pub(super) fn record_type_len(&self, tv: TaggedValue) -> Option<usize> {
        self.headered_as(tv, RECORD_TYPE)?;
        Some(self.fields_counted_by(tv))
    }

    /// [`Self::record_type_len`] of a record's word 0, which names a type.
    #[inline(always)]
    pub(super) fn fields_counted_by(&self, record_type: TaggedValue) -> usize {
        let start = Address::of_word(record_type.to_word()).get();
        let count = (self.regions()).word_slot(Address::new(start + NFIELDS));
        (count.load().raw() >> 3) as usize
    }

    /// Check if value is a record type descriptor
    #[inline]
    pub fn is_record_type(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, RECORD_TYPE).is_some()
    }

    /// The record type `tv`'s name and its fields' names, each a symbol's
    /// word, or `None` if `tv` is no record type (4g.5, #1023).
    #[inline]
    pub fn record_type_parts(&self, tv: TaggedValue) -> Option<(TaggedValue, VectorElements<'_>)> {
        let (name, fields) = self.record_type_words(tv)?;
        Some((name, self.vector_elements(fields)))
    }

    /// The record type `tv`'s name and the vector of its fields' names.
    pub(super) fn record_type_words(&self, tv: TaggedValue) -> Option<(TaggedValue, TaggedValue)> {
        let (_, name) = self.headered_as(tv, RECORD_TYPE)?;
        let start = Address::of_word(tv.to_word()).get();
        let fields = (self.regions()).word_slot(Address::new(start + FIELD_NAMES));
        Some((
            Self::read_object_word(tv, name),
            Self::read_object_word(tv, fields),
        ))
    }

    /// The spelling of the record type `tv`'s name, or `None` if `tv` is no
    /// record type.
    pub fn record_type_name(&self, tv: TaggedValue) -> Option<&str> {
        let (_, name) = self.headered_as(tv, RECORD_TYPE)?;
        self.get_symbol_name(Self::read_object_word(tv, name))
    }

    /// What a record of the type `tv` starts its `equal?` hash with: its
    /// type's name's hash. Two types of one name share it, and their
    /// records are told apart by `equal?`; the type's address would differ
    /// from run to run, and with it a table's order.
    pub(super) fn record_type_hash(&self, tv: TaggedValue) -> u64 {
        self.headered_as(tv, RECORD_TYPE)
            .and_then(|(_, name)| self.symbol_hash(Self::read_object_word(tv, name)))
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::HeapObjectType;
    use crate::heap::trace_sentinels::collect_from;

    /// A record type reads back, with fields and with none, before and
    /// after a collection that only it keeps its names through; two of one
    /// name are two types; and a record's hash starts with its type's name.
    #[test]
    fn a_record_type_reads_back() {
        let mut heap = Heap::new();
        let names = ["x", "a-field-name-past-any-short-one"];
        let types = [
            heap.alloc_record_type("point", &names),
            heap.alloc_record_type("point", &names),
            heap.alloc_record_type("empty", &[]),
        ];
        assert_ne!(types[0], types[1], "generative");
        for _ in 0..2 {
            for (i, &t) in types.iter().enumerate() {
                assert!(t.is_block_object() && heap.is_record_type(t));
                assert_eq!(heap.get_object_type(t), HeapObjectType::RecordType);
                assert_eq!(heap.type_name(t), "record-type");
                let (name, fields) = heap.record_type_parts(t).unwrap();
                assert_eq!(heap.get_symbol_name(name), heap.record_type_name(t));
                let spelled: Vec<_> = (fields.iter())
                    .map(|f| heap.get_symbol_name(f).unwrap())
                    .collect();
                assert_eq!(spelled, if i < 2 { &names[..] } else { &[] });
            }
            collect_from(&mut heap, &types);
        }
        assert_eq!(heap.record_type_name(types[2]), Some("empty"));
        assert_eq!(
            heap.record_type_hash(types[0]),
            heap.record_type_hash(types[1])
        );
        assert_ne!(
            heap.record_type_hash(types[0]),
            heap.record_type_hash(types[2])
        );
        let pair = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        assert!(!heap.is_record_type(pair) && heap.record_type_parts(pair).is_none());
        assert_eq!(heap.record_type_name(TaggedValue::FALSE), None);
    }
}
