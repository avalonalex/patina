//! Tests for the Library value type
//!
//! These tests verify that the Library value type is properly integrated
//! and that the library? predicate works correctly.

mod common;

use patina_interpreter::TreeWalkInterpreter;
use patina_runtime::{Environment, Library};
use std::rc::Rc;

/// An empty library named `name`, its namespace on a heap of its own.
fn empty_library(name: Vec<String>) -> Library {
    let heap = patina_core::new_shared_heap();
    Library::with_env(name, Rc::new(Environment::with_heap(&heap)))
}

/// Every export of `(patina debug)`, called on both backends (#742). Of the
/// nine names it exported, the VM had no primitive for seven, and neither
/// backend for five of those.
#[test]
fn every_export_of_patina_debug_runs_on_both_backends() {
    common::assert_program_eval_to(
        "(import (scheme base) (patina debug))
         (list (macro-debug-mode 'status) (library? 42) (begin (gc) 'collected) (list? (gc-stats))
               (symbol? (cdr (assq 'tier (jit-stats)))))",
        "(disabled #f collected #t #t)",
    );
}

/// The five `debug-*` names left the library, since no backend implemented
/// them (owner decision on #742): an import of one fails at the import.
#[test]
fn the_debug_names_without_an_implementation_are_not_exported() {
    for name in [
        "debug-enable",
        "debug-disable",
        "debug-clear",
        "debug-status",
        "debug-mode",
    ] {
        common::assert_program_eval_error(&format!("(import (only (patina debug) {name}))"));
    }
}

#[test]
fn test_library_value_creation() {
    // Create a library and verify its display format
    let lib = empty_library(vec!["test".to_string(), "lib".to_string()]);
    assert_eq!(lib.to_string(), "#<library:(test lib)>");
}

#[test]
fn test_library_predicate() {
    let interp = TreeWalkInterpreter::new_tree_walker();

    // Test that library? is available
    // Note: We can't actually create libraries from Scheme yet,
    // but we can test that the predicate exists and works with non-libraries

    // Non-library values should return #f
    let result = interp.eval_str("(library? 42)").unwrap();
    assert_eq!(interp.raw_value(&result), patina_core::TaggedValue::FALSE);

    let result = interp.eval_str("(library? \"hello\")").unwrap();
    assert_eq!(interp.raw_value(&result), patina_core::TaggedValue::FALSE);

    let result = interp.eval_str("(library? '(1 2 3))").unwrap();
    assert_eq!(interp.raw_value(&result), patina_core::TaggedValue::FALSE);

    let result = interp.eval_str("(library? +)").unwrap();
    assert_eq!(interp.raw_value(&result), patina_core::TaggedValue::FALSE);
}

#[test]
fn test_library_with_exports() {
    let heap = patina_core::new_shared_heap();
    let mut lib = Library::with_env(
        vec!["mylib".to_string()],
        Rc::new(Environment::with_heap(&heap)),
    );

    // Add some exports
    lib.export_value(
        &heap,
        "foo".to_string(),
        patina_core::TaggedValue::fixnum(42),
    );
    lib.export_value(&heap, "bar".to_string(), patina_core::TaggedValue::TRUE);

    // Verify exports
    assert!(lib.exports_identifier("foo"));
    assert!(lib.exports_identifier("bar"));
    assert!(!lib.exports_identifier("baz"));

    // Get export values
    assert_eq!(
        lib.get_export_tagged(&heap, "foo"),
        Some(patina_core::TaggedValue::fixnum(42))
    );
    assert_eq!(
        lib.get_export_tagged(&heap, "bar"),
        Some(patina_core::TaggedValue::TRUE)
    );

    // Check export names
    let mut names = lib.export_names();
    names.sort();
    assert_eq!(names, vec!["bar", "foo"]);
}

#[test]
fn test_library_name_formatting() {
    // Single-part name
    let lib1 = empty_library(vec!["base".to_string()]);
    assert_eq!(lib1.name_string(), "(base)");

    // Multi-part name
    let lib2 = empty_library(vec!["scheme".to_string(), "base".to_string()]);
    assert_eq!(lib2.name_string(), "(scheme base)");

    // Long name
    let lib3 = empty_library(vec![
        "mycompany".to_string(),
        "myproject".to_string(),
        "utils".to_string(),
    ]);
    assert_eq!(lib3.name_string(), "(mycompany myproject utils)");
}
