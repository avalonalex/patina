//! `CoreModel`, the production object model (GC stage 5a.4, #1053),
//! declared with `patina_gc::declare_layouts!` (`PRD/GC_PRD.md` §6, "One
//! layout specification").
//!
//! It has one kind, the pair (§6's first row: no header, car and cdr).
//! Nothing in the workspace reads its table yet: the arena heap's objects
//! are all foreign to a layout, and its `GcAttrs` name the empty table
//! (`LayoutTable::EMPTY`). What the workspace reads is its walk state and
//! its heap (5a.3, #1053): a visitor of the contract is generic over the
//! model (`patina_gc::SlotVisitor<CoreModel>`), the marker drains its walk
//! state, [`TreeWalks`](crate::heap::TreeWalks), through
//! `CoreModel::drain_walks`, and the VM's walk of its frames reads the
//! arena [`Heap`](crate::heap::Heap) a visitor lends, for its register maps
//! (Q1 (d) on #1053). §14's
//! `ActiveGc = MarkRegion<CoreModel>` names it at 5a.12c, with every kind
//! still foreign, and the pair is the first kind to move into blocks, at
//! stage 5b (#1054). The other kinds join as they move, at 5b to 5d, with
//! type codes still to be assigned: §6 fixes only the vector's.
//!
//! The pair's tag is §5's final one, `0100`, which stage 5f brings (#1058).
//! Stages 5b to 5e decode a transitional tag map, whose pair tag `011` a
//! layout's `Tag` cannot express (its heap bit, bit 2, is clear). 5b
//! decided how a moved pair is described before 5f: an alias
//! (`LayoutTable::with_alias`, the `alias_tags:` clause), under which a
//! word of tag `011` names the pair in the blocks at its address. It
//! replaces `foreign_tags:` below when pairs move (5b.5's second PR, #1054)
//! and goes at 5f.
//!
//! Its `foreign_tags` name the arena pair's tag, `011`, as a reference
//! (`ObjectModel::FOREIGN_TAGS`): a marker of the model hands a word of
//! that tag to the foreign space, the arenas from 5a.12c to #1057, where it
//! would otherwise take it for an immediate. The arenas' other tags have
//! bit 2 set.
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
    // The arena pair's tag, `011`, whose bit 2 is clear: a reference to
    // the foreign space core lends a major from 5a.12c to #1057.
    foreign_tags: 1 << 0b011;
    kind Pair = 0 {
        tag: 0b0100,
        fields { car: value, cdr: value }
    }
}

// SAFETY: the promises a declaration makes that its checks cannot test
// (T2-C (a′) on #1053): (1) the pair's two fields are both `value`, so
// every word it declares is traced, and it declares no `fixnum`, `host` or
// `link` field to keep a reference from; (2) no kind is `never_barrier`;
// (3) of the tags whose bit 2 is clear, `000` (fixnum), `001` (special)
// and `010` (character) are immediates, and `011`, the arena pair's, is
// the one that names an object of the arenas, which `foreign_tags` names;
// the arenas' other tags, `100` to `111`, have bit 2 set.
unsafe impl patina_gc::LayoutPromise for CoreModel {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TaggedValue;
    use patina_gc::layout::{FieldRole, HeaderRule, KindLayout};
    use patina_gc::{ObjectModel, Tag};

    #[test]
    fn the_model_is_the_pair_of_section_6() {
        let table = <CoreModel as ObjectModel>::LAYOUT;
        assert_eq!(table.name(), "CoreModel");
        let kinds: &[KindLayout] = table.kinds();
        assert_eq!(kinds.len(), 1);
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
    }

    /// The model's reference predicate agrees with the arena values' own,
    /// for every tag: the pair's `011`, whose bit 2 is clear, through its
    /// `foreign_tags`, the other heap tags through bit 2, and no immediate.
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
        assert_eq!(<CoreModel as ObjectModel>::FOREIGN_TAGS, 1 << 0b011);
    }
}
