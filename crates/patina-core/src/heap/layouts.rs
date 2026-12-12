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
//! layout's `Tag` cannot express (its heap bit, bit 2, is clear), so how a
//! moved pair is described before 5f is 5b's to decide.
//!
//! The declaration's structure is checked where it compiles: the table is a
//! free `const`, which Rust always evaluates, so a kind that breaks a rule
//! of `LayoutTable::new`'s, or a field whose type needs `Drop`, fails the
//! build of this crate. Its roles are a promise the checks cannot test: a
//! word declared `value` is traced, and one declared otherwise never is
//! (`docs/GC_DESIGN.md` §7).

patina_gc::declare_layouts! {
    pub model CoreModel;
    pub table CORE_LAYOUT;
    walks: crate::heap::TreeWalks;
    heap: crate::heap::Heap;
    kind Pair = 0 {
        tag: 0b0100,
        fields { car: value, cdr: value }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
}
