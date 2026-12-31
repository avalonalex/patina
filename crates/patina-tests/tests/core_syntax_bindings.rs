//! Syntactic keywords are bindings, not spellings.
//!
//! `begin`, `if`, `lambda` and 20 others used to be recognized by name, in
//! every scope, unconditionally — they had no entry in any environment. Import
//! sets and export resolution are binding-based, so neither could reach them,
//! and the consequences showed up in six unrelated-looking places. These pin
//! the ones stage 1 closes. What stage 2 still owes is narrower than the design
//! predicted — only that a *bare* spelling resolves after an import set has
//! excluded or moved it — and it is pinned as *still lenient* below, so that
//! stage flipping it is a visible change rather than a silent one.
//!
//! Design and staging: `PRD/macro/SYNTAX_KEYWORD_BINDINGS_DESIGN.md`.
//! Every helper here runs both backends.
//!
//! **Three rows moved** to `tests/scheme/expansion/keyword-bindings.scm` (#193
//! Phase 2) — local bindings shadowing a keyword, a rebound `else`, and a
//! keyword renamed on import — where chibi and Gauche answer them too. What
//! stays rebinds a keyword at the top level, builds a `define-library`, or
//! imports at the top level, none of which a shared suite file can do without
//! changing every row after it.

mod common;
use common::{
    ErrorClass, assert_program_eval_error, assert_program_eval_error_at, assert_program_eval_to,
};

// ============================================================================
// A definition shadows a keyword (R7RS §5.3.1)
// ============================================================================

/// R7RS §5.3.1 is normative and names this exact case: "if ⟨variable⟩ is not
/// bound, *or is a syntactic keyword*, then the definition will bind
/// ⟨variable⟩ to a new location before performing the assignment."
///
/// Patina used to answer `2` here, because the desugarer's name `match` claimed
/// the form before anything asked what `if` was bound to.
#[test]
fn test_define_shadows_a_syntactic_keyword() {
    assert_program_eval_to(
        "(import (scheme base))
         (define (if a b c) (list 'proc a b c))
         (if 1 2 3)",
        "(proc 1 2 3)",
    );
}

/// The half that always worked, kept beside it: the two must not disagree
/// again. A macro binding won because macros *were* looked up; that asymmetry
/// is the whole diagnosis.
#[test]
fn test_define_syntax_also_shadows_a_syntactic_keyword() {
    assert_program_eval_to(
        "(import (scheme base))
         (define-syntax if (syntax-rules () ((_ a b c) (list 'mymacro a b c))))
         (if 1 2 3)",
        "(mymacro 1 2 3)",
    );
}

/// A record's accessor or modifier can have a keyword's name too, and the
/// fields after it are defined all the same. At top level a definition
/// declares its name as it is expanded, before anything has run, and what
/// follows it in the expansion is read with that name declared. So
/// `define-record-type` leaves each field a macro use of its own
/// (`lib/scheme/base/records.scm`): expanded in one step with the first, a
/// second field's `begin` and `define` were read as the program's procedures.
/// In a body they were not. chibi 0.12 and Gauche 0.9.15 answer as asserted. Two shapes are
/// left out, which the references take and Patina still refuses at top level:
/// an accessor or a modifier named `lambda`, and an accessor named `define`
/// of a field that has a modifier.
#[test]
fn a_records_accessor_can_have_a_keywords_name() {
    for (program, expected) in [
        (
            "(define-record-type range (make-range begin end) range?
               (begin begin set-begin!)
               (end end))
             (define r (make-range 1 5))
             (set-begin! r 2)
             (list (begin r) (end r) (range? r))",
            "(2 5 #t)",
        ),
        (
            "(define-record-type range (make-range start size end) range?
               (start define)
               (size begin)
               (end end))
             (let ((r (make-range 1 2 3))) (list (define r) (begin r) (end r)))",
            "(1 2 3)",
        ),
        (
            "(define-record-type range (make-range start end) range?
               (start start define)
               (end end set-end!))
             (let ((r (make-range 1 3))) (define r 9) (list (start r) (end r)))",
            "(9 3)",
        ),
    ] {
        assert_program_eval_to(&format!("(import (scheme base)) {program}"), expected);
    }
    // However many steps of expansion lead to it. Until #889 a body's
    // definitions were looked for through 64, and no more.
    let nested = format!(
        "(import (scheme base))
         (define-syntax nest
           (syntax-rules () ((_ () form) form) ((_ (x . rest) form) (nest rest form))))
         (let ()
           (nest ({}) (define-record-type box (make-box value) box? (value when)))
           (when (make-box 5)))",
        "x ".repeat(200)
    );
    assert_program_eval_to(&nested, "5");
}

/// `define-library` and `library` are not keywords: no library binds them, and
/// a top-level form headed by either defines a library only while the name is
/// unbound. Bound to a procedure, a macro or an import, the form is a call or
/// a use, as chibi 0.12 and Gauche 0.9.15 answer every row here (#610). The
/// backends used to send the form to the library loader by its spelling, which
/// then refused it as a malformed library.
#[test]
fn a_top_level_form_headed_by_a_bound_library_keyword_is_not_a_library() {
    for name in ["define-library", "library"] {
        assert_program_eval_to(
            &format!(
                "(import (scheme base))
                 (define ({name} . args) (list 'called args))
                 ({name} 1 2)"
            ),
            "(called (1 2))",
        );
    }
    assert_program_eval_to(
        "(import (scheme base))
         (define-syntax define-library
           (syntax-rules () ((_ x ...) (list 'expanded x ...))))
         (define-library 1 2)",
        "(expanded 1 2)",
    );
    assert_program_eval_to(
        "(import (scheme base) (rename (only (scheme base) list) (list define-library)))
         (define-library 1 2)",
        "(1 2)",
    );
}

/// The other half: unbound where the form is evaluated, the name defines a
/// library, even after a program bound it in a body, where the binding does
/// not reach the top level.
#[test]
fn a_top_level_form_headed_by_an_unbound_library_keyword_is_a_library() {
    assert_program_eval_to(
        "(import (scheme base))
         (define (f) (define (define-library . args) args) (define-library 'inner))
         (define-library (test unbound-keyword)
           (export x)
           (import (scheme base))
           (begin (define x 'loaded)))
         (import (test unbound-keyword))
         (list x (f))",
        "(loaded (inner))",
    );
}

// #463: a begin is expanded before it executes, but definitions must already
// affect subsequent expansion. Fresh programs keep these top-level keyword
// redefinitions from poisoning unrelated Scheme suite rows. Chibi 0.12 and
// Gauche 0.9.15 agree on the original three heads and recursive definitions.
#[test]
fn top_level_begin_definitions_shadow_heads_and_value_references() {
    for (name, formals, call) in [
        ("when", "x", "(when 1)"),
        ("if", "a b c", "(if 1 2 3)"),
        ("apply", "f xs", "(apply + '(1 2))"),
    ] {
        assert_program_eval_to(
            &format!(
                "(import (scheme base))
                      (begin (define ({name} {formals}) 'mine)
                             (list (procedure? {name}) {call}))"
            ),
            "(#t mine)",
        );
    }
}

#[test]
fn top_level_definition_is_visible_in_its_own_body() {
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define (apply f xs)
                  (if (null? xs) 'mine (apply f (cdr xs))))
                (apply + '(1 2)))",
        "mine",
    );
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define when (lambda (n) (if (= n 0) 'mine (when (- n 1)))))
                (when 2))",
        "mine",
    );
}

#[test]
fn top_level_definitions_do_not_reexpand_earlier_function_bodies() {
    assert_program_eval_to(
        "(import (scheme base))
         (define-syntax k (syntax-rules () ((_) 'old)))
         (begin (define (call-k) (k))
                (define (k) 'new)
                (call-k))",
        "old",
    );
}

#[test]
fn top_level_declaration_does_not_overwrite_a_runtime_value() {
    // Preserve Patina's existing value/assignment behavior (also Gauche's).
    // Chibi instead exposes an uninitialized location in this initializer.
    assert_program_eval_to(
        "(import (scheme base))
         (define x 10)
         (begin (define x (+ x 1)) (define x (+ x 1)) x)",
        "12",
    );
}

#[test]
fn nested_and_generated_top_level_definitions_take_effect() {
    assert_program_eval_to(
        "(import (scheme base))
         (define-syntax def (syntax-rules () ((_ name) (define (name x) 'mine))))
         (begin (begin (def when)) (when 1))",
        "mine",
    );
    assert_program_eval_to(
        "(import (scheme base))
         (define-syntax run
           (syntax-rules ()
             ((_ result) (begin (define (when x) 'private)
                                (define result (when 1))))))
         (begin (run result) (list result (when #t 'public)))",
        "(private public)",
    );
}

#[test]
fn top_level_variable_and_syntax_declarations_follow_source_order() {
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define (k) 'variable)
                (define-syntax k (syntax-rules () ((_) 'macro)))
                (k))",
        "macro",
    );
    // Chibi follows the later variable declaration. Gauche keeps expanding
    // the macro in this same-begin syntax/variable redefinition case.
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define-syntax k (syntax-rules () ((_) 'macro)))
                (define (k) 'variable)
                (k))",
        "variable",
    );
}

#[test]
fn top_level_declarations_participate_in_literal_matching() {
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define else #f) (cond (else 'wrong) (#t 'right)))",
        "right",
    );
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define token #f)
                (define-syntax m (syntax-rules (token)
                  ((_ token) 'literal) ((_ x) 'other)))
                (m token))",
        "literal",
    );
}

#[test]
fn macro_compilation_sees_declared_variables_but_retains_the_live_environment() {
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define ... #f)
                (define-syntax m (syntax-rules () ((_ x ...) (list ... x))))
                (m 1 2))",
        "(2 1)",
    );
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define (when x) 'first)
                (define-syntax m (syntax-rules () ((_) (when 1)))))
         (set! when (lambda (x) 'later))
         (m)",
        "later",
    );
}

#[test]
fn top_level_declarations_preserve_imported_macro_bindings() {
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define (if a b c) 'mine)
                (list (if 1 2 3) (when #t 'library)))",
        "(mine library)",
    );
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define (when x) 'mine)
                (let-syntax ((m (syntax-rules () ((_) (when 1))))) (m)))",
        "mine",
    );
}

#[test]
fn top_level_declarations_work_in_libraries_and_eval() {
    assert_program_eval_to(
        "(define-library (test declarations)
           (import (scheme base)) (export result)
           (begin (begin (define (when x) 'library)
                         (define result (when 1)))))
         (import (test declarations)) result",
        "library",
    );
    assert_program_eval_to(
        "(import (scheme base) (scheme eval) (scheme repl))
         (eval '(begin (define (when x) 'evaluated) (when 1))
               (interaction-environment))",
        "evaluated",
    );
}

#[test]
fn imports_supersede_only_the_declarations_they_install() {
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define (when x) 'mine)
                (import (only (scheme base) when))
                (when #t 'imported))",
        "imported",
    );
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define (when x) 'mine)
                (import (only (scheme base) quote))
                (when 1))",
        "mine",
    );
    assert_program_eval_to(
        "(define-library (test mutable-declaration)
           (import (scheme base)) (export value change!)
           (begin (define value 1) (define (change!) (set! value 42))))
         (import (scheme base))
         (begin (define pending #f)
                (import (test mutable-declaration))
                (change!) value)",
        "42",
    );
}

#[test]
fn top_level_declarations_keep_lexical_syntax_and_splicing_scopes() {
    assert_program_eval_to(
        "(import (scheme base))
         (begin (define (when x) 'global)
                (list (let-syntax ((when (syntax-rules () ((_) 'local)))) (when))
                      (when 1)))",
        "(local global)",
    );
    assert_program_eval_to(
        "(import (scheme base) (srfi 188))
         (begin (splicing-let-syntax () (define (when x) 'spliced))
                (when 1))",
        "spliced",
    );
}

#[test]
fn failed_expansion_does_not_leave_variable_declarations_behind() {
    fn check<B: patina_runtime::Backend>(interpreter: patina_interpreter::Interpreter<B>) {
        interpreter
            .eval_program("(import (scheme base)) (define x 10)")
            .unwrap();
        assert!(interpreter.eval_str(
            "(begin (define x 99) (define (if a b c) 'mine) (syntax-error \"stop\"))",
        ).is_err());
        let value = interpreter.eval_str("(if #t x 0)").unwrap();
        assert_eq!(interpreter.display_tagged(value), "10");
    }
    check(common::tree_walker_interpreter());
    check(common::vm_interpreter());
}

#[test]
fn import_initializers_cannot_observe_expansion_placeholders() {
    // File libraries initialize on import; inline define-library initializes
    // eagerly, before the callback below has been installed.
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("test")).unwrap();
    std::fs::write(
        dir.path().join("test/declaration-observer.sld"),
        "(define-library (test declaration-observer)
           (import (scheme base) (test declaration-callback)) (export observed)
           (begin (define observed (read-value))))",
    )
    .unwrap();
    let program = "(define-library (test declaration-callback)
           (import (scheme base)) (export install! read-value)
           (begin (define getter #f)
                  (define (install! proc) (set! getter proc))
                  (define (read-value) (getter))))
         (import (scheme base) (test declaration-callback))
         (define x 10)
         (install! (lambda () x))
         (begin (define x (+ x 1))
                (import (test declaration-observer))
                (+ x observed))";
    let vm = common::vm_interpreter();
    vm.backend()
        .add_library_search_path(dir.path().to_path_buf());
    assert_eq!(
        vm.raw_value(&vm.eval_program(program).unwrap()).as_fixnum(),
        Some(21)
    );
    let tw = common::tree_walker_interpreter();
    tw.backend()
        .add_library_search_path(dir.path().to_path_buf());
    assert_eq!(
        tw.raw_value(&tw.eval_program(program).unwrap()).as_fixnum(),
        Some(21)
    );
}

// ============================================================================
// The order in which a body is read (#889, #1515)
// ============================================================================
//
// `expansion/bodies.scm` has the shapes that chibi and Gauche answer too.

/// An expression waits until the whole body has been read, as the right side of
/// a definition does, so it means a macro that the body defines below it.
///
/// R7RS 5.3.2 puts every definition above the expressions, so this is Patina's
/// choice (`PRD/macro/SYNTAX_CASE_DESIGN.md`, "A body"). chibi 0.12 expands the
/// expression at once, and Gauche 0.9.15 and Chez 10.4.1 refuse the
/// `define-syntax` below it.
#[test]
fn an_expression_means_a_macro_that_its_body_defines_below_it() {
    for (program, expected) in [
        // The use is inside an expression, and is one.
        (
            "(define-syntax step (syntax-rules () ((_) 'outer)))
             (let ((seen #f))
               (let ()
                 (set! seen (step))
                 (define-syntax step (syntax-rules () ((_) 'inner)))
                 seen))",
            "inner",
        ),
        (
            "(let ((seen #f))
               (let ()
                 (note)
                 (define-syntax note (syntax-rules () ((_) (set! seen 'inner))))
                 seen))",
            "inner",
        ),
        // What it expands to can be several expressions, or none.
        (
            "(let ((seen '()))
               (let ()
                 (note 1)
                 (note 2)
                 (define-syntax note
                   (syntax-rules ()
                     ((_ 2) (begin))
                     ((_ x) (begin (set! seen (cons x seen)) (set! seen (cons x seen))))))
                 seen))",
            "(1 1)",
        ),
        // With no expression at its end a body has an unspecified value.
        (
            "(eqv? 5 (let () 5 (note) (define-syntax note (syntax-rules () ((_) (begin))))))",
            "#f",
        ),
    ] {
        assert_program_eval_to(&format!("(import (scheme base)) {program}"), expected);
    }
}

/// A macro use that is an expression is expanded where it stands, as one that
/// makes a definition is, and stays what it was. The first program is a use of
/// `(scheme base)`'s `when` and then a call of the body's. A body that ends with
/// a definition has an unspecified value, not that of an expression above it.
///
/// chibi 0.12 answers each the same. Gauche 0.9.15 takes a definition below an
/// expression only in a body that is itself at top level, and there it does too.
#[test]
fn a_body_can_have_a_definition_below_an_expression() {
    for (program, expected) in [
        (
            "(define (f)
               (when #t 1)
               (define (when a b) (list 'mine b))
               (when #t 2))
             (f)",
            "(mine 2)",
        ),
        ("(eqv? 5 (let () 5 (define x 1)))", "#f"),
        (
            "(eqv? 5 (let () 5 (define-syntax k (syntax-rules () ((_) 1)))))",
            "#f",
        ),
        (
            "(eqv? 5 (let () 5 (begin (define-syntax k (syntax-rules () ((_) 1))))))",
            "#f",
        ),
    ] {
        assert_program_eval_to(&format!("(import (scheme base)) {program}"), expected);
    }
}

/// A macro that is defined below its use cannot make a definition: the body has
/// been read without it. chibi, Gauche and Chez refuse these too. It is a
/// variable of the definition that has no value there, or the macro that comes
/// too late.
#[test]
fn a_definition_by_a_macro_defined_below_its_use_is_refused() {
    for (rule, z) in [
        ("((_ n) (define n 1))", "z"),
        ("((_ n) (begin 1 (begin (define n 1))))", "z"),
        ("((_ n) (cond-expand (r7rs (define-values (n) 1))))", "z"),
        ("((_ n) (define-syntax n (syntax-rules () ((_) 1))))", "(z)"),
    ] {
        assert_program_eval_error_at(
            &format!(
                "(import (scheme base))
                 (let () (def z) (define-syntax def (syntax-rules () {rule})) {z})"
            ),
            ErrorClass::BeforeRun,
            ErrorClass::BeforeRun,
            "a macro that makes a definition has to be defined above its use",
        );
    }
}

// ============================================================================
// Where a definition may stand
// ============================================================================
//
// `expansion/bodies.scm` has the shapes that chibi and Gauche refuse too.

/// A definition may not stand in an expression of a body (#885): it belongs
/// where a form of the body stands. Until 2026-12-31 the two backends took it,
/// and differed: the VM bound a macro's own by its bare name, as a global that
/// every use of the macro shared. chibi and Chez refuse each of these. Gauche
/// refuses them in a procedure's body.
#[test]
fn a_definition_in_an_expression_of_a_body_is_refused() {
    for expression in [
        "(if #t (define x 1))",
        "(if #t 1 (begin 2 (define x 1)))",
        "(when #t (define x 1) (+ x 1))",
        "(cond (#t (define x 1)))",
        "(do ((i 0 (+ i 1))) ((= i 1)) (define x 1))",
        "(and #t (define x 1))",
        "(list (begin (define x 1) x))",
        "((begin (define x car) x) '(1))",
        "(apply + (begin (define x '(1)) x))",
        "(set! y (define x 1))",
        "`(1 ,(begin (define x 1) x))",
        "(define z (begin (define x 1) x))",
        "(when #t (define (x) 1))",
        "(when #t (define-values (x) 1))",
        "(when #t (define-record-type point (make-point x) point?))",
        "(when #t (define-syntax x (syntax-rules () ((_) 1))))",
        "(when #t (cond-expand (r7rs (define x 1))))",
        "(when #t (define-x))",
    ] {
        for body in [
            format!("(define (f y) {expression} 2)"),
            format!("(define f (lambda (y) 1 {expression}))"),
            format!("(let ((y 1)) {expression} 2)"),
            format!("(define (f) (define y 1) (begin (begin {expression})) 2)"),
            format!("(let-syntax () (define y 1) {expression} 2)"),
        ] {
            assert_program_eval_error_at(
                &format!(
                    "(import (scheme base))
                     (define-syntax define-x (syntax-rules () ((_) (begin (define x 1) x))))
                     {body}"
                ),
                ErrorClass::BeforeRun,
                ErrorClass::BeforeRun,
                "in an expression: a definition belongs at top level or in a body",
            );
        }
    }
}

/// Nor in one of a library, at its top level or in a procedure of it. A form that
/// splices has its parts where it stands, and is none. chibi answers so. Gauche
/// takes a definition in an expression at a library's top level.
#[test]
fn a_definition_in_an_expression_of_a_library_is_refused() {
    let program = |body: &str| {
        format!(
            "(define-library (t defines)
               (export x)
               (import (scheme base) (scheme lazy) (srfi 188))
               (begin {body}))
             (import (scheme base) (t defines))
             x"
        )
    };
    for body in [
        "(if #t (define x 1))",
        "(when #t (define-values (x) 1))",
        "(begin (when #t (define-syntax x (syntax-rules () ((_) 1)))))",
        "(define x (begin (define y 1) y))",
        "(define (x) (when #t (define y 1) y))",
        "(define x (delay (begin (define y 1) y)))",
        "(splicing-let-syntax () (when #t (define x 1)))",
    ] {
        assert_program_eval_error_at(
            &program(body),
            // The library is loaded as the program runs.
            ErrorClass::AtRuntime,
            ErrorClass::AtRuntime,
            "in an expression: a definition belongs at top level or in a body",
        );
    }
    for body in [
        "(begin (begin (define x 1)))",
        "(cond-expand (r7rs (define x 1)) (else))",
        "(splicing-let-syntax ((is (syntax-rules () ((_ n v) (define n v))))) (is x 1))",
        "(define x (if #t (let () (define y 1) y)))",
        "(define x (if #t (let-syntax () (define y 1) y)))",
    ] {
        assert_program_eval_to(&program(body), "1");
    }
}

/// At the top level of a program it is a definition of the program, as Gauche has
/// it (`PRD/macro/SYNTAX_CASE_DESIGN.md`, decision 12). chibi and Chez refuse it.
/// What `eval` and `load` evaluate is at top level.
#[test]
fn a_definition_in_an_expression_at_top_level_is_the_programs() {
    for (program, expected) in [
        ("(if #t (define x 1)) (+ x 1)", "2"),
        ("(when #t (define-values (x y) (values 1 2))) (+ x y)", "3"),
        ("(define y (begin (define x 1) x)) (+ x y)", "2"),
        (
            "(cond (#t (define-syntax x (syntax-rules () ((_) 2))))) (x)",
            "2",
        ),
        ("(begin (when #t (define x 1)) (+ x 1))", "2"),
        (
            "(import (srfi 188))
             (splicing-let-syntax () (when #t (define x 1))) (+ x 1)",
            "2",
        ),
        (
            "(import (scheme eval) (scheme repl))
             (define (f) (eval '(when #t (define x 1)) (interaction-environment)))
             (f)
             (+ x 1)",
            "2",
        ),
    ] {
        assert_program_eval_to(&format!("(import (scheme base)) {program}"), expected);
    }
}

// ============================================================================
// Auxiliary syntax
// ============================================================================

/// In head position an auxiliary keyword is a mistake, and saying which beats
/// reporting that a symbol is not a procedure — which is what `(else 1)` used
/// to report, via the variable binding.
#[test]
fn test_auxiliary_syntax_in_head_position_is_an_error() {
    assert_program_eval_error("(import (scheme base)) (else 1 2)");
    assert_program_eval_error("(import (scheme base)) (=> 1 2)");
}

// That `else` and `=>` still do their real job — matching as `syntax-rules`
// literals inside `cond` and `case` — is already covered on both backends by
// `tests/scheme/expansion/derived-forms.scm` ("cond falls through to else",
// "cond's => passes the test's value", "case falls through to else"). Not
// restated here: those are the regression guards
// for `cond`/`case`, and a second copy only splits the failure across two
// files.

// ============================================================================
// The head of a transformer (#1295)
// ============================================================================

/// What a transformer is refused with whose head is not `syntax-rules` where
/// it stands: the head as the program wrote it, and what is wrong with it.
fn not_the_keyword(head: &str) -> String {
    format!("expected a `syntax-rules` transformer, but `{head}` is not bound to that keyword here")
}

/// `syntax-rules` is the head of a transformer by its binding, so the word
/// bound to something else is refused, before its form runs. Until #1295 the
/// word was the keyword whatever it was bound to. That a renamed or a
/// prefixed one works is `expansion/keyword-bindings.scm`'s half, which also
/// has the local shapes here, for chibi and Gauche to answer; what they
/// cannot show is the message. A body that defines the word as a variable
/// below the transformer has not changed it: that is in
/// `expansion/bodies.scm`.
#[test]
fn a_transformer_headed_by_a_rebound_syntax_rules_is_refused() {
    for program in [
        // A parameter.
        "((lambda (syntax-rules)
            (define-syntax five (syntax-rules () ((_) 5)))
            (five))
          list)",
        // A `let`.
        "(let ((syntax-rules list))
           (define-syntax five (syntax-rules () ((_) 5)))
           (five))",
        "(let ((syntax-rules list))
           (let-syntax ((five (syntax-rules () ((_) 5)))) (five)))",
        // A definition at top level, of a variable and of a macro.
        "(define (syntax-rules . args) args)
         (define-syntax five (syntax-rules () ((_) 5)))
         (five)",
        "(define-syntax syntax-rules (syntax-rules () ((_ . args) 'mine)))
         (define-syntax five (syntax-rules () ((_) 5)))
         (five)",
        // A definition above it in the same body.
        "(define (f)
           (define syntax-rules 1)
           (define-syntax five (syntax-rules () ((_) 5)))
           (list (five) syntax-rules))
         (f)",
    ] {
        assert_program_eval_error_at(
            &format!("(import (scheme base)) {program}"),
            ErrorClass::BeforeRun,
            ErrorClass::BeforeRun,
            &not_the_keyword("syntax-rules"),
        );
    }
}

/// Being a keyword is not enough: another one is refused, an auxiliary one
/// included, and is named.
#[test]
fn a_transformer_headed_by_another_keyword_is_refused() {
    for keyword in ["if", "else"] {
        assert_program_eval_error_at(
            &format!(
                "(import (scheme base))
                 (define-syntax five ({keyword} () ((_) 5)))
                 (five)"
            ),
            ErrorClass::BeforeRun,
            ErrorClass::BeforeRun,
            &not_the_keyword(keyword),
        );
    }
}

/// A transformer that is empty, or has no identifier at its head, is refused
/// too, with no name to give.
#[test]
fn a_transformer_with_no_identifier_at_its_head_is_refused() {
    for transformer in ["()", "(7 () ((_) 5))", "((syntax-rules) () ((_) 5))"] {
        assert_program_eval_error_at(
            &format!(
                "(import (scheme base))
                 (define-syntax five {transformer})
                 (five)"
            ),
            ErrorClass::BeforeRun,
            ErrorClass::BeforeRun,
            "expected a `syntax-rules` transformer",
        );
    }
}

/// A library that forgot to import `syntax-rules` is told which name is not
/// bound. It compiled until #1295, where chibi and Gauche refuse it. An inline
/// library is loaded as the program runs, so the refusal is `AtRuntime`.
#[test]
fn a_library_that_does_not_import_syntax_rules_cannot_use_it() {
    assert_program_eval_error_at(
        "(define-library (test no syntax-rules)
           (import (only (scheme base) define define-syntax))
           (export f)
           (begin
             (define-syntax five (syntax-rules () ((_) 5)))
             (define (f) (five))))
         (import (test no syntax-rules))
         (f)",
        ErrorClass::AtRuntime,
        ErrorClass::AtRuntime,
        &not_the_keyword("syntax-rules"),
    );
}

/// A head that a library's template wrote is named as it was written there,
/// not by the spelling an expansion gives a name the program cannot reach
/// (`constant.430`). The head is the library's private macro, and a macro use
/// is no transformer here; chibi and Gauche expand it first, and take it.
#[test]
fn a_librarys_head_is_named_as_its_template_wrote_it() {
    assert_program_eval_error_at(
        "(define-library (test macro as transformer)
           (import (scheme base))
           (export def-five)
           (begin
             (define-syntax constant
               (syntax-rules () ((_ value) (syntax-rules () ((_) value)))))
             (define-syntax def-five
               (syntax-rules () ((_ name) (define-syntax name (constant 5)))))))
         (import (scheme base) (test macro as transformer))
         (def-five five)",
        ErrorClass::BeforeRun,
        ErrorClass::BeforeRun,
        &not_the_keyword("constant"),
    );
}

/// A transformer's head means what the template that wrote it means by it, and
/// not a variable that the macro's use named so: `(g)` defines the word it was
/// handed, `syntax-rules`, and writes a transformer beside it. chibi and Gauche
/// answer alike. Until #1447 the word captured the head.
#[test]
fn a_word_from_the_use_does_not_capture_a_templates_head() {
    let program = |own: &str| {
        format!(
            "(import (scheme base)
                     (rename (only (scheme base) syntax-rules) (syntax-rules rules)))
             (define-syntax gen
               (rules ()
                 ((_ g word)
                  (begin
                    {own}
                    (define-syntax g
                      (rules ()
                        ((_)
                         (begin
                           (define word 2)
                           (let ()
                             (define-syntax five (syntax-rules () ((_) 5)))
                             (five))))))))))
             (gen g syntax-rules)
             (g)"
        )
    };
    // Where `gen` defines the word too, the template's head is that variable.
    assert_program_eval_error_at(
        &program("(define syntax-rules 1)"),
        ErrorClass::BeforeRun,
        ErrorClass::BeforeRun,
        &not_the_keyword("syntax-rules"),
    );
    assert_program_eval_to(&program(""), "5");
}

/// A bundled library whose macro writes a transformer into the library that
/// uses it: `define-enumeration`. The user imports only what it writes, so the
/// `syntax-rules` is one it cannot name, and until #1295 it could not be
/// loaded. (The other shapes are rows of `expansion/relinked-names.scm`.)
/// Gauche answers as asserted, and so does chibi, both with the three
/// `(r6rs ...)` libraries of `lib/` this needs.
#[test]
fn define_enumeration_works_where_syntax_rules_is_not_imported() {
    assert_program_eval_to(
        "(define-library (test colours)
           (import (only (scheme base) define) (r6rs enums))
           (export colours)
           (begin
             (define-enumeration colour (black white red) colour-set)
             (define (colours) (enum-set->list (colour-set white black)))))
         (import (test colours))
         (colours)",
        "(black white)",
    );
}

// ============================================================================
// Keywords travel through import sets
// ============================================================================

// A renamed keyword is the *same* interned marker, not a copy: pinned by
// `core_syntax_is_interned_per_heap` in `patina-core`, which is where it moved
// when `(eqv? begin blk)` stopped evaluating.

/// `only` selecting a keyword works because there is now something to select.
/// It used to *reject the program* — "Identifier 'begin' not found in import
/// set" — which is what the first consumer of a blanket re-export does.
#[test]
fn test_only_can_select_a_keyword() {
    assert_program_eval_to(
        "(import (only (scheme base) begin quote list) (scheme write))
         (begin (list 1 2))",
        "(1 2)",
    );
}

// ============================================================================
// Stage 2 — an import set scopes keywords like any other binding
// ============================================================================

/// The keyword form of the rule stage 2 exists for: a library gets syntax only
/// by importing it. `begin` is excluded here, so the body cannot use it — which
/// is chibi's and Gauche's answer, and was impossible to reach while the
/// desugarer recognized keywords by spelling wherever they were unbound.
#[test]
fn test_except_hides_a_keyword_from_a_library() {
    assert_program_eval_error(
        r#"
        (define-library (syn ex)
          (import (except (scheme base) begin))
          (export go)
          (begin (define (go) (begin 1 2))))
        (import (syn ex))
        (go)
        "#,
    );
}

/// And `prefix` moves it rather than duplicating it: the prefixed name works
/// (that much was true from stage 1) and the bare one no longer does.
#[test]
fn test_prefix_moves_a_keyword_out_of_the_bare_spelling() {
    assert_program_eval_to(
        r#"
        (define-library (syn pfx)
          (import (prefix (scheme base) s:))
          (export go)
          ;; The outer `begin` is a library declaration, which the .sld parser
          ;; reads structurally and no import set touches. Everything inside it
          ;; is ordinary code and must use the prefixed names.
          (begin (s:define (go) (s:begin 1 2))))
        (import (syn pfx))
        (go)
        "#,
        "2",
    );
    assert_program_eval_error(
        r#"
        (define-library (syn pfx2)
          (import (prefix (scheme base) s:))
          (export go)
          (begin (s:define (go) (begin 1 2))))
        (import (syn pfx2))
        (go)
        "#,
    );
}

/// `(null-environment 5)` is null now. It used to admit any R7RS form the
/// desugarer knew by spelling — `cond-expand`, `include`, `import`,
/// `syntax-error` — because none of them was bound there to be left out.
#[test]
fn test_null_environment_admits_only_r5rs_syntax() {
    assert_program_eval_error(
        "(import (scheme base) (scheme eval) (scheme r5rs))
         (eval '(cond-expand (else 42)) (null-environment 5))",
    );
    // The R5RS keywords it *should* have still work, so the environment is
    // narrowed rather than empty.
    assert_program_eval_to(
        "(import (scheme base) (scheme eval) (scheme r5rs) (scheme write))
         (eval '(begin 1 2) (null-environment 5))",
        "2",
    );
    // `unquote` and `unquote-splicing` are bindings that `quasiquote` asks for
    // (#778), so the environment needs them beside it. R5RS has them as parts
    // of its syntax and lists neither.
    assert_program_eval_to(
        "(import (scheme base) (scheme eval) (scheme r5rs))
         (eval '(let ((x 2)) `(1 ,x ,@'(3))) (null-environment 5))",
        "(1 2 3)",
    );
}

/// `unquote`, `unquote-splicing` and a nested `quasiquote` are recognised by
/// what they are bound to (#778). `expansion/quasiquote-templates.scm` has the
/// shapes a suite file can hold; these define one at top level, and use a
/// library that does not import them. chibi 0.12 and Gauche 0.9.15 answer the
/// same data.
#[test]
fn the_words_of_a_template_are_bindings() {
    assert_program_eval_to(
        "(import (scheme base))
         (define unquote 5)
         (equal? `(1 ,(+ 1 1)) '(1 (unquote (+ 1 1))))",
        "#t",
    );
    // One defined as a macro is that macro in code, and data in a template.
    assert_program_eval_to(
        "(import (scheme base))
         (define-syntax unquote (syntax-rules () ((_ x) (list 'mine x))))
         (list ,1 (equal? `(1 ,2) '(1 (unquote 2))))",
        "((mine 1) #t)",
    );
    assert_program_eval_to(
        "(define-library (t no-unquote)
           (export f)
           (import (only (scheme base) define quasiquote unquote-splicing list))
           (begin (define (f x) `(1 ,x ,@(list x)))))
         (import (scheme base) (t no-unquote))
         (equal? (f 2) '(1 (unquote x) 2))",
        "#t",
    );
}

// ============================================================================
// The top level is not covered by any of the above, and not because of keywords
// ============================================================================

/// At the top level an import set does not remove anything, because
/// `load_bootstrap` seeds every `(scheme base)` export into the global
/// environment before a program runs — that is what lets a script with no
/// `import` at all work, which Patina supports and chibi does not.
///
/// **Not a keyword defect**, which is the point of asserting `car` beside
/// `begin`: an ordinary procedure survives `except` exactly the same way. The
/// design doc listed the top-level `(except … begin)` case under stage 2, and
/// that was a misattribution — deleting the spelling fallback fixed the library
/// case above and could not have fixed this one. Its fix is to stop pre-seeding
/// the global environment, which is a deliberate REPL affordance and a separate
/// decision.
#[test]
fn test_a_top_level_import_set_removes_nothing_keyword_or_not() {
    assert_program_eval_to("(import (except (scheme base) begin)) (begin 1 2)", "2");
    assert_program_eval_to(
        "(import (except (scheme base) car) (scheme write)) (car (list 1 2))",
        "1",
    );
}
