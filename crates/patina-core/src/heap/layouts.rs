//! `CoreModel`, the production object model (GC stage 5a.4, #1053),
//! declared with `patina_gc::declare_layouts!` (`PRD/GC_PRD.md` §6, "One
//! layout specification").
//!
//! It has two kinds: the pair (§6's first row: no header, car and cdr),
//! which every pair of the heap is since 5b.5 (#1054), and the code
//! descriptor (`T_CODE`), which every descriptor is since 5c.3 (#1055,
//! `heap/block_code.rs`). The collector's blocks hold them, and its marker
//! reads this table to trace them. The other objects are still the
//! arenas', foreign to a layout, which a major is lent as its foreign
//! space until #1057 (`heap/arena_space.rs`). What
//! the workspace reads beside the table is its walk state and its heap
//! (5a.3, #1053): a visitor of the contract is generic over the model
//! (`patina_gc::SlotVisitor<CoreModel>`), the marker drains its walk
//! state, [`TreeWalks`](crate::heap::TreeWalks), through
//! `CoreModel::drain_walks`, and the VM's walk of its frames reads the
//! [`Heap`](crate::heap::Heap) a visitor lends, for its register maps (Q1
//! (d) on #1053). The other kinds join as they move, at 5b to 5d, with
//! type codes still to be assigned: §6 fixes only the vector's.
//!
//! The pair's tag is §5's final one, `0100`, which stage 5f brings (#1058).
//! Stages 5b to 5e decode a transitional tag map, whose pair tag `011` a
//! layout's `Tag` cannot express (its heap bit, bit 2, is clear). So the
//! table aliases it (`LayoutTable::with_alias`, the `alias_tags:` clause,
//! 5b.5): a word of tag `011` names the pair in the blocks at its address,
//! for the marker, the verifier and `ObjectModel::is_reference` alike. The
//! alias replaced the `foreign_tags:` clause that named `011` as the arena
//! pair's when pairs moved (5b.5's second PR), and goes at 5f. The arenas'
//! other tags have bit 2 set, so the model needs no foreign tag.
//!
//! The descriptor's tag is `1111`, but its word keeps the transitional
//! map's `111` until 5f, so the low four bits of a descriptor's word read
//! `0111`, §5's final record tag. The header alias (`0111 => 1111`, the
//! `header_alias_tags:` clause, 5c.3) reads such a word as `1111`, by its
//! header's type code. An arena's `111` word sets none of the blocks'
//! addresses (`TaggedValue::is_arena_object`), so the marker finds no
//! block object at it and hands it to the foreign space.
//!
//! The declaration's structure is checked where it compiles: the table is a
//! free `const`, which Rust always evaluates, so a kind that breaks a rule
//! of `LayoutTable::new`'s, or a field whose type needs `Drop`, fails the
//! build of this crate. What the checks cannot test, the roles, the barrier
//! exemptions and the foreign tags, is promised beside it, in an `unsafe
//! impl patina_gc::LayoutPromise` with its reasons (T2-C (a′) on #1053,
//! `docs/GC_DESIGN.md` §7).

patina_gc::declare_layouts! {
    pub model CoreModel;
    pub table CORE_LAYOUT;
    walks: crate::heap::TreeWalks;
    heap: crate::heap::Heap;
    // Core's payload table, which a major of `MarkRegion` prunes at step 6
    // (5a.12c, `heap/arena_space.rs`).
    hosts: crate::heap::arena_space::CorePayloads;
    // The transitional tag map's pair tag, `011`, whose bit 2 is clear:
    // the pair in the blocks at the word's address, until 5f (#1058).
    alias_tags: 0b011 => Pair;
    // The transitional map's `111` at a block address, read as `1111` by
    // its header (5c.3, #1055): the code descriptor's word, until 5f.
    header_alias_tags: 0b0111 => 0b1111;
    kind Pair = 0 {
        tag: 0b0100,
        fields { car: value, cdr: value }
    }
    // A VM code descriptor, `T_CODE` (§6; 5c.3, #1055), in the non-moving
    // space, written only by its initializing stores
    // (`heap/block_code.rs`). The header's length is the constants held
    // inline in the tail; a descriptor over the space's 8 KiB holds none
    // there, and `constants` points at them in its code store entry.
    kind Code = 1 {
        tag: 0b1111,
        header: 46,
        never_barrier: true,
        fields {
            body: raw(*const ()),
            links: raw(*const ()),
            constants: raw(*const ()),
            count: fixnum,
            unit: raw(u64),
            store: host,
        },
        tail: values
    }
}

// SAFETY: the promises a declaration makes that its checks cannot test
// (T2-C (a′) on #1053): (1) the pair's two fields are both `value`, so
// every word it declares is traced; the descriptor's `count` holds the
// fixnum of its constants' number, `store` its code store entry's id
// (`HostId::to_word`), which the payload table reads back
// (`CorePayloads::id_of`), and its raw fields an address or a unit, none
// a reference; its tail holds its constants, every one traced; (2) the
// descriptor is `never_barrier`: `Heap::alloc_vm_code` writes every word
// of it before its word exists, and nothing writes one after but
// `Heap::release_vm_code`, which writes the body, links and unit raw
// fields and the `store` word, and step 8, which writes the `store` word
// of a dead descriptor in every build (`Heap::forget_dead_descriptors`),
// none of them a value; (3) of the tags whose bit 2 is clear, `000`
// (fixnum), `001` (special) and `010` (character) are immediates, and
// `011`, the pair's, names a pair in the blocks, which the alias says;
// the arenas' tags, `100` to `111`, have bit 2 set, so no foreign tag is
// needed: an arena `111` word sets none of the blocks' addresses
// (`TaggedValue::is_arena_object`), so the marker finds no block object
// there and hands it to the foreign space.
unsafe impl patina_gc::LayoutPromise for CoreModel {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TaggedValue;
    use patina_gc::layout::{FieldRole, HeaderRule, KindLayout};
    use patina_gc::{ObjectModel, Tag};

    #[test]
    fn the_model_is_the_pair_and_the_descriptor_of_section_6() {
        let table = <CoreModel as ObjectModel>::LAYOUT;
        assert_eq!(table.name(), "CoreModel");
        let kinds: &[KindLayout] = table.kinds();
        assert_eq!(kinds.len(), 2);
        let pair = &Pair::LAYOUT;
        assert_eq!(table.kind_of(Tag::new(0b0100), None), Some(Pair::KIND));
        assert_eq!(pair.header, HeaderRule::Headerless);
        assert_eq!(pair.size_for(0), Some(16));
        // Mutable, so every store is a barrier's (§6 keeps initializing
        // stores alone for code descriptors).
        assert!(!pair.never_barrier);
        // The car at `w − 4` and the cdr at `w + 4` (§5's final tag), both
        // values.
        let fields: Vec<(&str, i32, FieldRole)> = pair
            .fields
            .iter()
            .map(|field| (field.name, field.displacement(pair.tag), field.role))
            .collect();
        assert_eq!(
            fields,
            [("car", -4, FieldRole::Value), ("cdr", 4, FieldRole::Value)]
        );

        // The descriptor, `T_CODE` (5c.3, #1055): on `1111` by its header's
        // type code, and on `0111`, the transitional map's `111` at a block
        // address, by the header alias; written only by its initializing
        // stores; its constants the tail.
        let code = &Code::LAYOUT;
        assert_eq!(code.header, HeaderRule::Typed { code: 46 });
        assert_eq!(table.kind_of(Tag::new(0b1111), Some(46)), Some(Code::KIND));
        assert_eq!(table.kind_of(Tag::new(0b0111), Some(46)), Some(Code::KIND));
        assert_eq!(table.kind_of(Tag::new(0b0111), Some(47)), None);
        assert!(code.never_barrier);
        assert_eq!(code.size_for(0), Some(64));
        assert_eq!(code.size_for(1), Some(64));
        assert_eq!(code.size_for(2), Some(80));
        let roles: Vec<(&str, FieldRole)> = code
            .fields
            .iter()
            .map(|field| (field.name, field.role))
            .collect();
        assert_eq!(
            roles,
            [
                ("header", FieldRole::Header),
                ("body", FieldRole::Raw),
                ("links", FieldRole::Raw),
                ("constants", FieldRole::Raw),
                ("count", FieldRole::Fixnum),
                ("unit", FieldRole::Raw),
                ("store", FieldRole::Host),
            ]
        );
    }

    /// The model's reference predicate agrees with the heap values' own,
    /// for every tag: the pair's `011`, whose bit 2 is clear, through its
    /// alias, the arenas' tags through bit 2, and no immediate.
    #[test]
    fn every_arena_reference_is_one_of_the_model() {
        let mut heap = crate::heap::Heap::new();
        let pair = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let values = [
            TaggedValue::fixnum(-7),
            TaggedValue::fixnum(5),
            TaggedValue::NULL,
            TaggedValue::TRUE,
            TaggedValue::character('x'),
            pair,
            heap.alloc_vector(vec![pair]),
            heap.alloc_string("s".to_owned()),
            heap.intern_symbol("a-symbol"),
        ];
        for value in values {
            assert_eq!(
                CoreModel::is_reference(value.to_word()),
                value.is_heap_pointer(),
                "{:#x}",
                value.to_word().raw()
            );
        }
        assert_eq!(<CoreModel as ObjectModel>::FOREIGN_TAGS, 0);
        assert!(CoreModel::LAYOUT.names_block_object(pair.to_word()));
    }
}
