//! Tests for the high-level Interpreter API
//!
//! These tests verify the public API provided by the main `patina` crate

use patina_interpreter::{Interpreter, TaggedValue, TreeWalkInterpreter};
use patina_runtime::{Backend, HasDiagnostic};
use patina_vm::VmBackend;

fn command_line<B: Backend>(interp: &Interpreter<B>) -> String {
    let value = interp
        .eval_program("(import (scheme process-context)) (command-line)")
        .unwrap();
    interp.display_tagged(value)
}

/// Same-backend instances must be independent too: a per-backend or
/// thread-local setting would pass a test of only one instance of each kind.
#[test]
fn command_line_is_instance_local_and_does_not_inherit_host_arguments() {
    fn check<A: Backend, B: Backend>(first: &Interpreter<A>, second: &Interpreter<B>) {
        assert_eq!(command_line(first), r#"("patina")"#);
        assert_eq!(command_line(second), r#"("patina")"#);
        first.set_command_line("first.scm", ["".to_owned(), "λ --flag".to_owned()]);
        assert_eq!(command_line(first), r#"("first.scm" "" "λ --flag")"#);
        assert_eq!(command_line(second), r#"("patina")"#);
        second.set_command_line("second.scm", std::iter::empty());
        assert_eq!(command_line(first), r#"("first.scm" "" "λ --flag")"#);
        assert_eq!(command_line(second), r#"("second.scm")"#);
        first.set_command_line("replacement.scm", std::iter::empty());
        assert_eq!(command_line(first), r#"("replacement.scm")"#);
    }
    check(
        &Interpreter::new(VmBackend::new()),
        &Interpreter::new(VmBackend::new()),
    );
    check(
        &TreeWalkInterpreter::new_tree_walker(),
        &TreeWalkInterpreter::new_tree_walker(),
    );
    check(
        &Interpreter::new(VmBackend::new()),
        &TreeWalkInterpreter::new_tree_walker(),
    );
}

#[test]
fn mutating_command_line_does_not_change_later_calls() {
    fn check<B: Backend>(interp: &Interpreter<B>) {
        interp.set_command_line("program.scm", ["hello".to_owned()]);
        interp
            .eval_program(
                r#"
            (import (scheme process-context) (patina debug))
            (define argv (command-line))
            (string-set! (car argv) 0 #\X)
            (string-set! (cadr argv) 0 #\X)
            (set-car! argv "changed")
            (set-cdr! argv '())
            (gc)
        "#,
            )
            .unwrap();
        assert_eq!(command_line(interp), r#"("program.scm" "hello")"#);
    }
    check(&Interpreter::new(VmBackend::new()));
    check(&TreeWalkInterpreter::new_tree_walker());
}

#[test]
fn configured_command_line_reaches_library_bodies_eval_and_load() {
    fn check<B: Backend>(interp: &Interpreter<B>, file: &std::path::Path) {
        interp.set_command_line("outer.scm", ["argument".to_owned()]);
        let value = interp
            .eval_program(&format!(
                r#"
            (define-library (argv probe)
              (import (scheme base) (scheme process-context))
              (export library-argv)
              (begin (define library-argv (command-line))))
            (import (argv probe) (scheme eval) (scheme load))
            (load "{}")
            (list library-argv
                  (eval '(command-line) (environment '(scheme process-context)))
                  loaded-argv)
        "#,
                file.display()
            ))
            .unwrap();
        let result = interp.display_tagged(value);
        assert_eq!(
            result,
            r#"(("outer.scm" "argument") ("outer.scm" "argument") ("outer.scm" "argument"))"#
        );
    }
    let dir = tempfile::TempDir::new().unwrap();
    let file = dir.path().join("loaded.scm");
    std::fs::write(
        &file,
        "(import (scheme process-context)) (define loaded-argv (command-line))",
    )
    .unwrap();
    check(&Interpreter::new(VmBackend::new()), &file);
    check(&TreeWalkInterpreter::new_tree_walker(), &file);
}

#[test]
fn test_interpreter_basic_arithmetic() {
    let interp = TreeWalkInterpreter::new_tree_walker();
    let result = interp.eval_str("(+ 1 2 3)").unwrap();
    assert_eq!(interp.raw_value(&result).as_fixnum(), Some(6));
}

#[test]
fn test_interpreter_define_and_use() {
    let interp = TreeWalkInterpreter::new_tree_walker();
    interp.eval_str("(define x 42)").unwrap();
    let result = interp.eval_str("x").unwrap();
    assert_eq!(interp.raw_value(&result).as_fixnum(), Some(42));
}

#[test]
fn test_eval_program() {
    let interp = TreeWalkInterpreter::new_tree_walker();
    let result = interp
        .eval_program(
            r#"
            (define x 10)
            (define y 20)
            (+ x y)
        "#,
        )
        .unwrap();
    assert_eq!(interp.raw_value(&result).as_fixnum(), Some(30));
}

#[test]
fn test_macro_when() {
    let interp = TreeWalkInterpreter::new_tree_walker();

    // Define the when macro
    let define_result = interp.eval_str(
        r#"
(define-syntax test-when
  (syntax-rules ()
    ((test-when test body ...)
     (if test (begin body ...)))))
"#,
    );

    if let Err(e) = define_result {
        panic!("Failed to define when macro: {}", e);
    }

    // Test single body
    let result = interp.eval_str("(test-when #t 42)");
    match &result {
        Ok(val) => println!("when macro result: {}", interp.display_tagged(val)),
        Err(e) => panic!("when macro expansion error: {}", e),
    }
    let result = result.unwrap();
    assert_eq!(interp.raw_value(&result).as_fixnum(), Some(42));

    // Test multiple body forms
    let result = interp.eval_str("(test-when #t 1 2 3)").unwrap();
    assert_eq!(interp.raw_value(&result).as_fixnum(), Some(3));

    // Test false condition
    let result = interp.eval_str("(test-when #f 42)").unwrap();
    assert_eq!(interp.raw_value(&result), TaggedValue::UNSPECIFIED);
}

#[test]
fn test_macro_unless() {
    let interp = TreeWalkInterpreter::new_tree_walker();

    // Define the unless macro
    interp
        .eval_str(
            r#"
(define-syntax test-unless
  (syntax-rules ()
    ((test-unless test body ...)
     (if (not test) (begin body ...)))))
"#,
        )
        .unwrap();

    // Test with false condition (should execute)
    let result = interp.eval_str("(test-unless #f 42)").unwrap();
    assert_eq!(interp.raw_value(&result).as_fixnum(), Some(42));

    // Test with true condition (should not execute)
    let result = interp.eval_str("(test-unless #t 42)").unwrap();
    assert_eq!(interp.raw_value(&result), TaggedValue::UNSPECIFIED);
}

#[test]
fn test_gcd_with_let_values() {
    let interp = TreeWalkInterpreter::new_tree_walker();
    let result = interp
        .eval_program(
            r#"
            (define (quotient-and-remainder a b)
              (values (quotient a b) (remainder a b)))

            (define (gcd a b)
              (if (= b 0)
                  a
                  (let-values (((q r) (quotient-and-remainder a b)))
                    (gcd b r))))

            (gcd 48 18)
        "#,
        )
        .unwrap();

    assert_eq!(interp.raw_value(&result).as_fixnum(), Some(6));
}

/// A form that fails must not leave the interpreter in the middle of it. The
/// REPL and a script run with `-k` both evaluate form by form on one
/// interpreter, and an error is where the VM used to be left holding the
/// frames, handlers and winds of the form it had abandoned: the next form's
/// own error was then delivered to the *previous* form's handler, or its
/// return landed in a frame that no longer had a program behind it (review of
/// triage families 22/28, 2026-09-01). Both failing shapes below stop the
/// program with something still installed — an unhandled exception from an
/// after-thunk mid-unwind, and a handler raising from inside a handler — and
/// the probe after each is that `car`'s own error is what comes back, then
/// that a plain form evaluates.
///
/// The after-thunk shape has no handler at all, on purpose: with a `guard`
/// around it the secondary is *caught* under the `finally` rule (R7RS 6.10,
/// `tests/scheme/control/wind-thunk-exceptions.scm`), so that form stops being
/// an error on a backend that meets the rule, and it did on the tree-walker.
#[test]
fn an_error_leaves_the_interpreter_ready_for_the_next_form() {
    fn check<B: Backend>(interp: Interpreter<B>, name: &str) {
        for failing in [
            "(call/cc (lambda (k) (dynamic-wind (lambda () #f) (lambda () (k 1)) (lambda () (raise 'sec)))))",
            "(with-exception-handler (lambda (e) (raise 'inner)) (lambda () (car 5)))",
        ] {
            assert!(
                interp.eval_str(failing).is_err(),
                "{name}: `{failing}` should fail"
            );
            let next = interp.eval_str("(car 5)");
            let message = next.as_ref().map(|_| ()).map_err(|e| e.to_string());
            assert!(
                message.as_ref().is_err_and(|m| m.contains("car")),
                "{name}: after `{failing}`, `(car 5)` should fail as car's own error, got {message:?}"
            );
            let result = interp
                .eval_str("(+ 1 2)")
                .unwrap_or_else(|e| panic!("{name}: after `{failing}`, `(+ 1 2)` failed: {e}"));
            assert_eq!(
                interp.raw_value(&result).as_fixnum(),
                Some(3),
                "{name}: after `{failing}`"
            );
        }
    }
    check(TreeWalkInterpreter::new_tree_walker(), "tree-walker");
    check(Interpreter::new(VmBackend::new()), "vm");
}

/// A host sees the same (#776): when an evaluation answers an error, the extents
/// it was raised in have been left. The error says what their thunks raised, and
/// its diagnostic lists it.
#[test]
fn an_evaluation_that_fails_has_left_its_extents() {
    fn check<B: Backend>(mut interp: Interpreter<B>, name: &str)
    where
        B::Error: HasDiagnostic,
    {
        interp
            .eval_program(
                "(define p (make-parameter 'old))
                 (define log '())
                 (define (fail)
                   (parameterize ((p 'new))
                     (dynamic-wind (lambda () #f)
                                   (lambda () (car 5))
                                   (lambda () (set! log (cons (p) log)) (vector-ref 'v 0)))))",
            )
            .unwrap();
        let fail = interp.lookup("fail").expect("defined above");
        for (runs, entry) in [(1, "eval_str"), (2, "call")] {
            let answer = match entry {
                "call" => interp.call(&fail, &[]),
                _ => interp.eval_str("(fail)"),
            };
            let error = answer
                .err()
                .unwrap_or_else(|| panic!("{name} {entry}: it fails"));
            let text = error.to_string();
            let (first, later) = text
                .split_once("and while the form was left: ")
                .unwrap_or_else(|| panic!("{name} {entry}: two errors in {text}"));
            assert!(first.contains("car expects a pair"), "{name}: {text}");
            assert!(later.contains("vector"), "{name}: {text}");
            assert_eq!(error.diagnostic().while_leaving.len(), 1, "{name}: {text}");
            let after = interp.eval_str("(list (p) (length log))").unwrap();
            assert_eq!(
                interp.display_tagged(&after),
                format!("(old {runs})"),
                "{name} {entry}"
            );
        }
    }
    check(TreeWalkInterpreter::new_tree_walker(), "tree-walker");
    check(Interpreter::new(VmBackend::new()), "vm");
}

/// `display_notation` is `display_tagged` in `display`'s notation (#831): a
/// string without its quotes and a character as itself, and several values
/// one per line, as there.
#[test]
fn display_notation_writes_as_display_does() {
    fn check<B: Backend>(interp: Interpreter<B>, name: &str) {
        let value = interp
            .eval_str("(values \"text\" #\\c '(\"in\" #\\a list))")
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(
            interp.display_notation(&value),
            "text\nc\n(in a list)",
            "{name}"
        );
        assert_eq!(
            interp.display_tagged(&value),
            "\"text\"\n#\\c\n(\"in\" #\\a list)",
            "{name}"
        );
    }
    check(TreeWalkInterpreter::new_tree_walker(), "tree-walker");
    check(Interpreter::new(VmBackend::new()), "vm");
}

// =============================================================================
// Input that ends inside a datum (#329)
// =============================================================================

use patina_interpreter::{InterpreterError, ParseError};

/// Programs cut short inside a datum, after zero or more complete forms.
const CUT_SHORT: &[&str] = &[
    "(+ 1",
    "42 (+ 1",
    "(define x 1)\n(define y (+ x",
    "#(1 2",
    "#u8(1",
    "'",
    "`(a ,",
    "(1 .",
    "1 #;",
    "#1=(a",
];

/// Programs whose text after the last form is whitespace and complete comments.
const CLEANLY_ENDED: &[&str] = &[
    "42",
    "42 \n",
    "42 ; a line comment",
    "42 #| a block comment |#",
    "42 #;(a datum comment) ",
    "42 #; #; 1 2",
];

fn is_cut_short<E: std::error::Error>(err: &InterpreterError<E>) -> bool {
    matches!(
        err,
        InterpreterError::Parse(error) if matches!(error.kind(), ParseError::IncompleteDatum { .. })
    )
}

#[test]
fn eval_program_rejects_input_cut_short_inside_a_datum() {
    let tree_walker = TreeWalkInterpreter::new_tree_walker();
    let vm = Interpreter::new(VmBackend::new());
    for input in CUT_SHORT {
        let err = tree_walker.eval_program(input).expect_err(input);
        assert!(is_cut_short(&err), "tree-walker {input:?}: {err}");
        let err = vm.eval_program(input).expect_err(input);
        assert!(is_cut_short(&err), "vm {input:?}: {err}");
    }
}

#[test]
fn eval_program_ends_cleanly_after_trailing_whitespace_and_comments() {
    let tree_walker = TreeWalkInterpreter::new_tree_walker();
    let vm = Interpreter::new(VmBackend::new());
    for input in CLEANLY_ENDED {
        let results = [
            (
                "tree-walker",
                tree_walker
                    .eval_program(input)
                    .map(|value| tree_walker.display_tagged(value))
                    .map_err(|e| e.to_string()),
            ),
            (
                "vm",
                vm.eval_program(input)
                    .map(|value| vm.display_tagged(value))
                    .map_err(|e| e.to_string()),
            ),
        ];
        for (backend, result) in results {
            let value = result.unwrap_or_else(|e| panic!("{backend} {input:?}: {e}"));
            assert_eq!(value, "42", "{backend} {input:?}");
        }
    }
}

#[test]
fn eval_program_names_where_the_unfinished_datum_began() {
    let interp = TreeWalkInterpreter::new_tree_walker();
    let err = interp
        .eval_program("(define x 1)\n(define y\n  (+ x")
        .expect_err("cut short");
    assert!(
        matches!(
            err,
            InterpreterError::Parse(ref error) if matches!(error.kind(), ParseError::IncompleteDatum { line: 2, column: 1 })
        ),
        "{err}"
    );
    assert_eq!(
        err.to_string(),
        "Parse error: Unexpected end of input inside the datum beginning at line 2, column 1"
    );
}

#[test]
fn eval_str_requires_a_datum() {
    let interp = TreeWalkInterpreter::new_tree_walker();
    for input in ["", "  ", "; only a comment", "#;(only a datum comment)"] {
        let err = interp.eval_str(input).expect_err(input);
        assert!(
            matches!(err, InterpreterError::Parse(ref error) if matches!(error.kind(), ParseError::UnexpectedEof)),
            "{input:?}: {err}"
        );
    }
    let err = interp.eval_str("(+ 1").expect_err("cut short");
    assert!(is_cut_short(&err), "{err}");
}

/// `eval_str` evaluates the first expression only, but it must still read
/// what follows: `"42 (+ 1"` reporting 42 is the same silent acceptance as a
/// truncated script exiting 0.
#[test]
fn eval_str_rejects_a_malformed_suffix_after_the_expression() {
    let tree_walker = TreeWalkInterpreter::new_tree_walker();
    let vm = Interpreter::new(VmBackend::new());
    for input in ["42 (+ 1", "42 '", "42 #;"] {
        let err = tree_walker.eval_str(input).expect_err(input);
        assert!(is_cut_short(&err), "tree-walker {input:?}: {err}");
        let err = vm.eval_str(input).expect_err(input);
        assert!(is_cut_short(&err), "vm {input:?}: {err}");
    }
    // A complete trailing form is still not evaluated, and still not an error.
    assert_eq!(
        tree_walker
            .raw_value(&tree_walker.eval_str("42 (+ 1 2)").unwrap())
            .as_fixnum(),
        Some(42)
    );
    let (result, _map) = tree_walker.eval_str_with_source_name("42 (+ 1", "<test>");
    assert!(is_cut_short(&result.expect_err("with source name")));
}

/// The diagnostic locates the unfinished form in the file, the way an
/// evaluation error does — a bare line number is little help in a long file.
#[test]
fn a_parse_error_is_rendered_with_its_source_line_and_caret() {
    let interp = TreeWalkInterpreter::new_tree_walker();
    let (result, source_map) =
        interp.eval_program_with_source_name("(define x 1)\n(define y\n  (+ 1", "cut.scm");
    let err = result.expect_err("cut short");
    let rendered = patina_interpreter::format_interpreter_error(&err, &source_map.borrow());
    assert!(rendered.contains("  at cut.scm:2:1"), "{rendered}");
    assert!(rendered.contains("(define y"), "{rendered}");
    assert!(rendered.contains('^'), "{rendered}");
}

/// Run `program` as the file `name` and render the error it stops at the way
/// the command line does.
fn rendered_error<B: Backend>(interp: &Interpreter<B>, program: &str, name: &str) -> String
where
    B::Error: patina_core::error::HasSourceLocation,
{
    let (result, source_map) = interp.eval_program_with_source_name(program, name);
    let err = result.expect_err("the program is malformed");
    patina_interpreter::format_backend_error_with_source(&err, &source_map.borrow())
}

/// Render on both backends, labelled, for assertions that hold on each.
fn rendered_on_both(program: &str, name: &str) -> [(&'static str, String); 2] {
    [
        (
            "tree-walker",
            rendered_error(&TreeWalkInterpreter::new_tree_walker(), program, name),
        ),
        (
            "vm",
            rendered_error(&Interpreter::new(VmBackend::new()), program, name),
        ),
    ]
}

/// A program rejected before it runs is placed at the form that was wrong,
/// not left without a position (#432). The `case` is on line 3, inside a
/// definition: the innermost form with a position is the one reported, and a
/// macro's use site stands for everything its expansion raised.
#[test]
fn a_desugar_error_is_rendered_at_the_form_that_raised_it() {
    let program = "(define before 1)\n\
                   (define (f n)\n  \
                   (case n\n    \
                   ((0) 'zero)\n    \
                   (else 'many)\n    \
                   ((1) 'one)))";
    for (backend, rendered) in rendered_on_both(program, "case.scm") {
        assert!(
            rendered.contains("  at case.scm:3:3"),
            "[{backend}] {rendered}"
        );
        assert!(
            rendered.contains("   3 |   (case n"),
            "[{backend}] {rendered}"
        );
        assert!(rendered.contains('^'), "[{backend}] {rendered}");
    }
}

/// A definition that a body meets too late (`desugarer/body.rs`) is placed at
/// the use that made it, which is what has to move, and not at the definition
/// in the use's argument, which reads as a good one.
#[test]
fn a_definition_that_comes_too_late_is_rendered_at_the_macros_use() {
    let program = "(define (f)\n  \
                   (id (define z 1))\n  \
                   (define-syntax id (syntax-rules () ((_ x) x)))\n  \
                   z)";
    for (backend, rendered) in rendered_on_both(program, "late.scm") {
        assert!(
            rendered.contains("has to be defined above its use\n  at late.scm:2:3\n"),
            "[{backend}] {rendered}"
        );
    }
}

/// A located error names its position once. The tree-walker's
/// `EvalError::WithLocation` displays `at <location>` itself, and the
/// formatter added its own, so the line was on the screen twice there and
/// once on the VM (#449). Checked for an error at run time and for one
/// raised before the program runs.
#[test]
fn a_located_error_names_its_position_once() {
    let at_run_time = "(define (f x)\n  (undefined-thing x))\n(f 5)";
    let before_it_runs = "(define (f n)\n  (case n (else 'many) ((1) 'one)))";
    for (program, at) in [
        (at_run_time, "  at once.scm:2:4"),
        (before_it_runs, "  at once.scm:2:3"),
    ] {
        for (backend, rendered) in rendered_on_both(program, "once.scm") {
            assert_eq!(
                rendered.matches(" at once.scm").count(),
                1,
                "[{backend}] {program}\n{rendered}"
            );
            assert!(rendered.contains(at), "[{backend}] {program}\n{rendered}");
        }
    }
}

/// Without a source map to format with, the tree-walker's error still says
/// where it was: that caller gets the position from `Display`, which #449
/// left alone.
#[test]
fn a_located_tree_walker_error_keeps_its_position_in_its_text() {
    let interp = TreeWalkInterpreter::new_tree_walker();
    let (result, _) = interp
        .eval_program_with_source_name("(define (f x)\n  (undefined-thing x))\n(f 5)", "text.scm");
    let text = result.expect_err("unbound").to_string();
    assert!(text.contains("at text.scm:2:4"), "{text}");
}

/// `case` and `cond` are `syntax-rules` macros, so a malformed use could only
/// ever fail as "no pattern matches". Each common mistake is now named, with
/// the clause at fault (#432). Gauche rejects an `else` before the last
/// clause of either; chibi rejects it in `cond`, and in `case` accepts it and
/// never reaches the clauses after.
///
/// `cond`'s rule waited on #450: until a program's own `else` stopped
/// matching the literal, it rejected the program the next test runs.
#[test]
fn a_malformed_case_or_cond_names_the_clause_at_fault() {
    let cases = [
        (
            "(case 1 ((0) 'zero) (else 'many) ((1) 'one))",
            "case: an else clause must be the last clause, and is followed by ((1) (quote one))",
        ),
        (
            "(case 1 (else => car) ((1) 'one))",
            "case: an else clause must be the last clause, and is followed by ((1) (quote one))",
        ),
        (
            "(case 1 (0 'zero) (else 'many))",
            "case: a clause must be ((datum ...) expression ...) or (else expression ...), \
             not (0 (quote zero))",
        ),
        (
            "(cond ((= 1 0) 'zero) 1)",
            "cond: a clause must be (test expression ...), (test => receiver) or \
             (else expression ...), not 1",
        ),
        (
            "(cond ())",
            "cond: a clause must be (test expression ...), (test => receiver) or \
             (else expression ...), not ()",
        ),
        (
            "(cond ((= 1 0) 'zero) (else 'many) ((= 1 1) 'one))",
            "cond: an else clause must be the last clause, and is followed by \
             ((= 1 1) (quote one))",
        ),
    ];
    for (program, expected) in cases {
        for (backend, rendered) in rendered_on_both(program, "clauses.scm") {
            assert!(
                rendered.contains(expected),
                "[{backend}] {program}\nexpected: {expected}\ngot: {rendered}"
            );
            assert!(
                rendered.contains("  at clauses.scm:1:1"),
                "[{backend}] {program}\n{rendered}"
            );
        }
    }
}

/// A desugar error that names a datum writes it as Scheme would, and a
/// circular one with datum labels (#457). The formals errors and a form's
/// improper tail used Rust's `{:?}` — `TaggedValue::fixnum(5)` — and
/// `syntax-error`'s irritants went through a formatter with no cycle check,
/// so the last program never returned.
#[test]
fn a_desugar_error_names_a_datum_as_scheme_writes_it() {
    let cases = [
        (
            "(lambda (a \"s\") 1)",
            "Parameter must be a symbol, got \"s\"",
        ),
        (
            "(lambda (a . 5) 1)",
            "a rest parameter must be a symbol, got 5",
        ),
        (
            "(lambda 5 1)",
            "expected a symbol or a list of symbols, got 5",
        ),
        ("(if 1 2 . 3)", "got an improper list ending with 3"),
        (
            "(lambda (a #0=(b . #0#)) 1)",
            "Parameter must be a symbol, got #0=(b . #0#)",
        ),
        (
            "(syntax-error \"bad\" #0=(a . #0#))",
            "syntax-error: bad #0=(a . #0#)",
        ),
    ];
    for (program, expected) in cases {
        for (backend, rendered) in rendered_on_both(program, "datum.scm") {
            assert!(
                rendered.contains(expected),
                "[{backend}] {program}\nexpected: {expected}\ngot: {rendered}"
            );
            assert!(
                !rendered.contains("TaggedValue"),
                "[{backend}] {program}\n{rendered}"
            );
        }
    }
}

/// A circular form is refused, and says so (#459). The reader accepts datum
/// labels anywhere, and every one of these used to run until killed or
/// overflow the stack and abort, through walks in the desugarer, the macro
/// expander, the relinker, the reading of a body and the `syntax-rules`
/// compiler.
/// Each case is a different one of those walks. A circular *literal* is
/// untouched, and `data/circular-data.scm` has the rows that say so, with the
/// ones built at run time and handed to `eval`.
#[test]
fn a_circular_form_is_refused() {
    let cases = [
        (
            "(begin . #0=(1 . #0#))",
            "a form must be a proper list, not a circular one: (begin . #0=(1 . #0#))",
        ),
        (
            "(when . #0=(#t . #0#))",
            "a form must be a proper list, not a circular one",
        ),
        (
            "(list 1 #0=(car #0#))",
            "a form cannot contain itself: #0=(car #0#)",
        ),
        // The form that contains itself, and not a part of it that is fine.
        (
            "#0=(begin (list 1) #0#)",
            "a form cannot contain itself: #0=(begin (list 1) #0#)",
        ),
        // Through a library macro's expansion: the substitution marker and
        // the relinker walk it before the desugarer does.
        (
            "(when #t #0=(list 1 #0#))",
            "a form cannot contain itself: #0=(list 1 #0#)",
        ),
        // Through the reading of a body.
        (
            "(let () #0=(begin #0#))",
            "a form cannot contain itself: #0=(begin #0#)",
        ),
        (
            "(lambda #0=(a . #0#) 1)",
            "a parameter list cannot be circular: #0=(a . #0#)",
        ),
        (
            "(define-syntax m (syntax-rules () ((_) #0=(list #0#))))",
            "a syntax-rules template cannot contain itself",
        ),
        (
            "(define-syntax m (syntax-rules () (#0=(_ . #0#) 1)))",
            "a syntax-rules pattern or template cannot be a circular list",
        ),
        (
            "(define-syntax m (syntax-rules #0=(a . #0#) ((_) 1)))",
            "got a circular list: #0=(a . #0#)",
        ),
        // A sub-list the matcher walks: refused as a use no rule matches.
        (
            "(let #0=((x 1) . #0#) x)",
            "no `syntax-rules` pattern of `let` matches this use",
        ),
    ];
    for (program, expected) in cases {
        for (backend, rendered) in rendered_on_both(program, "circular.scm") {
            assert!(
                rendered.contains(expected),
                "[{backend}] {program}\nexpected: {expected}\ngot: {rendered}"
            );
        }
    }
}

/// A program that defines `else` and then writes it before `cond`'s last
/// clause means the variable, and runs: chibi and Gauche answer 1. #432's
/// first draft of a rule diagnosing a mid-`else` in `cond` rejected it,
/// because `else` still matched the macro's literal after the program defined
/// over the import. The rule is back since #450 made the program's `else` a
/// different binding from the literal's, and this is what it must not catch.
#[test]
fn a_program_defined_else_before_conds_last_clause_is_its_variable() {
    let program = "(define else 3) (cond (else 1) (#t 2))";
    let tree_walker = TreeWalkInterpreter::new_tree_walker();
    let vm = Interpreter::new(VmBackend::new());
    assert_eq!(
        tree_walker
            .raw_value(&tree_walker.eval_program(program).unwrap())
            .as_fixnum(),
        Some(1)
    );
    assert_eq!(
        vm.raw_value(&vm.eval_program(program).unwrap()).as_fixnum(),
        Some(1)
    );
}

/// A use that no rule of a macro accepts says so once, naming the macro. It
/// used to read "Invalid syntax: Macro expansion failed: Invalid syntax: No
/// matching pattern for macro …" (#432).
#[test]
fn a_use_no_rule_accepts_names_the_macro_once() {
    let program = "(define-syntax two (syntax-rules () ((_ a b) (list a b))))\n(two 1)";
    for (backend, rendered) in rendered_on_both(program, "two.scm") {
        assert!(
            rendered
                .contains("Invalid syntax: no `syntax-rules` pattern of `two` matches this use"),
            "[{backend}] {rendered}"
        );
        assert_eq!(
            rendered.matches("Invalid syntax").count(),
            1,
            "[{backend}] {rendered}"
        );
        assert!(
            rendered.contains("  at two.scm:2:1"),
            "[{backend}] {rendered}"
        );
    }
}

#[test]
fn a_program_with_a_source_name_is_rejected_where_it_is_cut_short() {
    let interp = TreeWalkInterpreter::new_tree_walker();
    let (result, _source_map) = interp.eval_program_with_source_name("42 (+ 1", "<test>");
    let err = result.expect_err("with source name");
    assert!(is_cut_short(&err), "{err}");
    // The forms before the cut have run by then, as they would under `load`.
    let (result, _source_map) =
        interp.eval_program_with_source_name("(define ran-before-cut 7)\n(define y (+", "<test>");
    assert!(is_cut_short(&result.expect_err("with source name")));
    assert_eq!(
        interp
            .raw_value(&interp.eval_str("ran-before-cut").unwrap())
            .as_fixnum(),
        Some(7)
    );
}

#[test]
fn compiled_functions_retain_their_document_across_same_named_inputs() {
    fn check<B: Backend>(interp: &Interpreter<B>)
    where
        B::Error: patina_interpreter::HasSourceLocation,
    {
        let (result, map) = interp
            .eval_program_with_source_name("(define (remember-source)\n  old-missing)", "same.scm");
        result.unwrap();
        drop(map);
        interp.eval_program("(import (patina debug)) (gc)").unwrap();
        let (result, map) = interp
            .eval_program_with_source_name("(define unrelated 1)\n(remember-source)", "same.scm");
        let rendered = patina_interpreter::format_backend_error_with_source(
            &result.unwrap_err(),
            &map.borrow(),
        );
        assert!(rendered.contains("same.scm:2:3"), "{rendered}");
        assert!(
            rendered.contains("   2 |   old-missing)\n         ^^^^^^^^^^^"),
            "{rendered}"
        );
        assert!(!rendered.contains("2 | (remember-source)"), "{rendered}");
    }
    check(&TreeWalkInterpreter::new_tree_walker());
    check(&Interpreter::new(VmBackend::new()));
}

// =============================================================================
// Expansion chains belong to one expansion (#612)
// =============================================================================

/// The location of each pair of `value`, in a fixed order: none for a pair
/// without one.
fn pair_locations(heap: &patina_core::SharedHeap, value: TaggedValue) -> Vec<Option<String>> {
    let heap = heap.borrow();
    let mut locations = Vec::new();
    let mut pending = vec![value];
    while let Some(value) = pending.pop() {
        if !value.is_pair() {
            continue;
        }
        locations.push(
            heap.source(value)
                .map(|loc| format!("{}:{}:{}", loc.source, loc.line, loc.column)),
        );
        pending.extend([heap.cdr(value), heap.car(value)]);
    }
    locations
}

/// `eval` of one quoted datum, again and again. Each expansion used to
/// stamp the datum's own pairs where a macro spliced them into its output,
/// as `case` does its remaining clauses, and a chain an earlier `eval` left
/// on a pair was extended, which made memory and time grow with every
/// `eval` (#612). Since a list is located by its head (#792), a quoted
/// datum, whose identifiers quote stripping turns into symbols, carries no
/// location at all, and the heap keeps no location entry of an `eval` once a
/// collection has run. #612's memory bound is #793's.
///
/// The bytes are those of tables' capacities, and a hash table's capacity
/// falls and rises again with the slots it deleted, by its random seed, with
/// nothing more in it: by some 400 bytes here. So the bound is not equality
/// but half of what one entry, of 56 bytes, for each of the 99 further
/// `eval`s would add.
#[test]
fn eval_of_one_datum_does_not_extend_its_earlier_chains() {
    fn check<B: Backend>(interp: &Interpreter<B>, backend: &str) {
        let heap = interp.backend().heap().clone();
        let (result, _map) = interp.eval_program_with_source_name(
            "(import (scheme base) (scheme eval) (scheme repl) (patina debug))\n\
             (define form '(case 3 ((1 2) 'a) ((3) 'b) (else 'c)))\n\
             (define (run n)\n\
               (do ((i 0 (+ i 1))) ((= i n) (eval form (interaction-environment)))\n\
                 (eval form (interaction-environment))))",
            "chains.scm",
        );
        result.unwrap();
        let answer = interp.eval_str("(run 0)").unwrap();
        assert_eq!(interp.display_tagged(answer), "b", "{backend}");
        let form = interp.eval_str("form").unwrap();
        let located = pair_locations(&heap, interp.raw_value(&form));
        assert!(
            !located.is_empty() && located.iter().all(Option::is_none),
            "{backend}: the quoted datum carries no location: {located:?}"
        );
        interp.eval_str("(gc)").unwrap();
        let once = heap.borrow().document_bytes();
        assert!(once > 0, "{backend}: the program's own names are located");
        interp.eval_str("(run 99)").unwrap();
        interp.eval_str("(gc)").unwrap();
        let after = heap.borrow().document_bytes();
        assert!(
            after < once + 99 * 56 / 2,
            "{backend}: {once} bytes of entries after 1 eval, {after} after 100"
        );
    }
    check(&TreeWalkInterpreter::new_tree_walker(), "tree-walker");
    check(&Interpreter::new(VmBackend::new()), "vm");
}
