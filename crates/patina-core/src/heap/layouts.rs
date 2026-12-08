//! `CoreModel`, the production object model (GC stage 5a.4, #1053),
//! declared with `patina_gc::declare_layouts!` (`PRD/GC_PRD.md` §6, "One
//! layout specification").
//!
//! It has one kind, the pair (§6's first row: tag `0100`, no header, car
//! and cdr), the first kind stage 5b moves into blocks (#1054). Nothing in
//! the workspace reads it yet: the arena heap's objects are all foreign to
//! a layout, and its `GcAttrs` name none. The other kinds join as they
//! move, at stages 5b to 5d, each with the type code §6 gives it, and
//! §14's `ActiveGc` names this model once the collector it is the model of
//! exists.
//!
//! The declaration is checked where it compiles: the table is a free
//! `const`, which Rust always evaluates, so a kind that breaks a rule of
//! `LayoutTable::new`'s, or a field whose type needs `Drop`, fails the
//! build of this crate.

patina_gc::declare_layouts! {
    pub model CoreModel;
    pub table CORE_LAYOUT;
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
        assert_eq!(*table, CORE_LAYOUT);
        assert_eq!(table.name(), "CoreModel");
        let kinds: &[KindLayout] = table.kinds();
        assert_eq!(kinds, [Pair::LAYOUT]);
        assert_eq!(table.kind_of(Tag::new(0b0100), None), Some(Pair::KIND));
        assert_eq!(Pair::LAYOUT.header, HeaderRule::Headerless);
        assert_eq!(Pair::LAYOUT.size_for(0), Some(16));
        // The car at `w − 4` and the cdr at `w + 4` (§5), both values.
        let fields: Vec<(i32, FieldRole)> = Pair::LAYOUT
            .fields
            .iter()
            .map(|field| (field.displacement(Pair::LAYOUT.tag), field.role))
            .collect();
        assert_eq!(fields, [(-4, FieldRole::Value), (4, FieldRole::Value)]);
    }
}
