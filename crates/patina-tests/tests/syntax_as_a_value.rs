//! Syntax is not a value, and Patina now says so.
//!
//! R7RS puts syntactic keywords and variables in disjoint categories (§3.1),
//! and its `⟨expression⟩` grammar (§7.1.3) admits only the latter — so
//! `(procedure? if)` is not a well-formed procedure call at all. But the report
//! writes this as a plain "it is an error", which §1.3.2 defines as *not*
//! requiring detection: "implementations are not required to detect or report
//! the error, though they are encouraged to do so."
//!
//! **So this file pins a choice, not a conformance fix.** Chez 10.4.1 and
//! chibi 0.12 raise; Gauche 0.9.15 returns an opaque object, which is what
//! Patina used to do. A scheme-reports thread on syntax objects records that an
//! implementation may "accept it and initialize the variable with some object
//! whose properties are not specified by R7RS" — which blesses the old
//! behaviour too. Both answers are legal; if this is ever reversed, reverse it
//! knowingly, and update `PRD/macro/SYNTAX_KEYWORD_BINDINGS_DESIGN.md` §2.5.
//!
//! The rule is applied to **macros as well as keywords**. Doing keywords alone
//! would rebuild the very split this work removed — before it, `(procedure? if)`
//! errored and `(procedure? cond)` returned `#f`, which was an accident of `if`
//! having had no binding to load.
//!
//! **It is a desugar-time rule, which is why this file is Rust.** A rejection
//! happens before the program runs, so no `guard` inside the program can see
//! its own form refused; the rows that show the rule *accepting* things are a
//! suite file, `tests/scheme/expansion/keyword-bindings.scm`.
//!
//! **What was no syntax then, and is when the code runs, is refused as it runs**
//! (#1624), at the bottom of this file: a variable, an assigned one or a
//! standard procedure, over which a later form defines a macro. Until
//! 2027-01-01 such a name loaded as `#<macro>`, could be assigned, and called
//! the old procedure still on the VM. A keyword has no value in its cell since,
//! so that the read of a global finds none by the test it makes anyway.
//!
//! A residual rejected legal programs, and closed on 2026-09-14. Only
//! the definitions written in a body were found, so a keyword a *macro use*
//! rebinds there — `(define-values (if) (values 3))` — left the check seeing
//! the core binding. A body's macro uses are expanded now before any of its
//! expressions is desugared (`Desugarer::desugar_body`); the programs are rows
//! in `keyword-bindings.scm`, since they are the rule accepting something.

mod common;
use common::{
    ErrorClass, assert_program_eval_error, assert_program_eval_error_at, assert_program_eval_to,
    eval_program_tree_walker, eval_program_vm,
};

// ============================================================================
// Rejected
// ============================================================================

/// The keywords, in the position the report's grammar excludes them from.
#[test]
fn test_a_syntactic_keyword_is_not_a_value() {
    for expr in [
        "(procedure? if)",
        "(list quote)",
        "(define x lambda)",
        "(car (list define))",
        // Auxiliary syntax too. `else` used to answer `(else)` here, because
        // `base.sld` bound it to the symbol `'else` to get it through an
        // import set — the workaround this design retired.
        "(list else)",
        "(list =>)",
    ] {
        assert_program_eval_error(&format!("(import (scheme base)) {expr}"));
    }
}

/// A keyword unquoted into a quasiquote template is the same rejection,
/// reached through the one path that used to *panic* instead (audit A1).
///
/// The unquote is desugared by whoever expands the template, and until this
/// was fixed neither expander could say so: the VM's
/// `compiler/quasiquote_expand.rs` panicked outright — a process abort from
/// `` `(1 ,if) `` — and the tree-walker's `cps_eval/quasiquote.rs` wrapped the
/// diagnostic in `InternalError`, which reads as an interpreter bug rather
/// than the program error it is.
///
/// Both refuse it before the program runs. The stages used to differ — the
/// VM desugared an unquoted expression while compiling and the tree-walker
/// while evaluating, both in a pass after the desugarer — until #445 moved
/// it into the desugarer, where it has the form's local bindings. The
/// diagnostic matched throughout, and still has to.
#[test]
fn test_a_keyword_unquoted_into_a_template_is_not_a_value() {
    for (expr, expected) in [
        ("`(1 ,if)", "`if` is a syntactic keyword"),
        ("`(1 ,@if)", "`if` is a syntactic keyword"),
        ("`(1 ,when)", "`when` is a macro"),
        ("`(a . ,if)", "`if` is a syntactic keyword"),
        ("`#(1 ,if)", "`if` is a syntactic keyword"),
        ("`(1 `(2 ,,if))", "`if` is a syntactic keyword"),
    ] {
        assert_program_eval_error_at(
            &format!("(import (scheme base)) {expr}"),
            ErrorClass::BeforeRun,
            ErrorClass::BeforeRun,
            expected,
        );
    }
}

/// Macros answer the same way, which is the point: `if` and `cond` are one
/// rule, not two.
#[test]
fn test_a_macro_is_not_a_value_either() {
    for expr in [
        "(procedure? cond)",
        "(list when)",
        "(define x case)",
        // A user-defined macro, so this is not about which names are built in.
        "(begin (define-syntax m (syntax-rules () ((_) 1))) (list m))",
    ] {
        assert_program_eval_error(&format!("(import (scheme base)) {expr}"));
    }
}

// ============================================================================
// Not rejected — the false positives this could easily have had
// ============================================================================
//
// Moved to `tests/scheme/expansion/keyword-bindings.scm` (#193 Phase 2): a
// shadowed keyword, an internal definition over one, `define-syntax` through
// its binding, quoted keywords, the derived forms, `apply` as a value. They
// are what the rule proved *works*, which a portable program can observe and
// chibi and Gauche can arbitrate — all 14 rows agree on all four
// implementations. What stays here is what a program cannot observe from
// inside: a rejection the desugarer makes before the program runs, and a keyword
// rebound at the top level.

// That `else` and `=>` still work inside `cond` and `case` — matched as
// `syntax-rules` literals, never desugared as expressions — is covered on both
// backends by `tests/scheme/expansion/derived-forms.scm` ("cond falls through
// to else", "cond's => passes the test's value", "case falls through to
// else"). `core_syntax_bindings.rs`
// says in as many words that it does not restate them; neither does this file.

// ============================================================================
// The rule reads bindings, not spellings
// ============================================================================

/// `define` over a keyword is licensed and `set!` over one is not, and the
/// asymmetry is the report's, not ours.
///
/// R7RS §5.3.1 is normative for the first — "if ⟨variable⟩ is not bound, *or is
/// a syntactic keyword*, then the definition will bind ⟨variable⟩ to a new
/// location" — and says nothing of the sort for `set!`, whose ⟨variable⟩ must
/// already be one (§4.1.6, §3.1). chibi draws the line in exactly that place,
/// rejecting `(set! if 5)` with the same message it gives for `(list if)`.
/// Gauche accepts it and then breaks inside its own startup code, which is the
/// argument against following it.
///
/// (`(define (if a b) …)` in *head* position is
/// `core_syntax_bindings.rs::test_define_shadows_a_syntactic_keyword`; what is
/// new here is the value half.)
#[test]
fn test_define_may_rebind_a_keyword_but_set_may_not() {
    assert_program_eval_to("(import (scheme base)) (define if 5) (+ if 1)", "6");
    assert_program_eval_error("(import (scheme base)) (set! if 5)");
    assert_program_eval_error("(import (scheme base)) (set! cond 5)");
}

/// A keyword that was never imported is an unbound variable, not a misuse of
/// syntax — the check must not claim a name it knows nothing about.
///
/// The first version of this test imported `(patina internal lists)`, which
/// exports no `define`, so the library failed on its own first line and never
/// reached `cond` at all. `assert_program_eval_error` accepts any error, so it
/// passed while testing nothing. Importing exactly `define` and `list` is what
/// makes `cond` the only thing that can fail.
#[test]
fn test_an_unimported_keyword_is_merely_unbound() {
    assert_program_eval_error(
        r#"
        (define-library (val nokeyword)
          (import (only (scheme base) define list))
          (export go)
          (begin (define (go) (list cond))))
        (import (val nokeyword))
        (go)
        "#,
    );
}

/// A binding that merely shares a spelling no longer suppresses the check.
///
/// The template binds a *scoped* `cond`; the reference is the use site's own,
/// which hygiene says that binding does not capture — so it is the global
/// macro, and naming it as a value is the error this file is about. The
/// spelling match in `shadowed_names` used to suppress the answer and the
/// program evaluated to `#<macro>`.
///
/// Fixed 2026-08-27 with Larceny triage family 37, which binds each name at
/// the scopes it was *written* with plus the form's: the template's `cond` is
/// bound where the template stands, and the use site's reference does not
/// reach it. chibi rejects this program too.
#[test]
fn test_a_shadowed_spelling_no_longer_suppresses_the_check() {
    assert_program_eval_error(
        "(import (scheme base))
         (define-syntax m (syntax-rules () ((_ body) (let ((cond 5)) body))))
         (m cond)",
    );
}

// ============================================================================
// Refused as the code runs (#1624)
// ============================================================================

/// What `program` answers on both backends, where `(try expression)` answers
/// the message of an error, and `(keyword name)` makes a macro of a name.
#[track_caller]
fn assert_tries(program: &str, expected: &str) {
    let program = format!(
        "(import (scheme base) (scheme eval) (scheme repl))
         (define-syntax try
           (syntax-rules ()
             ((_ e) (guard (x ((error-object? x) (error-object-message x))) e))))
         (define-syntax keyword
           (syntax-rules ()
             ((_ name) (define-syntax name (syntax-rules () ((_ . any) 'expanded))))))
         {program}"
    );
    for answer in [
        eval_program_vm(&program),
        eval_program_tree_walker(&program),
    ] {
        // The tree-walker's message says what kind of error it is, and where.
        let mut answer = answer.replace("Invalid syntax: ", "");
        while let Some(place) = answer.find(" at <eval>") {
            let end = place + answer[place..].find('"').unwrap();
            answer.replace_range(place..end, "");
        }
        assert_eq!(answer, expected, "{program}");
    }
}

const K_IS_A_MACRO: &str = r#""invalid use of syntax as a value: `k` is a macro""#;

/// A forward reference, and a variable that had a value: read, called and
/// assigned, by code from before the macro. The assignment writes nothing, and
/// a definition makes a variable of the name again, for that code too.
#[test]
fn a_name_that_becomes_a_keyword_has_no_value() {
    assert_tries("(define (f) (list k)) (keyword k) (try (f))", K_IS_A_MACRO);
    assert_tries(
        "(define k car)
         (define (read) k) (define (call) (k '(1 2))) (define (write! v) (set! k v))
         (define before (call))
         (keyword k)
         (define during (list (try (read)) (try (call)) (try (write! 5)) (try (read)) (k)))
         (define k cdr)
         (define after (call))
         (write! 6)
         (list before during after (read))",
        &format!(
            "(1 ({K_IS_A_MACRO} {K_IS_A_MACRO} {K_IS_A_MACRO} {K_IS_A_MACRO} expanded) (2) 6)"
        ),
    );
}

/// A form of the language under a name of the program's is the other kind.
#[test]
fn a_name_that_becomes_a_form_has_no_value() {
    assert_tries(
        "(define k 1) (define (f) k)
         (import (rename (only (scheme base) if) (if k)))
         (list (try (f)) (k #f 2 3))",
        r#"("invalid use of syntax as a value: `k` is a syntactic keyword" 3)"#,
    );
}

/// A standard procedure, whose calls the VM compiles to instructions of their
/// own: an operation on fixnums, a list operation, one passed as an argument,
/// and the forms of control. A library's calls are its own.
#[test]
fn a_standard_procedure_that_becomes_a_keyword_has_no_value() {
    for (name, call, answer) in [
        ("+", "(+ 1 2)", "3"),
        ("car", "(car '(1 2))", "1"),
        ("vector-ref", "(vector-ref #(1 2) 1)", "2"),
        ("string-length", "(string-length \"abc\")", "3"),
        ("car", "(map car '((1) (2)))", "(1 2)"),
        (
            "call-with-values",
            "(call-with-values (lambda () 1) list)",
            "(1)",
        ),
        (
            "dynamic-wind",
            "(dynamic-wind list (lambda () 1) list)",
            "1",
        ),
        ("call/cc", "(call/cc (lambda (k) (k 1)))", "1"),
    ] {
        assert_tries(
            &format!(
                "(define (f) {call}) (define before (f)) (define own (list-copy '(1)))
                 (keyword {name})
                 (list before (try (f)) (assoc 2.0 '((1 one) (2 two)) =) own)"
            ),
            &format!(
                "({answer} \"invalid use of syntax as a value: `{name}` is a macro\" (2 two) (1))"
            ),
        );
    }
}

/// The macro is there although the form that defined it failed, and the code
/// that runs next, with nothing compiled between, finds it.
#[test]
fn a_keyword_of_a_form_that_failed_is_one() {
    assert_tries(
        "(define (f) (car '(1 2)))
         (define (fail)
           (guard (e (#t 'failed))
             (eval '(begin (define-syntax car (syntax-rules () ((_ x) 'expanded))) (if))
                   (interaction-environment))))
         (let* ((before (f)) (failed (fail))) (list before failed (try (f))))",
        r#"(1 failed "invalid use of syntax as a value: `car` is a macro")"#,
    );
}

/// A macro that an import brings, before a definition in the same form and
/// behind one, where the expander makes the import by another way (#1642).
#[test]
fn a_name_that_an_import_makes_a_keyword_has_no_value() {
    for form in [
        "(begin (import (only (macros) car k)) (define z 1))",
        "(begin (define z 1) (import (only (macros) car k)))",
    ] {
        assert_tries(
            &format!(
                "(define-library (macros)
                   (export car k)
                   (import (except (scheme base) car))
                   (begin
                     (define-syntax car (syntax-rules () ((_ x) 'expanded)))
                     (define-syntax k (syntax-rules () ((_) 'expanded)))))
                 (define k 1)
                 (define (f) (car '(1 2)))
                 (define (g) k)
                 (define before (list (f) (g)))
                 {form}
                 (list before (try (f)) (try (g)) (car 1) (k))"
            ),
            &format!(
                "((1 1) \"invalid use of syntax as a value: `car` is a macro\" {K_IS_A_MACRO} expanded expanded)"
            ),
        );
    }
}

/// In a library, whose importers see the name as it is now.
///
/// To the new expander a library is one body (#1628): a keyword that it
/// defines is one for the forms above it too, and a name that it defines as a
/// variable as well is the variable once that definition has run.
#[test]
fn a_librarys_name_that_becomes_a_keyword_has_no_value() {
    let (v, expected) = match common::new_expander() {
        true => ("lib:v", "(1 expanded 1 ())"),
        false => (
            "(lib:v)",
            r#"("invalid use of syntax as a value: `v` is a macro" "invalid use of syntax as a value: `cdr` is a macro" expanded ())"#,
        ),
    };
    assert_tries(
        &format!(
            "(define-library (lib)
           (export f g v)
           (import (scheme base))
           (begin
             (define v 1)
             (define (f) v)
             (define (g) (cdr '(1)))
             (define-syntax v (syntax-rules () ((_) 'expanded)))
             (define-syntax cdr (syntax-rules () ((_ x) 'expanded)))))
         (import (prefix (lib) lib:))
         (list (try (lib:f)) (try (lib:g)) {v} (cdr '(1)))"
        ),
        expected,
    );
}
