//! End-to-end tests for loading .sld library files
//!
//! These tests verify that the complete library loading pipeline works:
//! - Finding .sld files in search paths
//! - Parsing define-library forms
//! - Resolving imports
//! - Evaluating library bodies
//! - Collecting exports

mod common;

use patina_tree_walker::Evaluator;
use std::path::PathBuf;

/// Get the test resources directory
fn test_resources_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("resources")
        .join("test-libraries")
}

/// Create an evaluator configured for testing
fn test_evaluator() -> Evaluator {
    let eval = Evaluator::new();
    // Add test resources directory to search path
    eval.add_library_search_path(test_resources_dir());
    eval
}

#[test]
fn test_load_simple_library() {
    let eval = test_evaluator();

    // Load the (test simple) library
    let lib = eval
        .load_library(&["test".to_string(), "simple".to_string()])
        .expect("Failed to load (test simple) library");

    // Verify library name
    assert_eq!(lib.name, vec!["test", "simple"]);

    // Verify exports
    assert!(lib.exports_identifier("double"));
    assert!(lib.exports_identifier("triple"));
    assert!(lib.exports_identifier("add-one"));

    // Verify export count (should only export what's listed)
    assert_eq!(lib.export_names().len(), 3);

    // Verify library is now in registry
    assert!(eval.is_library_loaded(&["test".to_string(), "simple".to_string()]));
}

#[test]
fn test_library_with_renamed_export() {
    let eval = test_evaluator();

    // Load library with renamed export
    let lib = eval
        .load_library(&["test".to_string(), "with-rename".to_string()])
        .expect("Failed to load (test with-rename) library");

    // Verify exports
    assert!(lib.exports_identifier("square"));
    assert!(lib.exports_identifier("cube")); // Renamed from internal-cube
    assert!(!lib.exports_identifier("internal-cube")); // Internal name not exported

    assert_eq!(lib.export_names().len(), 2);
}

#[test]
fn test_library_not_found() {
    let eval = test_evaluator();

    // Try to load non-existent library
    let result = eval.load_library(&["nonexistent".to_string(), "library".to_string()]);

    assert!(result.is_err());
    let err = result.unwrap_err();
    assert!(err.to_string().contains("not found"));
}

#[test]
fn test_library_cached_after_load() {
    let eval = test_evaluator();

    // Load library first time
    let lib1 = eval
        .load_library(&["test".to_string(), "simple".to_string()])
        .unwrap();

    // Load same library again - should return cached version
    let lib2 = eval
        .load_library(&["test".to_string(), "simple".to_string()])
        .unwrap();

    // Should be the same library (both point to same data)
    assert_eq!(lib1.name, lib2.name);
    assert_eq!(lib1.export_names(), lib2.export_names());
}

#[test]
fn test_library_search_paths() {
    let eval = test_evaluator();

    // Verify search paths include both default and test directory
    let paths = eval.library_search_paths();

    // Should have at least ./lib in search paths
    assert!(!paths.is_empty());

    // At least one path should end with "lib"
    assert!(paths.iter().any(|p| p.ends_with("lib")));

    // Should include test resources directory
    assert!(paths.iter().any(|p| p.ends_with("test-libraries")));
}

#[test]
fn test_find_library_in_lib_directory() {
    let eval = test_evaluator();

    // The test libraries are in resources/test-libraries/test/
    // Verify they can be found
    let simple_path = eval.find_library_file(&["test".to_string(), "simple".to_string()]);
    assert!(simple_path.is_some());

    let path = simple_path.unwrap();
    assert!(path.exists());
    assert!(path.to_string_lossy().contains("test"));
    assert!(path.to_string_lossy().contains("simple.sld"));
}

#[test]
fn test_library_with_imports() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // Create a base library
    fs::write(
        lib_dir.join("base.sld"),
        r#"
        (define-library (test base)
          (import (scheme base))
          (export base-value add-ten)
          (begin
            (define base-value 100)
            (define (add-ten x) (+ x 10))))
    "#,
    )
    .unwrap();

    // Create a library that imports the base library
    fs::write(
        lib_dir.join("user.sld"),
        r#"
        (define-library (test user)
          (import (scheme base) (test base))
          (export computed-value)
          (begin
            (define computed-value (add-ten base-value))))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "user".to_string()])
        .expect("Failed to load library with imports");

    assert!(
        lib.exports_identifier("computed-value"),
        "Should export computed-value"
    );

    // Verify the computed value is correct (100 + 10 = 110)
    let tv = lib
        .env
        .get(&eval.heap, "computed-value")
        .expect("computed-value should be defined");
    assert_eq!(
        tv.as_fixnum(),
        Some(110),
        "computed-value should be 110 (base-value + 10)"
    );
}

#[test]
fn test_circular_dependency_detection() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // Create two libraries that import each other (circular dependency)
    fs::write(
        lib_dir.join("lib-a.sld"),
        r#"
        (define-library (test lib-a)
          (import (scheme base) (test lib-b))
          (export a-value)
          (begin (define a-value 1)))
    "#,
    )
    .unwrap();

    fs::write(
        lib_dir.join("lib-b.sld"),
        r#"
        (define-library (test lib-b)
          (import (scheme base) (test lib-a))
          (export b-value)
          (begin (define b-value 2)))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    // Attempting to load either library should fail with circular dependency error
    let result = eval.load_library(&["test".to_string(), "lib-a".to_string()]);
    assert!(result.is_err(), "Loading circular dependency should fail");

    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("ircular") || err.contains("already being loaded"),
        "Error should mention circular dependency: {}",
        err
    );
}

#[test]
fn test_import_modifiers() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // Create a source library with multiple exports
    fs::write(
        lib_dir.join("source.sld"),
        r#"
        (define-library (test source)
          (import (scheme base))
          (export foo bar baz qux)
          (begin
            (define foo 1)
            (define bar 2)
            (define baz 3)
            (define qux 4)))
    "#,
    )
    .unwrap();

    // Test 'only' modifier
    fs::write(
        lib_dir.join("only-test.sld"),
        r#"
        (define-library (test only-test)
          (import (scheme base) (only (test source) foo bar))
          (export result)
          (begin (define result (+ foo bar))))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "only-test".to_string()])
        .expect("Failed to load library with 'only' modifier");

    let tv = lib
        .env
        .get(&eval.heap, "result")
        .expect("result should be defined");
    assert_eq!(
        tv.as_fixnum(),
        Some(3),
        "result should be 3 (foo + bar = 1 + 2)"
    );

    // Test 'except' modifier
    fs::write(
        lib_dir.join("except-test.sld"),
        r#"
        (define-library (test except-test)
          (import (scheme base) (except (test source) baz qux))
          (export result)
          (begin (define result (+ foo bar))))
    "#,
    )
    .unwrap();

    let lib = eval
        .load_library(&["test".to_string(), "except-test".to_string()])
        .expect("Failed to load library with 'except' modifier");

    let tv = lib
        .env
        .get(&eval.heap, "result")
        .expect("result should be defined");
    assert_eq!(
        tv.as_fixnum(),
        Some(3),
        "result should be 3 (foo + bar = 1 + 2)"
    );

    // Test 'prefix' modifier
    fs::write(
        lib_dir.join("prefix-test.sld"),
        r#"
        (define-library (test prefix-test)
          (import (scheme base) (prefix (test source) src:))
          (export result)
          (begin (define result (+ src:foo src:bar))))
    "#,
    )
    .unwrap();

    let lib = eval
        .load_library(&["test".to_string(), "prefix-test".to_string()])
        .expect("Failed to load library with 'prefix' modifier");

    let tv = lib
        .env
        .get(&eval.heap, "result")
        .expect("result should be defined");
    assert_eq!(
        tv.as_fixnum(),
        Some(3),
        "result should be 3 (src:foo + src:bar = 1 + 2)"
    );

    // Test 'rename' modifier
    fs::write(
        lib_dir.join("rename-test.sld"),
        r#"
        (define-library (test rename-test)
          (import (scheme base) (rename (test source) (foo first) (bar second)))
          (export result)
          (begin (define result (+ first second))))
    "#,
    )
    .unwrap();

    let lib = eval
        .load_library(&["test".to_string(), "rename-test".to_string()])
        .expect("Failed to load library with 'rename' modifier");

    let tv = lib
        .env
        .get(&eval.heap, "result")
        .expect("result should be defined");
    assert_eq!(
        tv.as_fixnum(),
        Some(3),
        "result should be 3 (first + second = 1 + 2)"
    );
}

// ============================================================================
// L0: inline define-library (both backends)
// ============================================================================

#[test]
fn test_inline_define_library() {
    // The vendor-specific (declare ...) clause also proves lenient unknown
    // declarations compose with the inline path.
    common::assert_program_eval_to(
        r#"
        (define-library (inline demo)
          (import (scheme base))
          (declare (pure))
          (export twice)
          (begin (define (twice x) (* 2 x))))
        (import (inline demo))
        (twice 21)
        "#,
        "42",
    );
}

#[test]
fn test_inline_define_library_redefinition_wins() {
    common::assert_program_eval_to(
        r#"
        (define-library (inline redef)
          (import (scheme base))
          (export v)
          (begin (define v 1)))
        (define-library (inline redef)
          (import (scheme base))
          (export v)
          (begin (define v 2)))
        (import (inline redef))
        v
        "#,
        "2",
    );
}

// ============================================================================
// A library may re-export the core syntactic keywords (R7RS 5.6.1)
// ============================================================================

/// `(r6rs base)` opens by re-exporting the whole of R7RS's syntax, and every
/// implementation accepts that. Patina rejected it because these keywords are
/// recognized by name rather than bound, so there was nothing to resolve.
///
/// A few representative names, not the whole list: that the *list* is accepted
/// is `test_every_core_syntax_name_is_exportable` below, and that it matches
/// the desugarer is `patina-frontend`'s `tests/core_syntax_list.rs`. What only
/// this test shows is a core name exported beside a real binding, with the
/// imported syntax still working at the use site.
#[test]
fn test_library_can_export_core_syntax() {
    common::assert_program_eval_to(
        r#"
        (define-library (syn demo)
          (import (scheme base))
          (export begin if lambda twice)
          (begin (define (twice x) (* 2 x))))
        (import (syn demo))
        (if #t (begin (twice 21)) 0)
        "#,
        "42",
    );
}

/// Every syntactic keyword survives the export path, including those that
/// `(scheme base)` does not carry.
///
/// The library imports `(patina internal syntax)` rather than `(scheme base)`
/// because that is the one that exports the whole set: R7RS keeps `import` out
/// of `(scheme base)`, the two `splicing-` forms are SRFI 188's, and `expand`,
/// `%identifier-position` and `%identifier-marks` are Patina's own.
///
/// There is no list to pin any more. `build_library` treats a keyword like any
/// other name, so what this checks is that the marker really is a binding the
/// export path can find — the property that made the exemption unnecessary.
#[test]
fn test_every_core_syntax_name_is_exportable() {
    for form in patina_core::ALL_CORE_FORMS {
        common::assert_program_eval_to(
            &format!(
                r#"
                (define-library (syn one)
                  (import (patina internal syntax))
                  (export {name}))
                (import (syn one))
                'done
                "#,
                name = form.name()
            ),
            "done",
        );
    }
}

/// A keyword that only the bundled libraries have a use for is not in
/// `(scheme base)`, whose own definitions use it: a program that imports
/// `(scheme base)` has no such name, and the global environment, which starts
/// from that library's exports, has none either.
#[test]
fn test_scheme_base_does_not_export_an_internal_keyword() {
    for (program, refusal) in [
        (
            "(import (only (scheme base) %identifier-position))",
            "'%identifier-position' not found in import set",
        ),
        (
            "(import (scheme base)) (%identifier-position car (car))",
            "variable: ",
        ),
        ("(%identifier-position car (car))", "variable: "),
    ] {
        for (backend, answer) in [
            ("VM", common::try_eval_program_vm(program)),
            ("tree-walker", common::try_eval_program_tree_walker(program)),
        ] {
            let message = answer.expect_err(program);
            assert!(
                message.contains(refusal) && message.contains("%identifier-position"),
                "{backend}: {program}: {message}"
            );
        }
    }
}

/// The other side of removing the exemption: a library cannot export a keyword
/// it never imported. It used to be accepted and silently export nothing,
/// which only looked harmless because the importer's desugarer recognized the
/// spelling anyway.
#[test]
fn test_exporting_an_unimported_keyword_fails() {
    common::assert_program_eval_error(
        r#"
        (define-library (syn nokeyword)
          (import (patina internal lists))
          (export begin))
        (import (syn nokeyword))
        "#,
    );
}

/// The import side has to agree with the export side, or the first thing a
/// consumer of a blanket re-export does — narrowing it with `only` — fails.
/// Selecting a core keyword is a no-op for the same reason exporting one is:
/// there is no binding to carry, and the importer has the syntax regardless.
#[test]
fn test_only_can_select_core_syntax() {
    common::assert_program_eval_to(
        r#"
        (define-library (syn narrow)
          (import (scheme base))
          (export begin twice)
          (begin (define (twice x) (* 2 x))))
        (import (only (syn narrow) begin twice))
        (begin (twice 21))
        "#,
        "42",
    );
}

/// Leniency stops at syntax: an identifier that is neither bound nor core
/// syntax is still a mistake worth reporting.
#[test]
fn test_exporting_an_undefined_identifier_still_fails() {
    common::assert_program_eval_error(
        r#"
        (define-library (syn bad)
          (import (scheme base))
          (export no-such-thing))
        (import (syn bad))
        "#,
    );
}

/// Renaming a keyword on export works like renaming anything else: the marker
/// travels under the new name and the use site dispatches on the form. This
/// was refused outright while keywords were recognized by spelling, because a
/// renamed one could not have been recognized at all.
#[test]
fn test_core_syntax_can_be_renamed_on_export() {
    common::assert_program_eval_to(
        r#"
        (define-library (syn renamed)
          (import (scheme base))
          (export (rename begin blk)))
        (import (syn renamed) (scheme base))
        (blk 1 2)
        "#,
        "2",
    );
}

/// The other half: renaming on *import*, which is where the two backends used
/// to disagree — the VM loaded the library and left the new name unusable,
/// the tree-walker rejected the library outright, and chibi and Gauche made it
/// work. Recorded as an open divergence in Track L §6 and never pinned,
/// deliberately, because neither of our answers was the right one.
#[test]
fn test_core_syntax_can_be_renamed_on_import() {
    common::assert_program_eval_to(
        r#"
        (define-library (syn user)
          (import (rename (scheme base) (begin blk)))
          (export go)
          ;; The outer `begin` is a library declaration, which the .sld parser
          ;; reads structurally and an import set never touches. `blk` inside
          ;; the body is the renamed keyword, and is what this pins.
          (begin (define (go) (blk 1 2))))
        (import (syn user))
        (go)
        "#,
        "2",
    );
}

/// A keyword the library never imported cannot be renamed on export: there is
/// no marker to send, and the use site's spelling fallback only knows the
/// original name. Refused rather than exported as a name that would not work.
/// The message is deliberately not asserted, per this suite's rule that error
/// text is not compared (see `ErrorClass` in `common`).
#[test]
fn test_renaming_an_unimported_keyword_on_export_still_fails() {
    common::assert_program_eval_error(
        r#"
        (define-library (syn norename)
          (import (patina internal lists))
          (export (rename begin blk)))
        (import (syn norename))
        "#,
    );
}

// ============================================================================
// L0: unknown declarations in .sld files load leniently
// ============================================================================

#[test]
fn test_sld_with_unknown_clause_loads() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    fs::write(
        lib_dir.join("vendor-clause.sld"),
        r#"
        (define-library (test vendor-clause)
          (import (scheme base))
          (declare (pure) (no-side-effects))
          (export stable-export)
          (begin (define stable-export 42)))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "vendor-clause".to_string()])
        .expect("a library with an unknown declaration must still load");

    assert!(lib.exports_identifier("stable-export"));
    let tv = lib.env.get(&eval.heap, "stable-export").unwrap();
    assert_eq!(tv.as_fixnum(), Some(42));
}

/// A declaration that is not a list at all is skipped under the same policy as
/// an unrecognized keyword.
///
/// SRFI 42's `.sld` carries `(cond-expand (stklos ...) (else #f))` — the `#f`
/// is inert padding for every implementation but stklos, and hard-erroring on
/// it aborted the whole library.
#[test]
fn test_sld_with_non_list_declaration_loads() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    fs::write(
        lib_dir.join("inert-decl.sld"),
        r#"
        (define-library (test inert-decl)
          (import (scheme base))
          (cond-expand (stklos (begin (define unreachable 0))) (else #f))
          (export stable-export)
          (begin (define stable-export 42)))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "inert-decl".to_string()])
        .expect("a library with a non-list declaration must still load");

    assert!(lib.exports_identifier("stable-export"));
    let tv = lib.env.get(&eval.heap, "stable-export").unwrap();
    assert_eq!(tv.as_fixnum(), Some(42));
}

// ============================================================================
// Include Declaration Tests (R7RS §5.6.1)
// ============================================================================

#[test]
fn test_library_with_include() {
    let eval = test_evaluator();

    // Load library that uses include
    let lib = eval
        .load_library(&["test".to_string(), "with-include".to_string()])
        .expect("Failed to load (test with-include) library");

    // Verify library was loaded
    assert_eq!(lib.name, vec!["test", "with-include"]);

    // Verify exports from included file
    assert!(lib.exports_identifier("double-it"));
    assert!(lib.exports_identifier("triple-it"));
    assert_eq!(lib.export_names().len(), 2);
}

#[test]
fn test_library_with_multiple_includes() {
    let eval = test_evaluator();

    // Load library with multiple includes (SRFI-1 pattern)
    let lib = eval
        .load_library(&["test".to_string(), "multi-include".to_string()])
        .expect("Failed to load (test multi-include) library");

    // Verify exports from both included files
    assert!(lib.exports_identifier("add"));
    assert!(lib.exports_identifier("sub"));
    assert!(lib.exports_identifier("mul"));
    assert!(lib.exports_identifier("proper-list?"));
    assert_eq!(lib.export_names().len(), 4);
}

#[test]
fn test_include_order_matters() {
    let eval = test_evaluator();

    // Load library that tests declaration order
    // begin defines x=1, include sets x=42, begin captures result
    let lib = eval
        .load_library(&["test".to_string(), "include-order".to_string()])
        .expect("Failed to load (test include-order) library");

    // Verify the export exists
    assert!(lib.exports_identifier("result"));

    // result should be 42 (set by included file)
    let tv = lib
        .env
        .get(&eval.heap, "result")
        .expect("result should be defined in library");
    assert_eq!(
        tv.as_fixnum(),
        Some(42),
        "result should be 42, set by included file"
    );
}

#[test]
fn test_include_file_not_found() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // Create library that includes non-existent file
    fs::write(
        lib_dir.join("bad-include.sld"),
        r#"
        (define-library (test bad-include)
          (import (scheme base))
          (export foo)
          (include "nonexistent.scm"))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let result = eval.load_library(&["test".to_string(), "bad-include".to_string()]);
    assert!(result.is_err());
    let err = result.unwrap_err().to_string();
    assert!(
        err.contains("not found") || err.contains("No such file"),
        "Error should mention file not found: {}",
        err
    );
}

// ============================================================================
// Include-CI Tests (R7RS §5.6.1 - Case-insensitive include)
// ============================================================================

#[test]
fn test_include_ci_folds_identifiers() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // Create file with uppercase identifiers (legacy style)
    fs::write(
        lib_dir.join("legacy.scm"),
        r#"
        (define MY-CONST 42)
        (define (COMPUTE-IT X) (* X MY-CONST))
    "#,
    )
    .unwrap();

    // Create library that uses include-ci to read the file
    fs::write(
        lib_dir.join("with-include-ci.sld"),
        r#"
        (define-library (test with-include-ci)
          (import (scheme base))
          (export my-const compute-it)
          (include-ci "legacy.scm"))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "with-include-ci".to_string()])
        .expect("Failed to load library with include-ci");

    // Exports should be lowercase (case-folded)
    assert!(
        lib.exports_identifier("my-const"),
        "Should export my-const (lowercase)"
    );
    assert!(
        lib.exports_identifier("compute-it"),
        "Should export compute-it (lowercase)"
    );
    assert_eq!(lib.export_names().len(), 2);

    // Verify my-const has correct value
    let tv = lib
        .env
        .get(&eval.heap, "my-const")
        .expect("my-const should be defined");
    assert_eq!(tv.as_fixnum(), Some(42), "my-const should be 42");
}

#[test]
fn test_include_ci_vs_include() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // Create file with mixed case
    fs::write(
        lib_dir.join("mixed.scm"),
        r#"
        (define MY-VALUE 123)
    "#,
    )
    .unwrap();

    // Library using regular include should preserve case
    fs::write(
        lib_dir.join("case-sensitive.sld"),
        r#"
        (define-library (test case-sensitive)
          (import (scheme base))
          (export MY-VALUE)
          (include "mixed.scm"))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "case-sensitive".to_string()])
        .expect("Failed to load case-sensitive library");

    // Regular include preserves case
    assert!(
        lib.exports_identifier("MY-VALUE"),
        "Regular include should preserve MY-VALUE"
    );
}

// ============================================================================
// Include-Library-Declarations Tests (R7RS §5.6.1)
// ============================================================================

#[test]
fn test_include_library_declarations_export() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // Create file with library declarations (exports)
    fs::write(
        lib_dir.join("exports.scm"),
        r#"
        (export foo bar)
    "#,
    )
    .unwrap();

    // Create library that includes declarations
    fs::write(
        lib_dir.join("decl-lib.sld"),
        r#"
        (define-library (test decl-lib)
          (import (scheme base))
          (include-library-declarations "exports.scm")
          (begin
            (define foo 1)
            (define bar 2)
            (define internal 3)))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "decl-lib".to_string()])
        .expect("Failed to load library with include-library-declarations");

    // Should have exports from included file
    assert!(lib.exports_identifier("foo"), "Should export foo");
    assert!(lib.exports_identifier("bar"), "Should export bar");
    assert!(
        !lib.exports_identifier("internal"),
        "Should not export internal"
    );
    assert_eq!(lib.export_names().len(), 2);
}

#[test]
fn test_include_library_declarations_import() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // Create file with import declaration
    fs::write(
        lib_dir.join("imports.scm"),
        r#"
        (import (scheme base))
    "#,
    )
    .unwrap();

    // Create library that includes import declaration
    fs::write(
        lib_dir.join("import-decl.sld"),
        r#"
        (define-library (test import-decl)
          (import (scheme base))
          (include-library-declarations "imports.scm")
          (export double-value)
          (begin
            (define (double-value x) (* x 2))))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "import-decl".to_string()])
        .expect("Failed to load library with include-library-declarations for imports");

    // Library should work (has access to * from scheme base)
    assert!(
        lib.exports_identifier("double-value"),
        "Should export double-value"
    );
}

#[test]
fn test_include_library_declarations_begin() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // Create file with begin declaration
    fs::write(
        lib_dir.join("body.scm"),
        r#"
        (begin
          (define x 100)
          (define (get-x) x))
    "#,
    )
    .unwrap();

    // Create library that includes begin declaration
    fs::write(
        lib_dir.join("begin-decl.sld"),
        r#"
        (define-library (test begin-decl)
          (import (scheme base))
          (export x get-x)
          (include-library-declarations "body.scm"))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "begin-decl".to_string()])
        .expect("Failed to load library with include-library-declarations for begin");

    assert!(lib.exports_identifier("x"), "Should export x");
    assert!(lib.exports_identifier("get-x"), "Should export get-x");

    // Verify x has correct value
    let tv = lib.env.get(&eval.heap, "x").expect("x should be defined");
    assert_eq!(tv.as_fixnum(), Some(100), "x should be 100");
}

#[test]
fn test_include_library_declarations_multiple_files() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // First declarations file
    fs::write(
        lib_dir.join("decl1.scm"),
        r#"
        (export foo)
    "#,
    )
    .unwrap();

    // Second declarations file
    fs::write(
        lib_dir.join("decl2.scm"),
        r#"
        (export bar)
        (begin
          (define bar 99))
    "#,
    )
    .unwrap();

    // Library including both
    fs::write(
        lib_dir.join("multi-decl.sld"),
        r#"
        (define-library (test multi-decl)
          (import (scheme base))
          (include-library-declarations "decl1.scm" "decl2.scm")
          (begin
            (define foo 42)))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "multi-decl".to_string()])
        .expect("Failed to load library with multiple include-library-declarations");

    assert!(lib.exports_identifier("foo"), "Should export foo");
    assert!(lib.exports_identifier("bar"), "Should export bar");
    assert_eq!(lib.export_names().len(), 2);

    // Verify values
    let tv = lib
        .env
        .get(&eval.heap, "foo")
        .expect("foo should be defined");
    assert_eq!(tv.as_fixnum(), Some(42));
    let tv = lib
        .env
        .get(&eval.heap, "bar")
        .expect("bar should be defined");
    assert_eq!(tv.as_fixnum(), Some(99));
}

#[test]
fn test_include_library_declarations_nested() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // Inner declarations file with include
    fs::write(
        lib_dir.join("inner.scm"),
        r#"
        (include "impl.scm")
    "#,
    )
    .unwrap();

    // Implementation file
    fs::write(
        lib_dir.join("impl.scm"),
        r#"
        (define deep-value 999)
    "#,
    )
    .unwrap();

    // Library with nested include
    fs::write(
        lib_dir.join("nested-decl.sld"),
        r#"
        (define-library (test nested-decl)
          (import (scheme base))
          (export deep-value)
          (include-library-declarations "inner.scm"))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "nested-decl".to_string()])
        .expect("Failed to load library with nested include-library-declarations");

    assert!(
        lib.exports_identifier("deep-value"),
        "Should export deep-value"
    );

    let tv = lib
        .env
        .get(&eval.heap, "deep-value")
        .expect("deep-value should be defined");
    assert_eq!(tv.as_fixnum(), Some(999));
}

// ============================================================================
// cond-expand (library ...) Tests (R7RS §4.2.1)
// ============================================================================

#[test]
fn test_cond_expand_library_check_available() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // Create a library that uses cond-expand to check if (scheme base) is available
    // Since (scheme base) is always available, the first branch should be taken
    fs::write(
        lib_dir.join("lib-check.sld"),
        r#"
        (define-library (test lib-check)
          (import (scheme base))
          (export result)
          (cond-expand
            ((library (scheme base))
             (begin (define result 'base-available)))
            (else
             (begin (define result 'base-not-available)))))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "lib-check".to_string()])
        .expect("Failed to load library with cond-expand (library ...) check");

    assert!(lib.exports_identifier("result"), "Should export result");

    // Verify the correct branch was taken
    let tv = lib
        .env
        .get(&eval.heap, "result")
        .expect("result should be defined");
    let heap = &eval.heap;
    let name = heap
        .borrow()
        .get_symbol_name(tv)
        .map(|s| s.to_string())
        .expect("result should be a symbol");
    assert_eq!(
        name, "base-available",
        "(library (scheme base)) should be true"
    );
}

#[test]
fn test_cond_expand_library_check_unavailable() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // Create a library that checks for a non-existent library
    fs::write(
        lib_dir.join("lib-check-missing.sld"),
        r#"
        (define-library (test lib-check-missing)
          (import (scheme base))
          (export result)
          (cond-expand
            ((library (nonexistent library that does not exist))
             (begin (define result 'found-nonexistent)))
            (else
             (begin (define result 'correctly-not-found)))))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "lib-check-missing".to_string()])
        .expect("Failed to load library with cond-expand for missing library");

    assert!(lib.exports_identifier("result"), "Should export result");

    // Verify the else branch was taken
    let tv = lib
        .env
        .get(&eval.heap, "result")
        .expect("result should be defined");
    let heap = &eval.heap;
    let name = heap
        .borrow()
        .get_symbol_name(tv)
        .map(|s| s.to_string())
        .expect("result should be a symbol");
    assert_eq!(
        name, "correctly-not-found",
        "Non-existent library should not be found"
    );
}

#[test]
fn test_cond_expand_library_check_sld_library() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    // First create a simple .sld library
    fs::write(
        lib_dir.join("helper.sld"),
        r#"
        (define-library (test helper)
          (import (scheme base))
          (export helper-value)
          (begin (define helper-value 42)))
    "#,
    )
    .unwrap();

    // Create a library that checks for the .sld library
    fs::write(
        lib_dir.join("check-helper.sld"),
        r#"
        (define-library (test check-helper)
          (import (scheme base))
          (export result)
          (cond-expand
            ((library (test helper))
             (begin (define result 'helper-available)))
            (else
             (begin (define result 'helper-not-available)))))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "check-helper".to_string()])
        .expect("Failed to load library that checks for .sld library");

    assert!(lib.exports_identifier("result"), "Should export result");

    // Verify (test helper) was found
    let tv = lib
        .env
        .get(&eval.heap, "result")
        .expect("result should be defined");
    let heap = &eval.heap;
    let name = heap
        .borrow()
        .get_symbol_name(tv)
        .map(|s| s.to_string())
        .expect("result should be a symbol");
    assert_eq!(
        name, "helper-available",
        "(library (test helper)) should be found"
    );
}

// ============================================================================
// A library whose implementation is a compiled shared object
// ============================================================================

/// `include-shared` names a `.so` that Patina cannot load, and it is refused
/// at the declaration rather than skipped.
///
/// The lenient unknown-clause policy above is right for a vendor annotation
/// that contributes nothing; it is wrong here, because this clause *is* the
/// library's implementation. Skipping it left the library parsed and empty
/// and moved the failure to the importer, which then blamed an export — the
/// same shape as the `(chibi filesystem)` cond-expand hazard in Track L §L2.
/// `(chibi mecab)` reported `Exported identifier 'mecab?' not defined` for
/// exactly this reason.
#[test]
fn test_sld_with_include_shared_names_the_extension() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    fs::write(
        lib_dir.join("native.sld"),
        r#"
        (define-library (test native)
          (import (scheme base))
          (export native-thing)
          (include-shared "somelib"))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let err = eval
        .load_library(&["test".to_string(), "native".to_string()])
        .expect_err("a library that is a shared object must not load silently");
    let message = err.to_string();
    use patina_runtime::HasDiagnostic;
    let diagnostic = err.diagnostic();
    assert_eq!(
        diagnostic.kind,
        patina_runtime::DiagnosticKind::NativeExtension
    );
    assert_eq!(diagnostic.extension.as_deref(), Some("somelib"));
    assert!(
        message.contains("somelib"),
        "the error must name the shared object, got: {message}"
    );
}

/// The refusal is a property of the declaration being *reached*, so a branch
/// of a `cond-expand` that is not taken keeps its portable path.
///
/// This is what separates a package that genuinely needs FFI from one that
/// merely ships a `.stub` for chibi: `(chibi crypto sha2)` and `(chibi math
/// linalg)` both carry `include-shared` inside a `chibi`-only branch and both
/// run on Patina. Reading FFI-boundness off the presence of a file would
/// misfile both.
#[test]
fn test_include_shared_in_an_untaken_branch_is_not_reached() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    fs::write(
        lib_dir.join("guarded.sld"),
        r#"
        (define-library (test guarded)
          (import (scheme base))
          (export answer)
          (cond-expand
           (chibi (include-shared "somelib"))
           (else (begin (define answer 42)))))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let lib = eval
        .load_library(&["test".to_string(), "guarded".to_string()])
        .expect("the portable branch must still load");
    assert_eq!(
        lib.env.get(&eval.heap, "answer").unwrap().as_fixnum(),
        Some(42)
    );
}

/// The inline path shares the parser, so it shares the refusal — on both
/// backends. It is `AtRuntime` because an inline `define-library` is a form
/// the backends intercept while evaluating, not a file the loader reads
/// ahead of the program.
#[test]
fn test_inline_define_library_with_include_shared_is_refused() {
    common::assert_program_eval_error_at(
        r#"
        (define-library (inline native)
          (import (scheme base))
          (export native-thing)
          (include-shared "somelib"))
        (import (inline native))
        "#,
        common::ErrorClass::AtRuntime,
        common::ErrorClass::AtRuntime,
        "native extension",
    );
}

/// The refusal survives a spelling the shape check rejects before the keyword
/// dispatch ever sees it.
///
/// `include-shared` was added to the parser's known-declaration list so a
/// malformed one could be *named*; that alone routed it back onto the lenient
/// warn-and-skip path, where a well-formed one is refused. Leniency is for
/// declarations whose loss costs nothing, and this is the one whose loss
/// costs the whole library.
#[test]
fn test_a_malformed_include_shared_is_still_refused() {
    use std::fs;
    use tempfile::TempDir;

    let temp = TempDir::new().unwrap();
    let lib_dir = temp.path().join("test");
    fs::create_dir(&lib_dir).unwrap();

    fs::write(
        lib_dir.join("improper.sld"),
        r#"
        (define-library (test improper)
          (import (scheme base))
          (export native-thing)
          (include-shared . "somelib"))
    "#,
    )
    .unwrap();

    let eval = Evaluator::new();
    eval.add_library_search_path(temp.path().to_path_buf());

    let err = eval
        .load_library(&["test".to_string(), "improper".to_string()])
        .expect_err("a malformed include-shared must not be skipped");
    assert!(err.to_string().contains("cannot skip"), "got: {err}");
}

/// A library body importing only `(scheme r5rs)` can still reach `define`,
/// `lambda`, `if` and `quote`.
///
/// Syntax keywords are real bindings, so a library that claims to provide R5RS
/// has to export them; srfi-78's reference implementation in the vendored
/// corpus is exactly this shape, and failed with `unbound variable: define`
/// before they were exported.
///
/// From `scheme_r5rs.rs` when it migrated (#193 Phase 1). The rest of that file
/// is `tests/scheme/stdlib/scheme-r5rs.scm`; **this is the row's record, and
/// that file points here rather than repeating it.**
///
/// It cannot be a suite row because **chibi cannot run it**: an inline
/// `define-library` in a program that has already imported is rejected —
/// `exception inside undefined operator: define-library`, then `unexpected
/// define` on the library's own body. The suite runs its files on chibi, so a
/// row chibi cannot compile does not belong in one.
///
/// A first draft of this comment gave a different reason — that the suite file
/// has already imported `(srfi 64)`, so the library could not import *only*
/// `(scheme r5rs)`. That is wrong: a library body sees its own import set and
/// nothing else, and the row written into an SRFI 64 program passes on both
/// backends and on Gauche. The conclusion held; the reason did not.
///
/// It lands in this file rather than keeping a binary alive for one row — this
/// file already owns library-body and import resolution, per its own header.
///
/// The top level cannot show this either: core syntax is seeded there, so the
/// keywords resolve whether the library exports them or not.
#[test]
fn test_a_library_body_importing_only_scheme_r5rs_has_core_syntax() {
    common::assert_program_eval_to(
        "(define-library (t r5rs-only)
           (export f)
           (import (scheme r5rs))
           (begin (define (f) (if #t 'ok 'no))))
         (import (t r5rs-only))
         (f)",
        "ok",
    );
}

/// The report's list for `(scheme r5rs)` has `quasiquote`, and neither
/// `unquote` nor `unquote-splicing`, which R5RS has as parts of its syntax.
/// Patina exports them too, so that a template in an R5RS library means what
/// it means in R5RS. chibi 0.12 and Gauche 0.9.15 follow the list, and
/// `` `(1 ,x) `` is data there. A template looks its words up by their binding
/// since #778.
#[test]
fn a_library_body_importing_only_scheme_r5rs_has_the_words_of_a_template() {
    common::assert_program_eval_to(
        "(define-library (t r5rs-template)
           (export f)
           (import (scheme r5rs))
           (begin (define (f x) `(1 ,x ,@(list x x)))))
         (import (t r5rs-template))
         (f 2)",
        "(1 2 2 2)",
    );
}

// =============================================================================
// Library files cut short (#329)
// =============================================================================

/// A `.sld` cut short inside its form, one whose included file is cut short,
/// and one whole form followed by a datum the file cuts short: none may load,
/// and each error names the file and where the unfinished datum began.
#[test]
fn test_library_files_cut_short_do_not_load() {
    let eval = test_evaluator();
    for (name, file, began_at) in [
        ("truncated", "truncated.sld", "line 2, column 1"),
        (
            "truncated-include",
            "truncated-include-impl.scm",
            "line 3, column 1",
        ),
        (
            "trailing-garbage",
            "trailing-garbage.sld",
            "line 7, column 1",
        ),
    ] {
        let err = eval
            .load_library(&["test".to_string(), name.to_string()])
            .expect_err(name)
            .to_string();
        assert!(err.contains(file), "{name}: {err}");
        assert!(
            err.contains(&format!(
                "Unexpected end of input inside the datum beginning at {began_at}"
            )),
            "{name}: {err}"
        );
    }
}
