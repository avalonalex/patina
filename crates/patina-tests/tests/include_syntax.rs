//! Tests for R7RS expression-level `include`, `include-ci`, and `syntax-error`

mod common;
use common::*;
use tempfile::TempDir;

// Resolve path to test resource files relative to the test crate root
fn resource_path(name: &str) -> String {
    let manifest = env!("CARGO_MANIFEST_DIR");
    format!("{}/resources/load-test/{}", manifest, name)
}

// =============================================================================
// include — expression-level file inclusion
// =============================================================================

#[test]
fn test_include_defines_variable() {
    let path = resource_path("include-defs.scm");
    let code = format!(
        r#"
        (include "{}")
        included-val
        "#,
        path
    );
    assert_program_eval_to(&code, "77");
}

#[test]
fn test_include_defines_procedure() {
    let path = resource_path("include-defs.scm");
    let code = format!(
        r#"
        (include "{}")
        (included-fn 5)
        "#,
        path
    );
    assert_program_eval_to(&code, "10");
}

#[test]
fn test_include_multiple_files() {
    let path1 = resource_path("include-defs.scm");
    let path2 = resource_path("definitions.scm");
    let code = format!(
        r#"
        (include "{}" "{}")
        (+ included-val loaded-x)
        "#,
        path1, path2
    );
    assert_program_eval_to(&code, "119"); // 77 + 42
}

#[test]
fn test_include_in_begin() {
    let path = resource_path("include-defs.scm");
    let code = format!(
        r#"
        (begin
          (include "{}")
          (included-fn 3))
        "#,
        path
    );
    assert_program_eval_to(&code, "6");
}

#[test]
fn test_include_nonexistent_file_error() {
    assert_program_eval_error(r#"(include "/tmp/patina_nonexistent_file_12345.scm")"#);
}

// =============================================================================
// include-ci — case-insensitive file inclusion
// =============================================================================

#[test]
fn test_include_ci_folds_case() {
    let path = resource_path("include-ci-defs.scm");
    let code = format!(
        r#"
        (include-ci "{}")
        ci-included-val
        "#,
        path
    );
    assert_program_eval_to(&code, "\"folded\"");
}

#[test]
fn test_include_ci_procedure() {
    let path = resource_path("include-ci-defs.scm");
    let code = format!(
        r#"
        (include-ci "{}")
        (ci-included-fn "test")
        "#,
        path
    );
    assert_program_eval_to(&code, "\"test-ok\"");
}

#[test]
fn include_ci_folds_unicode_and_character_names_in_both_include_forms() {
    let dir = TempDir::new().unwrap();
    let first = dir.path().join("first.scm");
    let second = dir.path().join("second.scm");
    std::fs::write(
        &first,
        r#"
        (DEFINE Straße 1)
        (DEFINE ΟΔΟΣ 2)
        (DEFINE +IStraße 3)
        (DEFINE CHARACTERS (LIST #\NEWLINE #\Space #\X41 #\A #\ẞ))
        (DEFINE PRESERVED (LIST "Straße" '|Straße|))
        #!no-fold-case
        (define MiXeD 4)
        "#,
    )
    .unwrap();
    // Each file starts with folding enabled, even if the first switched it off.
    std::fs::write(&second, "(DEFINE SECOND Straße)").unwrap();
    let include = format!("(include-ci {:?} {:?})", first, second);
    for form in [
        include.clone(),
        format!(
            "(define-library (folded) (import (scheme base))
               (export strasse οδοσ +istrasse characters preserved MiXeD second)
               {include})
             (import (folded))"
        ),
    ] {
        // The including source keeps its default spelling after include-ci.
        let program = format!(
            r#"(import (scheme base))
                {form}
                (define Straße 99)
                (equal? (list strasse οδοσ +istrasse characters preserved MiXeD second Straße)
                        '(1 2 3 (#\newline #\space #\A #\A #\ẞ) ("Straße" Straße) 4 1 99))"#
        );
        assert_program_eval_to(&program, "#t");
    }
}

// =============================================================================
// syntax-error — compile-time error signaling
// =============================================================================

#[test]
fn test_syntax_error_basic() {
    assert_program_eval_error(r#"(syntax-error "this should fail")"#);
}

#[test]
fn test_syntax_error_with_irritants() {
    assert_program_eval_error(r#"(syntax-error "bad" 'x 42)"#);
}

#[test]
fn test_syntax_error_in_cond_macro() {
    // The cond macro uses syntax-error for invalid (else => proc) patterns
    assert_program_eval_error(
        r#"
        (import (scheme base))
        (cond (else => display))
        "#,
    );
}

#[test]
fn test_syntax_error_not_reached() {
    // syntax-error in an unselected cond-expand branch should not fire
    let code = r#"
        (cond-expand
          (r7rs 42)
          (else (syntax-error "should not reach here")))
    "#;
    assert_program_eval_to(code, "42");
}

// ---------------------------------------------------------------------------
// From `larceny_families.rs` (Larceny family 1), moved here by #193 Phase 1
// because this is the file about `include`. It stays in Rust rather than
// joining the `.scm` suite for the reason the driver's header gives: it writes
// files to a temporary directory and includes them by path, and the driver
// evaluates a file's *text*, so a relative include has no directory to resolve
// against.
// ---------------------------------------------------------------------------

/// `outer.scm` (included by absolute path) includes `sub/middle.scm` by
/// absolute path, and `middle.scm` includes `"leaf.scm"` relatively. Every
/// implementation that runs Larceny's `base` suite resolves that last one
/// beside `middle.scm`; Patina used to look in the first file the source map
/// happened to yield, then the cwd, and find nothing.
///
/// Fixed 2026-08-24: the desugarer keeps a stack of include directories.
#[test]
fn a_nested_include_resolves_relative_to_the_including_file() {
    let dir = TempDir::new().expect("temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    let middle = scratch_path(&dir, "sub/middle.scm");
    std::fs::write(
        dir.path().join("outer.scm"),
        format!("(include \"{middle}\")"),
    )
    .expect("write outer");
    std::fs::write(&middle, "(include \"leaf.scm\")").expect("write middle");
    std::fs::write(
        dir.path().join("sub/leaf.scm"),
        "(define leaf-value 'found)",
    )
    .expect("write leaf");

    let program = format!(
        "(include \"{}\") leaf-value",
        scratch_path(&dir, "outer.scm")
    );
    assert_program_eval_to(&program, "found");
}

/// A program's relative `include` resolves beside the program's file, which
/// only the source map the entry passes to `Backend::eval_in` names: a
/// backend that evaluated without it would look in the cwd (#839). Through a
/// program and through a single form, on both backends.
#[test]
fn a_programs_relative_include_resolves_beside_the_program() {
    let dir = TempDir::new().expect("temp dir");
    std::fs::write(dir.path().join("helper.scm"), "(define helper-value 42)")
        .expect("write helper");
    let main = scratch_path(&dir, "main.scm");
    let program = "(include \"helper.scm\") helper-value";
    let form = "(begin (include \"helper.scm\") helper-value)";

    let vm = vm_interpreter();
    let (value, _) = vm.eval_program_with_source_name(program, &main);
    assert_eq!(vm.display_tagged(value.expect("VM program")), "42");
    let vm = vm_interpreter();
    let (value, _) = vm.eval_str_with_source_name(form, &main);
    assert_eq!(vm.display_tagged(value.expect("VM form")), "42");

    let tw = tree_walker_interpreter();
    let (value, _) = tw.eval_program_with_source_name(program, &main);
    assert_eq!(tw.display_tagged(value.expect("tree-walker program")), "42");
    let tw = tree_walker_interpreter();
    let (value, _) = tw.eval_str_with_source_name(form, &main);
    assert_eq!(tw.display_tagged(value.expect("tree-walker form")), "42");
}

/// A definition in a file that a body includes binds over the whole body, as
/// one written there does (R7RS 5.3.2). Until 2026-12-27 the file was not read
/// for what the body defines: `(when 3)` was the outer macro's, with no error,
/// and `(+ if 1)` was refused (#1421). A macro in the file reached no form
/// above the `include` until #889.
#[test]
fn a_body_sees_an_included_files_definitions_ahead() {
    let dir = TempDir::new().expect("temp dir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    for (name, text) in [
        ("when.scm", "(define (when x) (list 'mine x))"),
        ("fold.scm", "(DEFINE (When X) (LIST 'mine X))"),
        (
            "definer.scm",
            "(define-syntax def
               (syntax-rules () ((_ n) (define (n x) (list 'mine x)))))",
        ),
        (
            "macro.scm",
            "(define-syntax when (syntax-rules () ((_ x) (list 'mine x))))",
        ),
        ("sub/outer.scm", "(include \"inner.scm\")"),
        ("sub/inner.scm", "(define (when x) (list 'mine x))"),
    ] {
        std::fs::write(dir.path().join(name), text).expect("write");
    }
    for body in [
        "(include \"when.scm\") (when 3)",
        "(define (g) (when 3)) (include \"when.scm\") (g)",
        "(include-ci \"fold.scm\") (when 3)",
        "(include \"sub/outer.scm\") (when 3)",
        "(include \"definer.scm\") (def when) (when 3)",
        "(cond-expand (r7rs (begin (include \"when.scm\")))) (when 3)",
        "(let-syntax () (include \"when.scm\") (when 3))",
        "(include \"macro.scm\") (when 3)",
        "(define (g) (when 3)) (include \"macro.scm\") (g)",
        "(list (let () (include \"when.scm\") (when 1))
               (let () (include \"when.scm\") (when 2)))",
    ] {
        let program = format!("(define (f) {body}) (f)");
        let expected = if body.starts_with("(list") {
            "((mine 1) (mine 2))"
        } else {
            "(mine 3)"
        };
        let main = scratch_path(&dir, "main.scm");
        let vm = vm_interpreter();
        let (value, _) = vm.eval_program_with_source_name(&program, &main);
        assert_eq!(vm.display_tagged(value.expect(body)), expected, "{body}");
        let tw = tree_walker_interpreter();
        let (value, _) = tw.eval_program_with_source_name(&program, &main);
        assert_eq!(tw.display_tagged(value.expect(body)), expected, "{body}");
    }
}

/// What a body keeps from an included file, to be desugared when the whole body
/// has been read, still stands beside that file: the right side of a definition,
/// and an expression. Each folder has a `leaf.scm` of its own.
#[test]
fn a_form_kept_from_an_included_file_includes_relative_to_that_file() {
    let dir = TempDir::new().expect("temp dir");
    std::fs::create_dir_all(dir.path().join("sub/deep")).expect("mkdir");
    for (name, text) in [
        ("leaf.scm", "'beside-the-program"),
        ("sub/leaf.scm", "'beside-the-file"),
        ("sub/deep/leaf.scm", "'beside-the-inner-file"),
        (
            "sub/file.scm",
            "(define (value) (include \"leaf.scm\"))
             (include \"deep/inner.scm\")
             (define (again) (include \"leaf.scm\"))
             (set! seen (include \"leaf.scm\"))",
        ),
        (
            "sub/deep/inner.scm",
            "(define (deeper) (include \"leaf.scm\"))",
        ),
    ] {
        std::fs::write(dir.path().join(name), text).expect("write");
    }
    let main = scratch_path(&dir, "main.scm");
    let expected = "(beside-the-file beside-the-inner-file beside-the-file \
                    beside-the-file beside-the-program)";
    for file in [
        "(include \"sub/file.scm\")",
        "(splicing-let-syntax () (include \"sub/file.scm\"))",
    ] {
        let program = format!(
            "(import (scheme base) (srfi 188))
             (define seen #f)
             (define (f)
               {file}
               (define (here) (include \"leaf.scm\"))
               (list (value) (deeper) (again) seen (here)))
             (f)"
        );
        let vm = vm_interpreter();
        let (value, _) = vm.eval_program_with_source_name(&program, &main);
        assert_eq!(vm.display_tagged(value.expect(file)), expected, "{file}");
        let tw = tree_walker_interpreter();
        let (value, _) = tw.eval_program_with_source_name(&program, &main);
        assert_eq!(tw.display_tagged(value.expect(file)), expected, "{file}");
    }
}

/// A file that includes itself is refused in a body too. Each file includes
/// the other twice, so a reading that went round until it was 32 forms deep
/// would go round 2^32 times.
#[test]
fn a_file_that_includes_itself_is_refused_in_a_body() {
    let dir = TempDir::new().expect("temp dir");
    let ping = scratch_path(&dir, "ping.scm");
    let pong = scratch_path(&dir, "pong.scm");
    std::fs::write(&ping, format!("(include \"{pong}\" \"{pong}\")")).expect("write ping");
    std::fs::write(
        &pong,
        format!("(define a 1) (include \"{ping}\" \"{ping}\")"),
    )
    .expect("write pong");
    assert_program_eval_error(&format!("(define (f) (include \"{ping}\") a) (f)"));
}

/// A body's own macro named `include` reads no file, so the file's definitions
/// are none of the body's (#1426).
#[test]
fn a_bodys_own_include_brings_no_definitions() {
    let dir = TempDir::new().expect("temp dir");
    let path = scratch_path(&dir, "when.scm");
    std::fs::write(&path, "(define when 1)").expect("write");
    assert_program_eval_to(
        &format!(
            "(define (f)
               (define-syntax include (syntax-rules () ((_ file) 'file)))
               (include \"{path}\")
               (when #t 5))
             (f)"
        ),
        "5",
    );
}
