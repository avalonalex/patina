//! Which payload fields of a heap object need `Drop` (GC stage 4g's gate,
//! #1027; the owner's ruling Q1 (a) of 2026-12-04).
//!
//! A sweep that frees an object whose payload needs `Drop` runs Rust code,
//! and stage 5's blocks hold no object that does (`PRD/GC_PRD.md` §6, "no
//! heap object owns a Rust value"). What still does after stage 4 is held
//! by `DROP_PAYLOADS` in `patina-interpreter`'s `reentry_lint_control.rs`,
//! each field with the stage-5 sub-stage that takes it out, against
//! [`payload_fields_needing_drop`]: a field that comes to need `Drop` fails
//! that test until it is listed, and one made plain until it comes off.
//!
//! The answer is the compiler's, with no instance built:
//! `std::mem::needs_drop` of each field's type, reached through a pattern
//! that names the field. One list names every field of every variant, and
//! the same list makes a match with no `..` and no catch-all, so a variant
//! or a field added to `HeapObjectData` and left off the list fails to
//! compile here. The census reads the same answer per allocation
//! (`census.rs`'s `payload_needs_drop`, by value, behind `gc-census`).

use super::HeapObjectData;

/// `needs_drop` of the type `project` reaches: the field's.
fn needs_drop_of<T>(_project: for<'a> fn(&'a HeapObjectData) -> Option<&'a T>) -> bool {
    std::mem::needs_drop::<T>()
}

/// Every field of every variant, as `Variant.field` (`Variant.0` for a
/// tuple variant's), each with the test of its type; and a match naming
/// each, which fails to compile while the list misses one.
macro_rules! payload_fields {
    ($($variant:ident { $($field:tt),* })*) => {
        /// Never called: it compiles only while the list names every
        /// variant and every field.
        fn every_field_is_listed(data: &HeapObjectData) {
            match data {
                $(HeapObjectData::$variant { $($field: _),* } => {})*
            }
        }

        // One item per field, each with its own comma, so a variant with
        // no fields adds nothing wherever it stands in the list.
        const FIELDS: &[(&str, fn() -> bool)] = &[$($({
            fn needs_drop() -> bool {
                needs_drop_of(|data| match data {
                    HeapObjectData::$variant { $field: field, .. } => Some(field),
                    _ => None,
                })
            }
            (concat!(stringify!($variant), ".", stringify!($field)), needs_drop)
        },)*)*];
    };
}

payload_fields! {
    BigInt { 0 }
    Rational { 0 }
    Real { 0 }
    Complex { real, imag }
    Symbol { 0 }
    Bytevector { 0 }
    Exception { kind, message, irritants }
    Procedure { 0 }
    Port { 0 }
    Macro { id, literals, scopes, carried }
    RecordType { name, fields }
    Record { record_type, fields }
    Identifier { 0 }
    Continuation { id, bytes }
    Closure { id }
    Parameter { value, converter }
    Promise { 0 }
    PromiseBox { 0 }
    Values { 0 }
    EnvironmentSpecifier { id, mutable }
    PromptTag { id, name }
    LabelPlaceholder { 0 }
    MutableCell { 0 }
    Ephemeron { 0 }
    VmClosure { code, free_vars }
    VmCode { entry, constants, unit, links }
    VmContinuation { words }
    VmDelimitedContinuation { words }
    CoreSyntax { 0 }
    Free {}
}

/// The payload fields of `HeapObjectData` whose type needs `Drop`, as
/// `Variant.field`, in declaration order. For `reentry_lint_control.rs`'s
/// `DROP_PAYLOADS` test (#1027); nothing else asks.
#[doc(hidden)]
pub fn payload_fields_needing_drop() -> Vec<&'static str> {
    let _: fn(&HeapObjectData) = every_field_is_listed;
    FIELDS
        .iter()
        .filter(|(_, needs_drop)| needs_drop())
        .map(|(name, _)| *name)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Positive control: the list answers what the types say, a plain
    /// word's field not, an owning one's yes, field by field within a
    /// variant.
    #[test]
    fn the_list_reads_each_fields_type() {
        let found = payload_fields_needing_drop();
        for owning in [
            "Symbol.0",
            "Exception.message",
            "VmCode.constants",
            "VmCode.links",
        ] {
            assert!(
                found.contains(&owning),
                "{owning} owns a Rust value: {found:?}"
            );
        }
        for plain in ["Real.0", "VmCode.entry", "VmCode.unit", "Macro.id", "Free"] {
            assert!(
                !found.iter().any(|f| f.starts_with(plain)),
                "{plain}: {found:?}"
            );
        }
        assert_eq!(FIELDS.len(), 45, "every field of every variant");
    }
}
