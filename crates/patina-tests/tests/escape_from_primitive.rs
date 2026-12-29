//! Escaping out of a callback that a Rust primitive is running.
//!
//! A higher-order primitive re-enters the VM to run its callback. If a
//! continuation captured *outside* is invoked *inside*, the nested frames are
//! popped rather than run to completion — and until 2026-08-15 the VM then
//! wrote the primitive's result through a register base belonging to a frame
//! that no longer existed, taking the process down with `index out of bounds`
//! in `set_reg_at`. The tree-walker returned the right answer throughout, so
//! it is the expectation here.
//!
//! The primitive is also *abandoned* now rather than left running on a stack
//! it no longer owns: `ApplyContext::apply_proc` returns a non-catchable
//! `ContinuationEscape` so the primitive unwinds through its own `?`, and the
//! dispatch loop takes the value from there.
//!
//! The escape is told by the continuation, not the frames. Each re-entry
//! boundary has an id, a continuation records the boundaries it was captured
//! inside (`VmContinuation::reentry`), and one that arrives from outside a
//! boundary leaves it. Frame depth told it until 2026-09-23, and could not
//! tell every case: a continuation captured before the primitive was called
//! and one the callback captured after a tail call popped its own frame
//! restore the very same machine (#469, #472, #474), and one captured outside
//! at a deeper stack restores more frames than the callback started with,
//! which panicked (#473). #420 had closed two tail-position routes just before
//! by running the primitive before the pop. The rows are in `cps-features.scm`
//! and `prompts.scm`.
//!
//! Re-entering a callback's continuation after its primitive has *returned*
//! is a different defect: a Rust frame cannot be part of a continuation, so
//! nothing can resume the primitive. The procedures that call back into the
//! program are Scheme since #471 for that reason — `member` and `assoc` with a
//! comparator, `call-with-port` and the file variants — and the VM's `force`
//! runs a promise's thunk in a stub frame since #476. A parameter's converter
//! is a call the machine makes since #478: `make-parameter`,
//! `%parameter-convert` and `%parameter-set!` are resumable primitives
//! (`patina_primitives::Step`), which hand the call to the VM's `resume_stub`
//! frame or the tree-walker's `ResumePrimitive` continuation and are resumed
//! with its result. `eval` and `load` are resumable too since #477: each hands
//! the machine a datum to evaluate (`Step::Eval`), which the VM compiles into
//! a closure for the stub frame to call and the tree-walker runs on the
//! trampoline it is on. `parameterize` calls a procedure a program wrote to
//! act as a parameter from Scheme since #784, so no primitive a program
//! reaches through `(scheme base)` calls back into the program from Rust.
//! A host's primitive can, on a nested loop beneath its context: the rows that
//! are about that call `(test from-rust)`'s `member`, `assoc` and
//! `call-with-port` (`common::with_calls_from_rust`). Patina's own three of the
//! kind, in its internal libraries, went with #1503.
//!
//! # The tree-walker's side, closed 2026-09-10
//!
//! Its callbacks run on a nested trampoline, which used to start with every
//! stack empty and to read every continuation invoke inside the callback as
//! leaving the primitive — so the rest of the *program* ran from inside the
//! callback, and the callback's value became the form's. Each trampoline now
//! carries its caller's three stacks and an identity that captured
//! continuations record (`cps_eval/types.rs`), and a jump resumes in place,
//! escapes through the primitive, or reports a callback whose primitive has
//! returned, by that identity. The rows this file held as `assert_divergence`
//! quarantines while that was open are plain rows in
//! `tests/scheme/control/cps-features.scm` now, arbitrated by chibi and
//! Gauche, and so is everything else here that needs neither a file on disk
//! nor `eval`'s environment (the "Escaping out of a callback" section there).
//! What stays: the matrix below, whose port rows need real files and whose
//! `eval` row needs `interaction-environment` to see a script's definitions,
//! which Gauche's does not; the `eval` escape, for the same reason; and the
//! port-open test, for the files.

#![expect(
    clippy::disallowed_macros,
    reason = "WATCHED: the heap the test's writers report on as they drop (#785)"
)]

mod common;
use common::{assert_program_eval_to, scratch_path};
use tempfile::TempDir;

fn assert_library_program(root: &std::path::Path, program: &str, expected: &str) {
    use patina_interpreter::Interpreter;
    use patina_runtime::Backend;

    fn run<B: Backend>(interpreter: &Interpreter<B>, program: &str) -> String {
        let value = interpreter
            .eval_program(program)
            .unwrap_or_else(|e| panic!("{program}: {e}"));
        interpreter.display_tagged(value)
    }
    let vm = common::vm_interpreter();
    vm.backend().add_library_search_path(root.to_path_buf());
    let tw = common::tree_walker_interpreter();
    tw.backend().add_library_search_path(root.to_path_buf());
    assert_eq!(run(&vm, program), expected, "VM: {program}");
    assert_eq!(run(&tw, program), expected, "tree-walker: {program}");
}

/// #425: a failed library load must deliver the original raised object to
/// the caller's handler. Real .sld files defer evaluation until the guarded
/// load; inline define-library would fail before the guard was installed.
/// Measured 2026-09-26: chibi 0.12 and Gauche 0.9.15 preserve "boom" and
/// (1 2). Chibi also preserves a raised symbol; Gauche replaces it with a
/// "given non-condition object" error. Retry behavior follows chibi, as in
/// the #482 regression below.
#[test]
fn library_load_preserves_raised_objects_and_can_be_retried() {
    let root = TempDir::new().unwrap();
    let dir = root.path().join("payload425");
    std::fs::create_dir(&dir).unwrap();
    for (name, body, expected) in [
        ("error", "(error \"boom\" 1 2)", "(\"boom\" (1 2))"),
        (
            "raised",
            "(raise (guard (e (else e)) (error \"boom\" 1 2)))",
            "(\"boom\" (1 2))",
        ),
        ("symbol", "(raise 'sentinel)", "sentinel"),
    ] {
        std::fs::write(
            dir.join(format!("{name}.sld")),
            format!(
                "(define-library (payload425 {name}) (import (scheme base)) (export y)
               (begin (define y {body}) (set! y 'must-not-run)))"
            ),
        )
        .unwrap();
        std::fs::write(
            dir.join("dependent.sld"),
            format!(
                "(define-library (payload425 dependent) (import (scheme base)
               (rename (only (payload425 {name}) y) (y imported-y)))
               (export y) (begin (define y imported-y)))"
            ),
        )
        .unwrap();
        for library in [name, "dependent"] {
            for load in [
                format!("(environment '(payload425 {library}))"),
                format!("(eval '(import (payload425 {library})) (interaction-environment))"),
            ] {
                let program = format!(
                    r#"
                    (import (scheme base) (scheme eval) (scheme repl))
                    (define (attempt)
                      (guard (e (else (if (error-object? e)
                                           (list (error-object-message e) (error-object-irritants e))
                                           e)))
                        {load}
                        'must-not-return))
                    (list (attempt) (attempt)
                          (guard (e (else 'unbound)) (eval 'y (interaction-environment))))
                "#
                );
                let expected = format!("({expected} {expected} unbound)");
                assert_library_program(root.path(), &program, &expected);
            }
        }
    }
}

/// Library initialization must run its handler in the raise's dynamic
/// extent, then run the after thunk when guard escapes. Both the condition
/// and its mutable irritant retain their identities across a re-raise.
/// Chibi 0.12 agrees (2026-09-26). Gauche 0.9.15 wraps the condition and
/// bypasses the inner handler during compilation: (#f (before after caught)).
#[test]
fn library_load_handlers_preserve_identity_and_wind_order() {
    let root = TempDir::new().unwrap();
    let dir = root.path().join("wind425");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("state.sld"),
        r#"
      (define-library (wind425 state)
        (import (scheme base)) (export token original mark! log)
        (begin
          (define token (vector 'token))
          (define original (guard (e (else e)) (error "boom" token)))
          (define events '())
          (define (mark! x) (set! events (cons x events)))
          (define (log) (reverse events))))
    "#,
    )
    .unwrap();
    std::fs::write(
        dir.join("broken.sld"),
        r#"
      (define-library (wind425 broken)
        (import (scheme base) (wind425 state)) (export y)
        (begin
          (define y
            (dynamic-wind (lambda () (mark! 'before))
                          (lambda () (raise original))
                          (lambda () (mark! 'after))))
          (mark! 'must-not-run)))
    "#,
    )
    .unwrap();
    for load in [
        "(environment '(wind425 broken))",
        "(eval '(import (wind425 broken)) (interaction-environment))",
    ] {
        let program = format!(
            r#"
          (import (scheme base) (scheme eval) (scheme repl) (wind425 state))
          (define result
            (guard (e (else (mark! 'caught)
                           (list (eq? e original)
                                 (eq? (car (error-object-irritants e)) token))))
              (with-exception-handler
                (lambda (e) (mark! 'handler) (raise e))
                (lambda () {load}))))
          (list result (log))
        "#
        );
        assert_library_program(
            root.path(),
            &program,
            "((#t #t) (before handler after caught))",
        );
    }
}

/// Pins the VM's existing resumption behavior, rather than oracle agreement:
/// chibi 0.12 answers #<undef> and Gauche 0.9.15 refuses the raised symbol
/// during library compilation (2026-09-26). Repeating with an error object
/// still gives #<undef> in chibi and an unhandled error in Gauche.
#[test]
fn library_load_can_resume_a_continuable_raise() {
    let root = TempDir::new().unwrap();
    let dir = root.path().join("resume425");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("value.sld"),
        r#"
      (define-library (resume425 value) (import (scheme base)) (export y)
        (begin (define y (raise-continuable 'resume-me)) (set! y (+ y 1))))
    "#,
    )
    .unwrap();
    for load in [
        "(eval 'y (environment '(resume425 value)))",
        "(begin (eval '(import (resume425 value)) (interaction-environment)) (eval 'y (interaction-environment)))",
    ] {
        let program = format!(
            r#"
          (import (scheme base) (scheme eval) (scheme repl))
          (with-exception-handler
            (lambda (e) (if (eq? e 'resume-me) 42 (raise e)))
            (lambda () {load}))
        "#
        );
        assert_library_program(root.path(), &program, "43");
    }
}

/// Once the inherited handler declines an error, returning through the
/// loader must not offer that error to the same handler again. A later
/// evaluation must still be able to handle an unrelated error.
#[test]
fn library_load_does_not_offer_an_unhandled_error_twice() {
    use patina_interpreter::{Interpreter, format_backend_error_with_source};
    use patina_runtime::Backend;

    fn check<B: Backend>(interpreter: &Interpreter<B>, load: &str)
    where
        B::Error: patina_interpreter::HasSourceLocation,
    {
        interpreter
            .eval_program("(import (scheme base) (scheme eval) (scheme repl)) (define calls 0)")
            .unwrap();
        let program = format!(
            r#"
          (with-exception-handler
            (lambda (e) (set! calls (+ calls 1)) (raise e))
            (lambda () {load}))
        "#
        );
        let (result, source_map) =
            interpreter.eval_program_with_source_name(&program, "unhandled425.scm");
        let error = result.expect_err("the handler re-raises");
        let message = format_backend_error_with_source(&error, &source_map.borrow());
        assert!(message.contains("#<error-object: boom 1 2>"), "{message}");
        assert_eq!(
            message.matches("unhandled exception:").count(),
            1,
            "{message}"
        );
        assert_eq!(
            interpreter
                .raw_value(&interpreter.eval_program("calls").unwrap())
                .as_fixnum(),
            Some(1)
        );
        assert_eq!(
            interpreter
                .raw_value(
                    &interpreter
                        .eval_program("(guard (e (else 42)) (car '()))")
                        .unwrap()
                )
                .as_fixnum(),
            Some(42)
        );
    }

    let root = TempDir::new().unwrap();
    let dir = root.path().join("unhandled425");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("broken.sld"),
        r#"
      (define-library (unhandled425 broken) (import (scheme base)) (export y)
        (begin (define y (error "boom" 1 2))))
    "#,
    )
    .unwrap();
    for load in [
        "(environment '(unhandled425 broken))",
        "(eval '(import (unhandled425 broken)) (interaction-environment))",
    ] {
        let vm = common::vm_interpreter();
        vm.backend()
            .add_library_search_path(root.path().to_path_buf());
        check(&vm, load);
        let tw = common::tree_walker_interpreter();
        tw.backend()
            .add_library_search_path(root.path().to_path_buf());
        check(&tw, load);

        // The public loader runs with no Scheme caller to consume the
        // callback marker. Failure there must not poison the next program.
        assert!(
            tw.backend()
                .evaluator()
                .load_library(&["unhandled425".into(), "broken".into()])
                .is_err()
        );
        assert_eq!(
            tw.raw_value(&tw.eval_program("(guard (e (else 42)) (car '()))").unwrap())
                .as_fixnum(),
            Some(42)
        );
    }
}

/// Every re-entrant primitive reachable without a file, **left by both kinds
/// of transfer**: a full continuation escaping out, and an
/// `abort-current-continuation` reaching a prompt outside. `'x` is what each
/// carries, so it is also what the whole expression must produce.
///
/// The escape half is the original sweep. The abort half is issue #177, and
/// the reason the sweep is parameterised rather than duplicated: the two
/// leave a re-entry boundary by *different* routes, and the boundary check
/// that catches one need not catch the other. It did not — an abort lands at
/// exactly the depth a callback returning normally leaves, so the frame-depth
/// test every boundary used read it as a return. `force` was fixed first and
/// alone; `eval` kept the old failure verbatim, and a parameter *set* stored
/// the abort's value into the parameter and never ran the handler.
///
/// That is twice this file's own promise — "every re-entrant primitive" — has
/// been narrower than it sounds. `eval` and the parameter set are listed now
/// because they were missing, not only because they broke.
///
/// And once the other way: `member`, `assoc`, `call-with-port` and the file
/// variants are Scheme since #471, so the first three's rows call a host's,
/// from `(test from-rust)`, and the last two's the primitives under them, from
/// `(patina internal io)`: the standard names would reach no boundary at all. `force`'s row reaches
/// none on either backend now: the VM runs a promise's thunk in a stub frame
/// since #476, and the tree-walker's `force` was always native CPS. Nor do
/// the file variants' rows since #607, which made those primitives resumable
/// so that their opens collect and retry: the machine calls their procedure,
/// as it calls a parameter's converter. They stay, as a check that leaving
/// the procedure still reaches the target.
#[test]
fn test_every_re_entrant_primitive_can_be_left_by_escape_and_by_abort() {
    let dir = TempDir::new().expect("temp dir");
    let input = scratch_path(&dir, "in.txt");
    std::fs::write(&input, "seed\n").expect("seed file");
    let output = scratch_path(&dir, "out.txt");

    // `LEAVE` is what the callback evaluates. Both transfers are spelled
    // through globals so that the `eval` row — which runs its form in a fresh
    // environment — can reach them like any other.
    const PRELUDE: &str = "(import (scheme base) (scheme lazy) (scheme file) \
                           (scheme eval) (scheme repl) \
                           (rename (only (test from-rust) member assoc) \
                                   (member prim-member) (assoc prim-assoc)) \
                           (rename (only (test from-rust) call-with-port) \
                                   (call-with-port prim-call-with-port)) \
                           (rename (only (patina internal io) \
                                         call-with-input-file call-with-output-file) \
                                   (call-with-input-file prim-call-with-input-file) \
                                   (call-with-output-file prim-call-with-output-file))) \
                           (define esc #f) \
                           (define t (make-continuation-prompt-tag 'p)) \
                           (define unwound 0)";

    let bodies = [
        "(prim-member 2 '(1 2 3) (lambda (a b) LEAVE))".to_string(),
        "(prim-assoc 2 '((1 . a) (2 . b)) (lambda (a b) LEAVE))".to_string(),
        "(force (delay LEAVE))".to_string(),
        "(make-parameter 1 (lambda (v) LEAVE))".to_string(),
        // A parameter *set*, which reaches its converter through a different
        // boundary than `parameterize` does — the one that stored the abort's
        // value into the parameter.
        "(let ((q (make-parameter 0 (lambda (v) (if (= v 5) LEAVE v))))) (q 5))".to_string(),
        "(eval 'LEAVE (interaction-environment))".to_string(),
        "(prim-call-with-port (open-output-string) (lambda (p) LEAVE))".to_string(),
        format!(r#"(prim-call-with-input-file "{input}" (lambda (p) LEAVE))"#),
        format!(r#"(prim-call-with-output-file "{output}" (lambda (p) LEAVE))"#),
    ];

    for (transfer, wrap, leave, value) in [
        (
            "escape",
            "(call/cc (lambda (k) (set! esc k) BODY))",
            "(esc 'x)",
            "x",
        ),
        (
            "abort",
            // The handler's answer is not the abort's value, so a callback
            // that returned `'x` cannot pass for a handled abort — which is
            // how #342 got past this sweep when the handler returned `v`.
            "(call-with-continuation-prompt (lambda () BODY) t (lambda (v . _) (list 'handled v)))",
            "(abort-current-continuation t 'x)",
            "(handled x)",
            // Both backends since 2026-09-10. Until then the tree-walker ran
            // most of these callbacks on a nested trampoline that started
            // every stack empty, so the abort found no prompt — the
            // "primitive's callback" hole its winds and handlers had since
            // before prompts. Escaping always worked there, because a full
            // continuation carries its own target rather than searching for
            // one; an abort's landing now carries its prompt's trampoline,
            // so it unwinds through the primitive the same way.
        ),
    ] {
        // In non-tail position the primitive's result has a register to go to
        // in a frame the transfer removes.
        for (position, place) in [("tail", "BODY"), ("non-tail", "(car (list BODY))")] {
            // A `dynamic-wind` between the transfer and its target makes it
            // travel, running the after thunk on the way (#342); with
            // nothing to leave, an abort cuts the machine back in place.
            for (crossing, around, unwinds) in [
                ("nothing", "LEAVE", 0),
                (
                    "a dynamic-wind",
                    "(dynamic-wind (lambda () #f) (lambda () LEAVE) \
                     (lambda () (set! unwound (+ unwound 1))))",
                    1,
                ),
            ] {
                let leave = around.replace("LEAVE", leave);
                for body in &bodies {
                    let body = place.replace("BODY", &body.replace("LEAVE", &leave));
                    let program = format!(
                        "{PRELUDE} (define r {}) (list r unwound)",
                        wrap.replace("BODY", &body)
                    );
                    assert_eq!(
                        common::eval_program(&program),
                        format!("({value} {unwinds})"),
                        "[{transfer}, {position}, crossing {crossing}] {body}"
                    );
                }
            }
        }
    }
}

/// The same primitives, with a composable continuation captured inside the
/// callback by `call-with-composable-continuation` and invoked once the
/// primitive has returned (#1029). Only the primitives that call back from
/// Rust on a nested loop — a host's, `(test from-rust)`'s `member`, `assoc` and
/// `call-with-port` — differ from the rest: their Rust frame is not part of the region on either
/// backend, so nothing can finish the primitive a second time, where the
/// Scheme `member` of `(scheme base)` answers `(1 2 3)` and its
/// `call-with-port` the callback's value (AGENTS.md, "A procedure that calls
/// back into the program").
///
/// Both backends answer those three with an error a program can catch, at
/// different places. The tree-walker refuses the invoke of a region that
/// crosses a primitive's callback (`crosses_callback` in
/// `patina-core/src/continuation.rs`). The VM, whose callbacks run on the
/// same machine, resumes the region and refuses where the callback returns
/// with no primitive to take its value (`RefuseReturn`, #1048; the owner's
/// second ruling of 2026-12-06 on #1053). Until then the frame below read a
/// register nothing had written, which a check build panicked on.
///
/// Every other row is a call the machine makes (a promise's thunk, a
/// converter, `eval`'s code, the file variants' procedure since #607), and
/// both backends resume it alike: `force` keeps the value its promise was
/// first forced with (R7RS §4.2.5), and the parameter rows reach `grab`
/// because R7RS applies a converter to the initial value.
#[test]
fn a_composable_continuation_captured_in_a_rust_callback_is_refused_by_both_backends() {
    let dir = TempDir::new().expect("temp dir");
    let input = scratch_path(&dir, "in.txt");
    std::fs::write(&input, "seed\n").expect("seed file");
    let output = scratch_path(&dir, "out.txt");

    // `grab` captures up to `t`'s prompt the first time it runs and answers
    // its argument. The first answer is the prompt's; the second invokes the
    // capture with `'again` under a fresh prompt, a refusal answering
    // `refused`.
    const PRELUDE: &str = "(import (scheme base) (scheme lazy) (scheme file) \
                           (scheme eval) (scheme repl) \
                           (rename (only (test from-rust) member assoc) \
                                   (member prim-member) (assoc prim-assoc)) \
                           (rename (only (test from-rust) call-with-port) \
                                   (call-with-port prim-call-with-port)) \
                           (rename (only (patina internal io) \
                                         call-with-input-file call-with-output-file) \
                                   (call-with-input-file prim-call-with-input-file) \
                                   (call-with-output-file prim-call-with-output-file))) \
                           (define t (make-continuation-prompt-tag 'p)) \
                           (define kk #f) \
                           (define (grab v) \
                             (call-with-composable-continuation \
                               (lambda (k) (if (not kk) (set! kk k)) v) t)) \
                           (define (starts? m prefix) \
                             (let ((n (string-length prefix))) \
                               (and (>= (string-length m) n) \
                                    (string=? (substring m 0 n) prefix)))) \
                           (define (refusal e) \
                             (and (error-object? e) \
                                  (let ((m (error-object-message e))) \
                                    (cond ((starts? m \"cannot resume\") 'at-invoke) \
                                          ((starts? m \"a procedure called by a primitive returned\") \
                                           'at-return) \
                                          (else #f)))))";

    // (body, first answer, the VM's second, the tree-walker's second)
    let rows = [
        (
            "(prim-member 2 '(1 2 3) (lambda (a b) (grab (= a b))))".to_string(),
            "(2 3)",
            "at-return",
            "at-invoke",
        ),
        (
            "(prim-assoc 2 '((1 . a) (2 . b)) (lambda (a b) (grab (= a b))))".to_string(),
            "(2 . b)",
            "at-return",
            "at-invoke",
        ),
        ("(force (delay (grab 'v)))".to_string(), "v", "v", "v"),
        (
            "((make-parameter 1 (lambda (v) (grab v))))".to_string(),
            "1",
            "again",
            "again",
        ),
        (
            "(let ((q (make-parameter 0 (lambda (v) (if (= v 5) (grab v) v))))) (q 5) (q))"
                .to_string(),
            "5",
            "again",
            "again",
        ),
        (
            "(eval '(grab 'v) (interaction-environment))".to_string(),
            "v",
            "again",
            "again",
        ),
        (
            "(prim-call-with-port (open-output-string) (lambda (p) (grab 'v)))".to_string(),
            "v",
            "at-return",
            "at-invoke",
        ),
        (
            format!(r#"(prim-call-with-input-file "{input}" (lambda (p) (grab 'v)))"#),
            "v",
            "again",
            "again",
        ),
        (
            format!(r#"(prim-call-with-output-file "{output}" (lambda (p) (grab 'v)))"#),
            "v",
            "again",
            "again",
        ),
    ];

    for (body, first, vm_again, tw_again) in &rows {
        // In non-tail position the region holds a frame of the prompt's body
        // as well as the callback's.
        for (position, place, wrap) in [
            ("tail", "BODY", "VALUE"),
            ("non-tail", "(list 'x BODY)", "(x VALUE)"),
        ] {
            let program = format!(
                "{PRELUDE} \
                 (define first (call-with-continuation-prompt (lambda () {}) t \
                                 (lambda (v . _) (list 'handled v)))) \
                 (define again (guard (e ((refusal e) => values)) \
                                 (call-with-continuation-prompt (lambda () (kk 'again)) t \
                                   (lambda (v . _) (list 'handled v))))) \
                 (list first again)",
                place.replace("BODY", body)
            );
            let shape = |v: &str| wrap.replace("VALUE", v);
            let again = |v: &str| {
                if v == "at-return" || v == "at-invoke" {
                    v.to_string()
                } else {
                    shape(v)
                }
            };
            assert_eq!(
                common::eval_program_vm(&program),
                format!("({} {})", shape(first), again(vm_again)),
                "VM, {position}: {body}"
            );
            assert_eq!(
                common::eval_program_tree_walker(&program),
                format!("({} {})", shape(first), again(tw_again)),
                "tree-walker, {position}: {body}"
            );
        }
    }
}

/// A full continuation captured in a Rust primitive's callback and resumed
/// once that call of the callback is over (#972). The callback's frame
/// returns into the primitive that called it, and that Rust frame is gone:
/// until 5a.0.9 the value went nowhere and the frame that had called the
/// primitive read a register nothing had written, a panic in a check build
/// and `()` or a stale word in the plain release one. The tree-walker ended the
/// form there with no error (#1517). Both now let the callback's remainder run
/// and raise an error a program can catch where it returns, in the place that
/// called the primitive (`RefuseReturn`, `ContValue::ReturnToRust`), so a
/// `guard` around that call takes it, and one around the invoke does not: the
/// invoke replaced its stack.
///
/// Every way a value reaches the callback's caller is a row: the callback's
/// own `Return`, a tail call of a primitive, of `values`, of a parameter and
/// of `call/cc` (whose continuation delivers to the caller itself), and the
/// stub frame of a value-form `dynamic-wind`, which inherits the callback's
/// destination.
///
/// Another call of a callback that waits at the same depth of the stack makes
/// no difference: see
/// [`a_callback_that_is_over_does_not_answer_for_a_later_call`].
#[test]
fn a_callback_that_returns_after_its_primitive_has_is_refused() {
    const PRELUDE: &str = "(import (scheme base) \
         (rename (only (test from-rust) member) (member prim-member))) \
         (define log '()) \
         (define (note x) (set! log (cons x log))) \
         (define p (make-parameter 7)) \
         (define (refusal? e) \
           (and (error-object? e) \
                (let ((m (error-object-message e)) \
                      (prefix \"a procedure called by a primitive returned\")) \
                  (and (>= (string-length m) (string-length prefix)) \
                       (string=? (substring m 0 (string-length prefix)) prefix)))))";
    // Each body is the comparator's, after it has saved its continuation in
    // `kin` the first time through; `CALL` is how `prim-member` is called.
    let program = |call: &str, comparator: &str| {
        format!(
            "{PRELUDE} \
             (let ((kin #f) (n 0)) \
               (define (save!) (call/cc (lambda (c) (if (not kin) (set! kin c))))) \
               (let ((r (guard (e ((refusal? e) 'refused)) \
                          ({call} (lambda (a b) {comparator}))))) \
                 (note (list 'r r)) \
                 (set! n (+ n 1)) \
                 (if (= n 1) (kin #f)) \
                 (reverse log)))"
        )
    };
    let direct = "prim-member 2 '(1 2 3)";
    let cases = [
        // #972's program: the remainder runs, then its return is refused.
        (
            direct,
            "(save!) (note (list a b)) (= a b)",
            "((2 1) (2 2) (r (2 3)) (2 1) (r refused))",
        ),
        (
            direct,
            "(save!) (car (list (= a b)))",
            "((r (2 3)) (r refused))",
        ),
        (
            direct,
            "(save!) (values (= a b))",
            "((r (2 3)) (r refused))",
        ),
        (direct, "(save!) (p)", "((r (1 2 3)) (r refused))"),
        // The capture in tail position: the continuation's own delivery is
        // the return.
        (
            direct,
            "(call/cc (lambda (c) (if (not kin) (set! kin c)) (= a b)))",
            "((r (2 3)) (r refused))",
        ),
        (
            direct,
            "(dynamic-wind (lambda () #f) (lambda () (save!) (= a b)) (lambda () #f))",
            "((r (2 3)) (r refused))",
        ),
        // A handler the callback installed in tail position closed when its
        // thunk returned: the refusal is not for it.
        (
            direct,
            "(with-exception-handler \
               (lambda (e) (note 'the-callbacks-handler) #f) \
               (lambda () (save!) (= a b)))",
            "((r (2 3)) (r refused))",
        ),
        // Reached through the general call's path rather than
        // `CallPrimitive`'s.
        (
            "(lambda (f) (apply prim-member (list 2 '(1 2 3) f)))",
            "(save!) (= a b)",
            "((r (2 3)) (r refused))",
        ),
    ];
    for (call, comparator, expected) in cases {
        common::assert_program_eval_to(&program(call, comparator), expected);
    }

    // The other two primitives that call back from Rust.
    for (call, expected) in [
        (
            "(prim-assoc 2 '((1 . a) (2 . b)) (lambda (a b) (save!) (= a b)))",
            "((r (2 . b)) (r refused))",
        ),
        (
            "(prim-call-with-port (open-input-string \"x\") (lambda (port) (save!) 'v))",
            "((r v) (r refused))",
        ),
    ] {
        common::assert_program_eval_to(
            &format!(
                "{PRELUDE} \
                 (import (rename (only (test from-rust) assoc) (assoc prim-assoc)) \
                         (rename (only (test from-rust) call-with-port) \
                                 (call-with-port prim-call-with-port))) \
                 (let ((kin #f) (n 0)) \
                   (define (save!) (call/cc (lambda (c) (if (not kin) (set! kin c))))) \
                   (let ((r (guard (e ((refusal? e) 'refused)) {call}))) \
                     (note (list 'r r)) \
                     (set! n (+ n 1)) \
                     (if (= n 1) (kin #f)) \
                     (reverse log)))"
            ),
            expected,
        );
    }
}

/// Which call of a callback a return is for (#1066): the frame it returns into
/// says, a frame that stands for the primitive while the callback runs. It was
/// taken for that of whichever callback waited at the same depth of the stack,
/// and so a call that was over answered for a later one. A return whose call is
/// over is refused, whatever waits. The tree-walker ended the form (#1517), also
/// where a callback further out was still running, the last program's.
///
/// Each program is asked of the Scheme `member` too, which has no such limit:
/// there the first call answers again, as in chibi 0.12 and Gauche 0.9.15
/// (2026-12-29).
#[test]
fn a_callback_that_is_over_does_not_answer_for_a_later_call() {
    const PRELUDE: &str = "(import (scheme base) \
         (rename (only (test from-rust) member) (member prim-member))) \
         (define log '()) \
         (define (note x) (set! log (cons x log))) \
         (define t (make-continuation-prompt-tag 't)) \
         (define (in-prompt thunk name) \
           (call-with-continuation-prompt thunk t (lambda (v) (list name v)))) \
         (define (refused thunk) \
           (call/cc (lambda (out) \
             (with-exception-handler \
               (lambda (e) (out (if (error-object? e) 'refused (list 'raised e)))) \
               thunk))))";
    for (program, scheme, rust) in [
        // #1066's: a later comparison of the same `member`.
        (
            "(let ((kin #f) (again #f)) \
               (refused (lambda () \
                 (prim-member 0 '(1 2 3) \
                   (lambda (a b) \
                     (if (= b 1) (call/cc (lambda (c) (set! kin c)))) \
                     (if (and (= b 2) (not again)) (begin (set! again #t) (kin #f))) \
                     (and again (= b 1)))))))",
            "(1 2 3)",
            "refused",
        ),
        // The same with the capture in tail position: its own delivery is the
        // return.
        (
            "(let ((kin #f) (again #f)) \
               (refused (lambda () \
                 (prim-member 0 '(1 2 3) \
                   (lambda (a b) \
                     (cond ((= b 1) (call/cc (lambda (c) (set! kin c) #f))) \
                           (again #f) \
                           (else (set! again #t) (kin #t))))))))",
            "(1 2 3)",
            "refused",
        ),
        // A comparison of a second `member`, made where the first was. The first
        // one's caller goes on, under the first one's handler.
        (
            "(let ((k #f) (used #f)) \
               (define (body) \
                 (note (refused (lambda () \
                   (prim-member 0 '(1) \
                     (lambda (a b) \
                       (cond ((not k) (call/cc (lambda (c) (set! k c) #f))) \
                             (used #f) \
                             (else (set! used #t) (k #f)))))))) \
                 (note (raise-continuable 'after))) \
               (with-exception-handler (lambda (e) 'first) body) \
               (with-exception-handler (lambda (e) 'second) body) \
               (reverse log))",
            "(#f first #f first #f second)",
            "(#f first refused first #f second)",
        ),
        // The same in a prompt each: the abort after it finds the first one's.
        (
            "(let ((k #f) (used #f)) \
               (define (body) \
                 (note (refused (lambda () \
                   (prim-member 0 '(1) \
                     (lambda (a b) \
                       (cond ((not k) \
                              (in-prompt (lambda () (call/cc (lambda (c) (set! k c) #f))) \
                                         'finished)) \
                             (else (set! used #t) (k #f)))))))) \
                 (if used (abort-current-continuation t 'after))) \
               (list (in-prompt (lambda () (body) (in-prompt body 'second) 'not-aborted) \
                                'around) \
                     (reverse log)))",
            "((around after) (#f #f))",
            "((around after) (#f refused))",
        ),
        // A callback inside a callback: the inner one's second comparison brings
        // back the first, and the refusal is raised in the outer callback, which
        // is still running.
        (
            "(let ((kin #f) (again #f)) \
               (prim-member 'x '(1 2) \
                 (lambda (x y) \
                   (note (list y \
                     (refused (lambda () \
                       (prim-member 0 '(1 2) \
                         (lambda (a b) \
                           (cond ((= b 1) (call/cc (lambda (c) (set! kin c) #f))) \
                                 (again #f) \
                                 (else (set! again #t) (kin #f))))))))) \
                   #f)) \
               (reverse log))",
            "((1 #f) (2 #f))",
            "((1 refused) (2 #f))",
        ),
    ] {
        let of_primitive = format!("{PRELUDE} {program}");
        common::assert_program_eval_to(&of_primitive, rust);
        let of_scheme = of_primitive.replace("(test from-rust)", "(scheme base)");
        common::assert_program_eval_to(&of_scheme, scheme);
    }
}

/// The refusal of a late return is an error where no handler is installed too
/// (#1214). A comparison of a second `member`, on a deeper stack, brings back one
/// of the first: the error was lost with the second one's stack, and the first
/// one's caller read a register that nothing had written, `(one (a b))`. On the
/// tree-walker it was no error at all, and the program went on with its next
/// form (#1517).
#[test]
fn a_late_return_that_nothing_handles_ends_the_form() {
    const PROGRAM: &str = "(import (scheme base) \
         (rename (only (test from-rust) member) (member prim-member))) \
         (define k #f) \
         (define log '()) \
         (define (search turn same?) \
           (let ((found (prim-member 0 '(a b) same?))) (list turn found))) \
         (define (main) \
           (let ((first (search 'one (lambda (x y) (call/cc (lambda (c) (set! k c) #f)))))) \
             (set! log (cons first log)) \
             (if k \
                 (let ((c k)) \
                   (set! k #f) \
                   (set! log (cons (search 'two (lambda (x y) (c #t))) log))))))";
    fn ends_the_form<B: patina_runtime::Backend>(interp: patina_interpreter::Interpreter<B>) {
        interp.eval_program(PROGRAM).expect("definitions");
        let error = interp.eval_program("(main)").expect_err("a late return");
        assert!(
            error.to_string().contains("returned after the primitive"),
            "{error}"
        );
        let log = interp.eval_program("log").expect("what ran before");
        assert_eq!(interp.display_tagged(log), "((one #f))");
    }
    ends_the_form(common::vm_interpreter());
    ends_the_form(common::tree_walker_interpreter());
    common::assert_program_eval_to(
        &format!("{PROGRAM} (guard (e (#t (set! log (cons (error-object? e) log)))) (main)) log"),
        "(#t (one #f))",
    );
    let of_scheme = PROGRAM.replace("(test from-rust)", "(scheme base)");
    common::assert_program_eval_to(&format!("{of_scheme} (main) log"), "((one (b)) (one #f))");
}

/// A callback that returns through its own continuation, from the callback of a
/// `member` nested in it, leaves the next nested call its result (#1217): the VM
/// took that call's return for the jump, and the caller read a register that
/// nothing had written.
#[test]
fn a_call_after_a_callback_that_jumped_to_its_own_return_keeps_its_result() {
    const PROGRAM: &str = "(import (scheme base) \
         (rename (only (test from-rust) member) (member prim-member))) \
         (define nested #f) \
         (define answer \
           (prim-member 0 '(1 2) \
             (lambda (a b) \
               (call/cc \
                 (lambda (k) \
                   (if (= b 1) \
                       (begin (prim-member 0 '(x) (lambda (c d) (k #f))) 'never) \
                       (begin \
                         (set! nested (prim-member 'y '(y) (lambda (c d) (eq? c d)))) \
                         #f))))))) \
         (list nested answer)";
    common::assert_program_eval_to(PROGRAM, "((y) #f)");
    let of_scheme = PROGRAM.replace("(test from-rust)", "(scheme base)");
    common::assert_program_eval_to(&of_scheme, "((y) #f)");
}

/// No primitive that a program can import calls a comparator or a port's
/// procedure from Rust (#1503): the internal `member` and `assoc` take none, and
/// there is no internal `call-with-port`. `(scheme base)`'s three are Scheme.
#[test]
fn the_internal_libraries_call_no_procedure_from_rust() {
    for call in ["(member 1 '(1) =)", "(assoc 1 '((1 . a)) =)"] {
        let program = format!("(import (only (patina internal lists) member assoc)) {call}");
        let vm = common::vm_interpreter().eval_program(&program).map(|_| ());
        let tw = common::tree_walker_interpreter()
            .eval_program(&program)
            .map(|_| ());
        for error in [
            vm.expect_err("the VM").to_string(),
            tw.expect_err("the tree-walker").to_string(),
        ] {
            assert!(error.contains("expects exactly 2 arguments"), "{error}");
        }
    }
    common::assert_program_eval_error("(import (only (patina internal io) call-with-port))");
}

/// An abort out of a callback to a prompt whose whole body is the primitive that
/// called it (#1211). The primitive has no frame, so its callback runs at the
/// prompt's own depth, where the abort lands, and the landing was taken for the
/// callback's return: the primitive went on with what the prompt's handler
/// answered.
///
/// The prompt is outside the primitive's call, and an abort to one opened inside
/// it stays there, both programs' last rows. All of them answer as they do over
/// the Scheme `member`.
#[test]
fn an_abort_to_the_prompt_around_a_primitive_leaves_the_primitive() {
    const PRELUDE: &str = "(import (scheme base) \
         (rename (only (test from-rust) member) (member prim-member))) \
         (define t (make-continuation-prompt-tag 't)) \
         (define (abort x) (abort-current-continuation t x))";
    for (program, expected) in [
        (
            "(list (call-with-continuation-prompt \
                     prim-member t (lambda (x) (list 'aborted x)) \
                     0 '(1 2) (lambda (a b) (abort b))))",
            "((aborted 1))",
        ),
        // The handler's `#f` is not the comparator's.
        (
            "(list (call-with-continuation-prompt \
                     prim-member t (lambda (x) #f) 0 '(1 2) (lambda (a b) (abort b))))",
            "(#f)",
        ),
        // An extent to leave on the way, whose `after` thunk travels.
        (
            "(let ((log '())) \
               (list (call-with-continuation-prompt \
                       prim-member t (lambda (x) (list 'aborted x)) 0 '(1 2) \
                       (lambda (a b) \
                         (dynamic-wind (lambda () #f) (lambda () (abort b)) \
                                       (lambda () (set! log (cons 'left log)))))) \
                     log))",
            "((aborted 1) (left))",
        ),
        // The default handler, which calls the thunk the abort carries.
        (
            "(list (call-with-continuation-prompt \
                     prim-member (default-continuation-prompt-tag) #f 0 '(1 2) \
                     (lambda (a b) \
                       (abort-current-continuation (default-continuation-prompt-tag) \
                                                   (lambda () (list 'thunk b))))))",
            "((thunk 1))",
        ),
        // The primitive in tail position of the prompt's body.
        (
            "(list (call-with-continuation-prompt \
                     (lambda () (prim-member 0 '(1 2) (lambda (a b) (abort b)))) \
                     t (lambda (x) (list 'aborted x))))",
            "((aborted 1))",
        ),
        // Inside a callback of another, which goes on: the prompt is opened by
        // `call-with-continuation-prompt` as the callback itself, so that no loop
        // runs yet where the abort lands.
        (
            "(list (prim-member call-with-continuation-prompt \
                     (list (list prim-member t (lambda (x) (eqv? x 9)) \
                                 0 '(1 2) (lambda (a b) (abort b))) \
                           (list prim-member t (lambda (x) (eqv? x 1)) \
                                 0 '(1 2) (lambda (a b) (abort b))) \
                           'end) \
                     (lambda (f arguments) \
                       (if (pair? arguments) (apply f arguments) 'other))))",
            "found",
        ),
        (
            "(list (prim-member call-with-continuation-prompt \
                     (list (list prim-member t (lambda (x) (eqv? x 9)) \
                                 0 '(1 2) (lambda (a b) (abort b))) \
                           (list prim-member t (lambda (x) (eqv? x 1)) \
                                 0 '(1 2) (lambda (a b) (abort b)))) \
                     apply))",
            "found",
        ),
        // A prompt of the callback's own: the primitive goes on.
        (
            "(list (call-with-continuation-prompt \
                     prim-member t (lambda (x) (list 'aborted x)) 2 '(1 2 3) \
                     (lambda (a b) \
                       (call-with-continuation-prompt (lambda () (abort (= a b))) \
                                                      t (lambda (x) x)))))",
            "((2 3))",
        ),
    ] {
        // Where a comparison answers at its second element, the rest of the list
        // is long: how many are left says which.
        let program = if expected == "found" {
            format!("(map (lambda (r) (and r (length r))) {program})")
        } else {
            program.to_string()
        };
        let of_primitive = format!("{PRELUDE} {program}");
        let of_scheme = of_primitive.replace("(test from-rust)", "(scheme base)");
        let expected = match expected {
            "found" => common::eval_program_tree_walker(&of_scheme),
            answer => answer.to_string(),
        };
        for (what, answer) in [
            ("the primitive", common::eval_program_vm(&of_primitive)),
            (
                "the primitive, tree-walker",
                common::eval_program_tree_walker(&of_primitive),
            ),
            ("the Scheme `member`", common::eval_program_vm(&of_scheme)),
            (
                "the Scheme `member`, tree-walker",
                common::eval_program_tree_walker(&of_scheme),
            ),
        ] {
            assert_eq!(answer, expected, "{what}: {program}");
        }
    }
}

/// A callback that is `call-with-continuation-prompt` or
/// `with-exception-handler` itself (#1272): what it installs is over with the
/// callback. It stayed, since the loop that closes a callback's prompts had
/// counted them after the callback was called, and the next abort landed in it.
/// So did one brought along by a composable continuation that is the callback.
#[test]
fn what_a_callback_installs_by_being_a_control_primitive_ends_with_it() {
    const PRELUDE: &str = "(import (scheme base) \
         (rename (only (test from-rust) member) (member prim-member))) \
         (define t (make-continuation-prompt-tag 't)) \
         (define u (make-continuation-prompt-tag 'u)) \
         (define (in-prompt thunk) \
           (call-with-continuation-prompt thunk t (lambda (v) (list 'outer v))))";
    for (program, expected) in [
        (
            "(in-prompt (lambda () \
               (prim-member (lambda () #t) (list t) call-with-continuation-prompt) \
               (list 'inner (abort-current-continuation t 'late))))",
            "(outer late)",
        ),
        // The body leaves through its own continuation.
        (
            "(in-prompt (lambda () \
               (prim-member (lambda () (call/cc (lambda (k) (k #t)))) (list t) \
                            call-with-continuation-prompt) \
               (list 'inner (abort-current-continuation t 'late))))",
            "(outer late)",
        ),
        // The body is a primitive, which answers with no loop run.
        (
            "(in-prompt (lambda () \
               (prim-member list (list t) call-with-continuation-prompt) \
               (list 'inner (abort-current-continuation t 'late))))",
            "(outer late)",
        ),
        (
            "(with-exception-handler (lambda (e) (list 'outer e)) \
               (lambda () \
                 (prim-member (lambda (e) (list 'inner e)) (list (lambda () #t)) \
                              with-exception-handler) \
                 (list (raise-continuable 'late))))",
            "((outer late))",
        ),
        (
            "(let ((k (call-with-continuation-prompt \
                        (lambda () \
                          (call-with-continuation-prompt \
                            (lambda () (call/comp (lambda (k) k) u)) \
                            t (lambda (v) (list 'brought v)))) \
                        u))) \
               (in-prompt (lambda () \
                 (prim-member 'x (list 'y) (lambda (a b) (k #t))) \
                 (prim-member k (list #t) (lambda (k v) (k v))) \
                 (prim-member #t (list k) (lambda (v k) (k v))) \
                 (list 'inner (abort-current-continuation t 'late)))))",
            "(outer late)",
        ),
        // The body fails, a primitive called with no argument. The error is
        // raised inside the prompt, as in a body that is a closure, and an abort
        // there from its handler answers the comparison, which goes on. The VM
        // raised it where `member` was called, with the prompt still open: this
        // fix, at first, panicked there.
        (
            "(in-prompt (lambda () \
               (with-exception-handler \
                 (lambda (e) (abort-current-continuation t (lambda () #f))) \
                 (lambda () \
                   (list (prim-member car (list t t) call-with-continuation-prompt) \
                         (abort-current-continuation t 'late))))))",
            "(outer late)",
        ),
        (
            "(in-prompt (lambda () \
               (with-exception-handler \
                 (lambda (e) (abort-current-continuation t (lambda () 'found))) \
                 (lambda () \
                   (list 'inner (pair? (prim-member car (list t) \
                                                    call-with-continuation-prompt)))))))",
            "(inner #t)",
        ),
        // The handler leaves the callback, and its prompt.
        (
            "(in-prompt (lambda () \
               (guard (e (#t (list 'inner (abort-current-continuation t 'failed)))) \
                 (list (prim-member car (list t) call-with-continuation-prompt)))))",
            "(outer failed)",
        ),
        // Through `apply`, and a primitive that calls back between the two.
        (
            "(in-prompt (lambda () \
               (with-exception-handler \
                 (lambda (e) (abort-current-continuation t (lambda () 'found))) \
                 (lambda () \
                   (list 'inner (pair? (prim-member call-with-continuation-prompt \
                                         (list (list prim-member t #f 1 '(1 2) car)) \
                                         apply)))))))",
            "(inner #t)",
        ),
    ] {
        let program = format!("{PRELUDE} {program}")
            .replace("call/comp", "call-with-composable-continuation");
        for (backend, answer) in [
            ("VM", common::eval_program_vm(&program)),
            ("tree-walker", common::eval_program_tree_walker(&program)),
        ] {
            assert_eq!(answer, expected, "{backend}: {program}");
        }
    }
}

/// The refusal where the finished call is resumed from *inside another callback*
/// (#922's review). The resumed stack can be smaller than that callback's, of its
/// size or larger, which is a matter of registers, so the second call is made
/// from procedures of many numbers of parameters, and the first one under 0 to 4
/// handlers. None of it is to matter. Where the resumed stack was the smaller,
/// from 24 parameters, the refusal was raised in the loop of the callback that
/// was being left, and its own frame stayed; where the two were of one size, the
/// return was taken for the second call's answer (#1066). After the refusal a
/// raise finds the outermost handler.
#[test]
fn a_refusal_met_inside_another_callback_leaves_no_handler() {
    // `member` of `body`, whose caller catches a refusal, or a caller further
    // out, past handlers that return from it.
    let caught_there = |call: &str| format!("(guard (e ((error-object? e) 'refused)) {call})");
    let program = |handlers: usize, parameters: usize, comparator: &str, near: bool| {
        let first = (0..handlers).fold("(body)".to_string(), |call, i| {
            format!("(with-exception-handler (lambda (e) 'stale-{i}) (lambda () {call}))")
        });
        let names: String = (0..parameters).map(|i| format!(" v{i}")).collect();
        let arguments: String = (0..parameters).map(|i| format!(" {i}")).collect();
        let member = format!("(prim-member 1 '(1) (lambda (a b) {comparator}))");
        let calls = format!("(begin {first} (second{arguments}) 'both)");
        let (member, calls) = if near {
            (caught_there(&member), calls)
        } else {
            (member, caught_there(&calls))
        };
        format!(
            "(import (scheme base) \
                (rename (only (test from-rust) member) (member prim-member))) \
             (let ((k #f) (used #f) (log '())) \
               (define (note x) (set! log (cons x log))) \
               (define (capture) \
                 (call/cc (lambda (c) \
                   (cond ((not k) (set! k c)) ((not used) (set! used #t) (k #f))) \
                   #t))) \
               (define (body) (note {member}) #t) \
               (define (second{names}) (car (list (body){names}))) \
               (with-exception-handler (lambda (e) (list 'outermost e)) \
                 (lambda () \
                   (let ((r {calls})) \
                     (list r (reverse log) (raise-continuable 'x))))))"
        )
    };
    let comparators = [
        "(capture)",
        "(let ((x (capture))) (car (list x)))",
        // The second call resumes the first one from a callback inside its own,
        // so that the refusal passes the loop of one callback more.
        "(if k (pair? (prim-member 1 '(1) (lambda (c d) (capture)))) (capture))",
    ];
    for comparator in comparators {
        // Refused near by, the second call is made again.
        for (near, parameters, refused) in [
            (true, 0..24, "(both ((1) refused (1)) (outermost x))"),
            (false, 24..32, "(refused ((1)) (outermost x))"),
        ] {
            for (handlers, parameters) in
                (0..5).flat_map(|h| parameters.clone().map(move |p| (h, p)))
            {
                let program = program(handlers, parameters, comparator, near);
                assert_eq!(
                    common::eval_program_vm(&program),
                    refused,
                    "{comparator}, {handlers} handlers, {parameters} parameters"
                );
                // It has no registers for the parameters to be a matter of.
                if parameters % 24 == 0 {
                    assert_eq!(
                        common::eval_program_tree_walker(&program),
                        refused,
                        "tree-walker: {comparator}, {handlers} handlers"
                    );
                }
            }
        }
    }
}

/// What the refusal must not take: a continuation used inside the callback
/// it was captured in, whose return the primitive is there to take, and one
/// that re-enters a callback that is over and leaves again before it returns.
/// `guard` does the second when no clause takes a condition (it re-enters its
/// handler to raise the condition again), and so does a capture in an `after`
/// thunk that runs during a jump out of the callback; both are rows of
/// `control/cps-features.scm` too. A refusal at the invoke, 5a.0.9's first
/// form, took both.
#[test]
fn a_continuation_that_never_returns_into_a_finished_callback_still_resumes() {
    const PRELUDE: &str = "(import (scheme base) \
         (rename (only (test from-rust) member) (member prim-member))) \
         (define log '()) \
         (define (note x) (set! log (cons x log)))";
    let cases = [
        // Captured and invoked in the same call of the callback.
        (
            "(prim-member 2 '(1 2 3) \
               (lambda (a b) \
                 (let ((n 0)) \
                   (let ((k (call/cc (lambda (c) c)))) \
                     (set! n (+ n 1)) \
                     (note (list a b n)) \
                     (if (< n 2) (k k)) \
                     (= a b))))) \
             (reverse log)",
            "((2 1 1) (2 1 2) (2 2 1) (2 2 2))",
        ),
        // A capture in the callback's tail position, whose delivery is the
        // callback's return, invoked beneath a second primitive's callback
        // while the first primitive waits: every comparison answers #f.
        (
            "(prim-member 1 '(1 2) \
               (lambda (a b) \
                 (call/cc (lambda (k) \
                   (prim-member 5 '(5) (lambda (c d) (k #f))) \
                   #t))))",
            "#f",
        ),
        // A callback that is over, re-entered, tail-calls `call/cc` and
        // leaves from its receiver: nothing returned.
        (
            "(let ((kin #f) (n 0)) \
               (let ((r (call/cc (lambda (leave) \
                          (prim-member 2 '(1 2 3) \
                            (lambda (a b) \
                              (call/cc (lambda (c) (if (not kin) (set! kin c)))) \
                              (call/cc (lambda (c) \
                                (if (> n 0) (leave 'left) (= a b)))))))))) \
                 (set! n (+ n 1)) \
                 (if (= n 1) (kin #f)) \
                 (list r n)))",
            "(left 2)",
        ),
        // A declining guard: the condition reaches the outer one.
        (
            "(guard (e ((symbol? e) (list 'outer e))) \
               (guard (e ((string? e) 'inner)) \
                 (prim-member 1 '(1 2) (lambda (a b) (raise 'sym)))))",
            "(outer sym)",
        ),
        // A capture in an after thunk, during a jump out of the callback.
        (
            "(let ((n 0) (saved #f)) \
               (let ((r (call/cc (lambda (out) \
                          (prim-member 1 '(1) \
                            (lambda (a b) \
                              (dynamic-wind \
                                (lambda () #f) \
                                (lambda () (out 'escaped)) \
                                (lambda () (call/cc (lambda (k) (set! saved k))) \
                                           (note 'after))))))))) \
                 (set! n (+ n 1)) \
                 (if (= n 1) (saved 'again)) \
                 (list r n (reverse log))))",
            "(escaped 2 (after after))",
        ),
    ];
    for (body, expected) in cases {
        common::assert_program_eval_to(&format!("{PRELUDE} {body}"), expected);
    }
}

/// `eval` and `load` re-enter the VM the same way a higher-order primitive
/// does, and the first attempt missed them: it detected the escape in
/// `apply_proc` alone, so `load` kept executing the remaining forms of the
/// file after the continuation had been invoked, where chibi stops at the
/// escaping form.
///
/// Both backends since 2026-09-10. The tree-walker used to escape *and then
/// continue*: the nested `eval` run had its own copy of the escape-catching
/// arm and resumed the outer continuation *inside* itself, then returned
/// into the primitive, which ran the lambda on — so `'fell-through` reached
/// the same continuation a second time, and in an SRFI 64 file every row
/// after this one ran twice. A trampoline now resumes only the continuations
/// whose chain ends in it; this one's ends in the outer run, so the escape
/// unwinds through `eval`. Rust rather than a suite row because Gauche's
/// `interaction-environment` does not see a script's top-level definitions.
#[test]
fn test_escaping_out_of_eval() {
    assert_program_eval_to(
        r#"(import (scheme base) (scheme eval) (scheme repl))
           (define kk #f)
           (define trace '())
           (define r (call/cc (lambda (k)
                       (set! kk k)
                       (eval '(kk 'from-eval) (interaction-environment))
                       (set! trace (cons 'ran-on trace))
                       'fell-through)))
           (list r (reverse trace))"#,
        "(from-eval ())",
    );
}

/// A continuation captured by one form of a loaded file and invoked from a
/// later form of the same file. `load` evaluates each form on its own
/// nested run; the earlier run has returned by the time `k` is invoked, and
/// what every implementation does is resume the rest of that form and then
/// carry on with the form *after the invoking one* — `r` is 11, the `if`
/// does not run again, `n` stays 1. The first cut of the trampoline fix
/// refused a continuation whose run had returned, and the review measured
/// this program failing where `main`, the VM, chibi and Gauche all agree.
/// Rust because it needs a file on disk.
#[test]
fn test_load_reenters_a_continuation_captured_by_an_earlier_form() {
    let dir = TempDir::new().expect("temp dir");
    let loaded = scratch_path(&dir, "loaded.scm");
    std::fs::write(
        &loaded,
        "(define k #f) (define n 0)\n\
         (define r (+ 1 (call/cc (lambda (c) (set! k c) 1))))\n\
         (set! n (+ n 1))\n\
         (if (< n 3) (k 10))\n\
         (define loaded-result (list r n))\n",
    )
    .expect("loaded file");
    assert_program_eval_to(
        &format!(
            r#"(import (scheme base) (scheme load))
               (load "{loaded}")
               loaded-result"#
        ),
        "(11 1)",
    );
}

/// What the port procedures do with their port when the callback escapes —
/// Scheme since #471, primitives when this was written.
/// R7RS 6.13.1: `call-with-port` closes the port "if `proc` returns" — and
/// only then, because a `guard` clause runs after that escape and is entitled
/// to read what the callback wrote, or to decide the port is still its own.
/// Until 2026-09-01 all three closed on every exit. Closing on the normal
/// return is the other half, so it is checked in the same program.
#[test]
fn test_an_escape_out_of_a_port_callback_leaves_the_port_open() {
    let dir = TempDir::new().expect("temp dir");
    let input = scratch_path(&dir, "in.txt");
    std::fs::write(&input, "seed\n").expect("seed file");
    let output = scratch_path(&dir, "out.txt");

    assert_program_eval_to(
        r#"(import (scheme base))
           (define out #f)
           (list
             (guard (e (#t (get-output-string out)))
               (call-with-port (open-output-string)
                 (lambda (p) (set! out p) (write-string "inside" p) (raise 'x))))
             (call-with-port (open-output-string)
               (lambda (p) (set! out p) 'returned))
             (output-port-open? out))"#,
        "(\"inside\" returned #f)",
    );
    // The condition is in the answer too: until 2026-09-10 the tree-walker
    // delivered a raise inside a primitive's callback to the outer `guard`
    // as an "unhandled exception" error object rather than as `'x`, and this
    // test left it out so as not to test that defect instead of its own
    // subject.
    assert_program_eval_to(
        &format!(
            r#"(import (scheme base) (scheme file))
               (define seen #f)
               (list
                 (guard (e (#t (list e (read-char seen))))
                   (call-with-input-file "{input}"
                     (lambda (p) (set! seen p) (raise 'x))))
                 (input-port-open? (call-with-input-file "{input}" (lambda (p) p)))
                 (guard (e (#t (list e (output-port-open? seen))))
                   (call-with-output-file "{output}"
                     (lambda (p) (set! seen p) (raise 'y))))
                 (output-port-open? (call-with-output-file "{output}" (lambda (p) p))))"#
        ),
        "((x #\\s) #f (y #t) #f)",
    );
}

/// Re-entering, after `call-with-input-file` has returned, a continuation
/// captured inside its procedure: the rest of the call — closing the port and
/// returning the value — runs again (#471). The two file procedures were Rust
/// primitives, which a continuation cannot carry, so the re-entry found
/// nothing to return into and the VM answered a stray internal `#<cell>`;
/// they are `call-with-port` over an opened port now, in Scheme, and answer
/// as chibi and Gauche do. Rust because it needs a file on disk.
#[test]
fn test_reentering_a_file_callback_after_the_call_returned() {
    let dir = TempDir::new().expect("temp dir");
    let input = scratch_path(&dir, "in.txt");
    std::fs::write(&input, "abc").expect("input file");
    let output = scratch_path(&dir, "out.txt");
    assert_program_eval_to(
        &format!(
            r#"(import (scheme base) (scheme file))
               (define (reenter call)
                 (let ((saved #f) (out '()))
                   (let ((r (call (lambda (port)
                                    (+ 100 (call/cc (lambda (c)
                                                      (if (not saved) (set! saved c))
                                                      1)))))))
                     (set! out (cons r out))
                     (if (< (length out) 3) (saved (length out)) (reverse out)))))
               (list (reenter (lambda (proc) (call-with-input-file "{input}" proc)))
                     (reenter (lambda (proc) (call-with-output-file "{output}" proc))))"#
        ),
        "((101 101 102) (101 101 102))",
    );
}

/// Re-entering, after `eval` has returned, a continuation captured inside the
/// code it evaluated: `eval` returns again, with the new value (#477), in and
/// out of tail position. `eval` ran the code on a run of its own from Rust,
/// which a continuation cannot carry: out of tail position the VM answered a
/// stray internal `#<cell>`, and the tree-walker abandoned the form. The
/// machine runs it now (`patina_primitives::Step::Eval`), and both answer as
/// chibi does. Rust rather than a suite row because Gauche's
/// `interaction-environment` does not see a script's top-level definitions.
#[test]
fn test_reentering_eval_after_it_returned() {
    assert_program_eval_to(
        r#"(import (scheme base) (scheme eval) (scheme repl))
           (define %kk #f)
           (define (non-tail)
             (let ((out '()))
               (let ((r (eval '(+ 100 (call/cc (lambda (c) (set! %kk c) 1)))
                              (interaction-environment))))
                 (set! out (cons r out))
                 (if (< (length out) 3) (%kk (length out)) (reverse out)))))
           (define (ev)
             (eval '(+ 100 (call/cc (lambda (c) (set! %kk c) 1))) (interaction-environment)))
           (define (tail)
             (let ((out '()))
               (let ((r (ev)))
                 (set! out (cons r out))
                 (if (< (length out) 3) (%kk (length out)) (reverse out)))))
           (list (non-tail) (tail))"#,
        "((101 101 102) (101 101 102))",
    );
}

/// Re-entering, after `load` has returned, a continuation captured by a form
/// of the loaded file: the rest of that form runs again, `load` carries on
/// from where its file stands — at the end — and returns again (#477), as
/// chibi's does. The tree-walker abandoned the form, `load` running each form
/// on a run of its own. Rust because it needs a file on disk, and because
/// Gauche loads into a module that does not see the script's definitions.
#[test]
fn test_reentering_a_loaded_form_after_load_returned() {
    let dir = TempDir::new().expect("temp dir");
    let loaded = scratch_path(&dir, "loaded.scm");
    std::fs::write(
        &loaded,
        "(define lr (+ 100 (call/cc (lambda (c) (set! kk c) 1))))\n",
    )
    .expect("loaded file");
    assert_program_eval_to(
        &format!(
            r#"(import (scheme base) (scheme load))
               (define kk #f)
               (define (main)
                 (let ((out '()))
                   (let ((r (begin (load "{loaded}") lr)))
                     (set! out (cons r out))
                     (if (< (length out) 3) (kk (length out)) (reverse out)))))
               (main)"#
        ),
        "(101 101 102)",
    );
}

/// Re-entering, after the load, a continuation captured by a library's body
/// form: the rest of the form reads, assigns and defines the library's
/// bindings, as it did during the load (#779). The VM ran the restored frame
/// against its globals as they were then: the program's after a load, and a
/// second library's while that one, loaded by an `import`, re-entered it
/// (through `environment` the program's again, since the continuation leaves
/// that load before the frame runs). So a library binding the program does
/// not import was unbound, a name the program also binds read and wrote the
/// program's binding, and the `define` defined in the program. A body form's
/// unit is linked in the library's environment now, and its frame reads,
/// assigns and defines through the unit's table wherever it resumes, as
/// `eval`'s code does (#836).
///
/// The form re-entered, `v`'s definition, is the body's last, so that what
/// the rest of the body does after it (#779's part 2) cannot move these
/// answers; for the same reason the second library is imported by a form of
/// its own, which a re-entry that carried the rest of the first `import` form
/// would not load again. The form reads, assigns and defines in its own frame:
/// code in a closure it made had the library's globals already. Each route runs with and without program bindings of `hidden` and
/// `v`: a top-level `import`, `environment`, an `eval`'d `import`, a
/// `define-library` in the program, and a second library's body re-entering
/// it during its own load, by a top-level `import` and by `environment`. A
/// load through `environment` or `eval` is a form of its own, whose value
/// nothing reads: on the VM it returns a second time (#981), which these
/// programs do not look at.
///
/// Measured 2026-11-01 with chibi 0.12.0 and Gauche 0.9.15, each program
/// writing what it answers here. chibi answers so on every route but the
/// `define-library` in the program, which it takes in no script. Gauche
/// answers so for the `define-library` in the program. Elsewhere it
/// exits 70 with no message after the re-entry, refuses the second library's
/// ("attempt to return from a ghost continuation"), or finds `k` unbound in
/// its `interaction-environment` after the `eval`'d `import`; a write from
/// inside the re-entered form shows it reading and assigning the library's
/// `hidden`. Rust because it needs libraries on disk, and neither oracle runs
/// every route.
#[test]
fn test_reentering_a_library_body_form_after_the_load() {
    const BODY: &str = "(define hidden 0)
        (define k #f)
        (define (state) (list hidden v))
        (define v (begin (set! hidden (+ 1 (call/cc (lambda (c) (set! k c) 0))))
                         (* 2 hidden)))";
    let root = TempDir::new().expect("temp dir");
    let dir = root.path().join("reenter779");
    std::fs::create_dir_all(&dir).expect("library dir");
    std::fs::write(
        dir.join("body.sld"),
        format!(
            "(define-library (reenter779 body) (import (scheme base)) (export k state)
               (begin {BODY}))"
        ),
    )
    .expect("library file");
    std::fs::write(
        dir.join("callk.sld"),
        "(define-library (reenter779 callk) (import (scheme base) (reenter779 body))
           (export)
           (begin (define hidden 'callk) (define v 'callk) (k 10)))",
    )
    .expect("library file");

    // What the program reads of its own bindings once the form has been
    // re-entered.
    const READ: &str = "(guard (e (#t 'unbound)) hidden) (guard (e (#t 'unbound)) v)";
    for (own, seen) in [
        ("(define hidden 100) (define v 'program)", "100 program"),
        ("", "unbound unbound"),
    ] {
        let reentered = format!("(1 (11 22) {seen})");
        let routes = [
            // A top-level `import`.
            (
                format!(
                    "(import (scheme base) (reenter779 body))
                     {own}
                     (define n 0)
                     (set! n (+ n 1))
                     (if (< n 3) (k 10))
                     (list n (state) {READ})"
                ),
                reentered.clone(),
            ),
            // `environment`.
            (
                format!(
                    "(import (scheme base) (scheme eval))
                     {own}
                     (define n 0)
                     (environment '(reenter779 body))
                     (set! n (+ n 1))
                     (if (< n 3) ((eval 'k (environment '(reenter779 body))) 10))
                     (list n ((eval 'state (environment '(reenter779 body)))) {READ})"
                ),
                reentered.clone(),
            ),
            // An `eval`'d `import`.
            (
                format!(
                    "(import (scheme base) (scheme eval) (scheme repl))
                     {own}
                     (define n 0)
                     (eval '(import (reenter779 body)) (interaction-environment))
                     (set! n (+ n 1))
                     (if (< n 3) ((eval 'k (interaction-environment)) 10))
                     (list n ((eval 'state (interaction-environment))) {READ})"
                ),
                reentered.clone(),
            ),
            // A `define-library` in the program.
            (
                format!(
                    "(define-library (reenter779 inline) (import (scheme base)) (export k state)
                       (begin {BODY}))
                     (import (scheme base) (reenter779 inline))
                     {own}
                     (define n 0)
                     (set! n (+ n 1))
                     (if (< n 3) (k 10))
                     (list n (state) {READ})"
                ),
                reentered.clone(),
            ),
            // A second library's body, loaded by a top-level `import`.
            (
                format!(
                    "(import (scheme base) (reenter779 body))
                     (import (reenter779 callk))
                     {own}
                     (list (state) {READ})"
                ),
                format!("((11 22) {seen})"),
            ),
            // A second library's body, loaded by `environment`.
            (
                format!(
                    "(import (scheme base) (scheme eval) (reenter779 body))
                     {own}
                     (define n 0)
                     (set! n (+ n 1))
                     (if (< n 3) (environment '(reenter779 callk)))
                     (list n (state) {READ})"
                ),
                reentered,
            ),
        ];
        for (program, expected) in routes {
            assert_library_program(root.path(), &program, &expected);
        }
    }
}

/// #779's part 2 as it stands, pinned until its own PR changes it: a
/// continuation captured in the body of a library `environment` loaded,
/// re-entered after the load from outside the extents around the call. The
/// rest of the body does not run on either backend, so the library's last
/// form counts one run. On the VM, `environment` returns a second time and
/// its caller's extents are re-entered and left; on the tree-walker the
/// re-entered form ends the form that re-entered it, and the extents it
/// re-entered are never left, so the parameter keeps its inner value. chibi
/// runs the rest of the body and returns from `environment` again, leaving
/// the extents (#779's table, measured 2026-10-23). What `environment`
/// returns the second time is the next test's.
///
/// Since #947 the VM loads from a stub frame's `LoadLibraryAtCall` rather
/// than from Rust beneath the primitive, and the re-entered form returns into
/// that frame; the tree-walker's load runs at the top of its trampoline. Rust
/// because it needs a library on disk.
#[test]
fn reentering_an_environment_loaded_body_keeps_779_part_2_s_answers() {
    use patina_interpreter::Interpreter;
    use patina_runtime::Backend;

    fn run<B: Backend>(interpreter: &Interpreter<B>, program: &str) -> String {
        let value = interpreter
            .eval_program(program)
            .unwrap_or_else(|e| panic!("{program}: {e}"));
        interpreter.display_tagged(value)
    }

    let root = TempDir::new().expect("temp dir");
    let dir = root.path().join("reenter947");
    std::fs::create_dir_all(&dir).expect("library dir");
    std::fs::write(
        dir.join("rest.sld"),
        "(define-library (reenter947 rest) (import (scheme base)) (export k runs)
           (begin
             (define hidden 0)
             (define k #f)
             (define count 0)
             (define (runs) count)
             (let ((v (call/cc (lambda (c) (set! k c) 0))))
               (set! hidden (+ 1 v)))
             (set! count (+ count 1))))",
    )
    .expect("library file");
    let program = "(import (scheme base) (scheme eval))
        (define log '())
        (define (note x) (set! log (cons x log)))
        (define p (make-parameter 'outside))
        (define n 0)
        (dynamic-wind (lambda () (note 'in))
                      (lambda ()
                        (parameterize ((p 'inside))
                          (environment '(reenter947 rest))
                          (note 'returned)))
                      (lambda () (note 'out)))
        (set! n (+ n 1))
        (if (< n 3) ((eval 'k (environment '(reenter947 rest))) 10))
        (list n (reverse log) (p) ((eval 'runs (environment '(reenter947 rest)))))";

    let vm = common::vm_interpreter();
    vm.backend()
        .add_library_search_path(root.path().to_path_buf());
    assert_eq!(
        run(&vm, program),
        "(1 (in returned out in returned out) outside 1)",
        "VM"
    );
    let tw = common::tree_walker_interpreter();
    tw.backend()
        .add_library_search_path(root.path().to_path_buf());
    assert_eq!(
        run(&tw, program),
        "(1 (in returned out in) inside 1)",
        "tree-walker"
    );
}

/// Libraries whose bodies capture a continuation, for the tests of #981:
/// `(re981 box)` keeps the last one (`k!`), hands it over once (`k`), and
/// counts (`n!`); `(re981 b)`'s last form captures one, `(re981 composable)`'s
/// a composable one; `(re981 f)`'s fails after the capture, and `(re981 left)`'s
/// form jumps out of its load to the continuation `out!` was given; and
/// `(re981 v)`'s last form calls the one kept.
fn libraries_that_capture() -> TempDir {
    let root = TempDir::new().expect("temp dir");
    let dir = root.path().join("re981");
    std::fs::create_dir_all(&dir).expect("library dir");
    for (name, export, body) in [
        (
            "box",
            "k! k n! out! out",
            "(define kept #f) (define (k! c) (set! kept c))
             (define (k) (let ((c kept)) (set! kept #f) c))
             (define n 0) (define (n!) (set! n (+ n 1)) n)
             (define o #f) (define (out! c) (set! o c)) (define (out v) (o v))",
        ),
        ("b", "x", "(define x (call/cc (lambda (c) (k! c) 1)))"),
        (
            "composable",
            "x",
            "(define x (call-with-composable-continuation (lambda (c) (k! c) 1)))",
        ),
        (
            "f",
            "x",
            "(define x (call/cc (lambda (c) (k! c) 1))) (error \"the body fails\")",
        ),
        (
            "left",
            "x",
            "(define x (call/cc (lambda (c) (k! c) (out 'left))))",
        ),
        ("v", "y", "(define y 'v) (let ((c (k))) (if c (c 5)))"),
    ] {
        let imports = if name == "box" { "" } else { "(re981 box)" };
        std::fs::write(
            dir.join(format!("{name}.sld")),
            format!(
                "(define-library (re981 {name}) (import (scheme base) {imports}) (export {export})
                   (begin {body}))"
            ),
        )
        .expect("library file");
    }
    root
}

/// What the programs of #981's tests start with: `note` keeps what the
/// program answers, in order, and `again` calls the continuation a body
/// captured, once.
const RE981: &str = "(import (scheme base) (scheme eval) (scheme repl) (scheme load) (re981 box))
    (define notes '())
    (define (note x) (set! notes (cons x notes)))
    (define (again v) (let ((c (k))) (if c (c v))))
    (define here (interaction-environment))";

/// A continuation captured in the body of a library `environment` loads,
/// re-entered once `environment` has returned: `environment` returns again,
/// with the same environment, and the program carries on from there (#981).
///
/// Until then the VM wrote the re-entered form's value into register 0 of
/// the frame that called `environment`, a variable of the caller's, and the
/// call's own answer was never written: the program read a word nothing had
/// put there, unspecified since #1410. chibi 0.12.0 answers as the VM does,
/// measured 2026-12-28, and runs the rest of the library's body besides (#779),
/// which these libraries have none of. The tree-walker ends the form that
/// re-entered it, so nothing is noted a second time (#779). Rust because it
/// needs libraries on disk, and neither oracle answers for the tree-walker.
#[test]
fn environment_returns_again_when_a_body_it_loaded_is_reentered() {
    let root = libraries_that_capture();
    let rows = [
        (
            "a definition",
            "(define e (environment '(re981 b) '(scheme base)))
             (note 'after)
             (again '(once more))
             (note (eval 'x e))",
            // `after` is a form of its own, which nothing runs again.
            "(after (once more))",
            "(after (once more))",
        ),
        (
            "an internal definition, a cell in the caller's register 0",
            "(define (p)
               (define e (environment '(re981 b)))
               (note (eval 'x e))
               (again 5)
               (set! e (list 'then (eval 'x e)))
               e)
             (note (p))",
            "(1 5 (then 5))",
            "(1)",
        ),
        (
            "a tail call",
            "(define (p a) (environment '(re981 b)))
             (define (q) (let ((e (p 1))) (note (eval 'x e)) (again 5)))
             (q)",
            "(1 5)",
            "(1)",
        ),
        (
            "libraries after it, and the caller's variables",
            "(define (p a)
               (let* ((b (list a))
                      (e (environment '(re981 b) '(prefix (scheme base) s:) '(only (re981 box) n!)))
                      (c (vector b)))
                 (note (list a b c (eval '(s:list x (n!)) e)))
                 (again 5)))
             (p 'mine)",
            "((mine (mine) #((mine)) (1 1)) (mine (mine) #((mine)) (5 2)))",
            "((mine (mine) #((mine)) (1 1)))",
        ),
        (
            "three times, the environment the same",
            "(define kept #f)
             (define seen '())
             (define (p a)
               (let ((e (environment '(scheme base) '(re981 b))))
                 (if (not kept) (set! kept (k)))
                 (set! seen (cons e seen))
                 (note (eval 'x e))
                 (if (< (length seen) 4) (kept (* 10 (length seen))))
                 (note (list a (map (lambda (s) (eq? s e)) seen)))))
             (p 'mine)",
            "(1 10 20 30 (mine (#t #t #t #t)))",
            "(1)",
        ),
        (
            "a composable continuation",
            "(define (p a) (let ((e (environment '(re981 composable)))) (list a (eval 'x e))))
             (note (call-with-continuation-prompt (lambda () (p 'mine))))
             (note (guard (c (#t 'refused)) (let ((c (k))) (list 'again (c 7) (c 8)))))",
            "((mine 1) (again (mine 7) (mine 8)))",
            // It refuses one captured across a nested trampoline.
            "((mine 1) refused)",
        ),
    ];
    for (what, program, vm, tw) in rows {
        let answers =
            on_both_with_libraries(root.path(), &format!("{RE981} {program} (reverse notes)"));
        assert_eq!(answers, (vm.into(), tw.into()), "{what}: (VM, tree-walker)");
    }
}

/// `scheme-report-environment` returns again too, and goes on to the library
/// after the one whose body was re-entered (#981): its state says which it is
/// waiting for, and is that load's own. That library, `(scheme complex)`, is
/// optional, and fails the first time here, so asking for it again shows.
#[test]
fn scheme_report_environment_returns_again_when_a_body_is_reentered() {
    let root = libraries_that_capture();
    let dir = root.path().join("scheme");
    std::fs::create_dir_all(&dir).expect("library dir");
    std::fs::write(
        dir.join("inexact.sld"),
        "(define-library (scheme inexact) (import (scheme base) (re981 box)) (export sin)
           (begin (define v (call/cc (lambda (c) (k! c) 1))) (define (sin x) v)))",
    )
    .expect("library file");
    std::fs::write(
        dir.join("complex.sld"),
        "(define-library (scheme complex) (import (scheme base) (re981 box)) (export magnitude)
           (begin (if (= (n!) 1) (error \"not yet\")) (define (magnitude z) 'loaded)))",
    )
    .expect("library file");
    let program = format!(
        "{RE981} (import (patina internal r5rs))
         (define (p a)
           (let ((e (scheme-report-environment 5)))
             (note (list a (eval '(+ 1 (sin 0)) e)
                         (guard (c (#t 'failed)) (eval '(magnitude -3) e))))
             (again 5)))
         (p 'mine)
         (reverse notes)"
    );
    let (vm, tw) = on_both_with_libraries(root.path(), &program);
    assert_eq!(vm, "((mine 2 failed) (mine 6 loaded))", "VM");
    assert_eq!(tw, "((mine 2 failed))", "tree-walker");
}

/// The same after an `import` that `eval` or `load` evaluates (#981): the
/// call returns again, into the register its value goes to, or, where it was
/// a tail call, the one the procedure returns. The VM wrote the caller's
/// register 0 there too, and a tail call returned a register nothing had
/// written, which a check build refused with a panic. chibi 0.12.0 answers so
/// (2026-12-28), with what `eval` or `load` had still to evaluate evaluated
/// (#779). `eval` is bound to a variable where the call is to be a tail call:
/// one to the imported name is an instruction with a destination. The last
/// two before the refusal are tail calls the machine's own stubs make.
///
/// A tail call the compiler follows with something else, the call of a
/// rebound `call-with-values`, has no such register, and its return is
/// refused, as a callback's is once its primitive has returned (#972).
#[test]
fn eval_and_load_return_again_when_a_body_they_loaded_is_reentered() {
    let root = libraries_that_capture();
    let file = root.path().join("imports.scm");
    std::fs::write(&file, "(import (re981 b))").expect("a file to load");
    let file = file.display();
    let rows = [
        (
            "eval, a cell in the caller's register 0",
            "(define (p)
               (define e 'none)
               (eval '(import (re981 b)) here)
               (note (list e (eval 'x here)))
               (again 5)
               (set! e 'end)
               e)
             (note (p))"
                .to_string(),
            "((none 1) (none 5) end)",
            "((none 1))",
        ),
        (
            "eval in tail position",
            "(define (p ev a) (if a (ev '(import (re981 b)) here) (note 'the-other-branch)))
             (define (q a) (p eval a) (note (list a (eval 'x here))) (again 5))
             (q 'mine)"
                .to_string(),
            "((mine 1) (mine 5))",
            "((mine 1))",
        ),
        (
            "eval applied in tail position",
            "(define (p ap a) (ap eval (list '(import (re981 b)) here)))
             (define (q a) (p apply a) (note (list a (eval 'x here))) (again 5))
             (q 'mine)"
                .to_string(),
            "((mine 1) (mine 5))",
            "((mine 1))",
        ),
        (
            "load",
            format!(
                "(define (p a) (load \"{file}\" here) (note (list a (eval 'x here))) (again 5))
                 (p 'mine)"
            ),
            "((mine 1) (mine 5))",
            "((mine 1))",
        ),
        (
            "load in tail position",
            format!(
                "(define (p ld a) (if a (ld \"{file}\" here) (note 'the-other-branch)))
                 (define (q a) (p load a) (note (list a (eval 'x here))) (again 5))
                 (q 'mine)"
            ),
            "((mine 1) (mine 5))",
            "((mine 1))",
        ),
        (
            "eval as the consumer of a call-with-values that is a value",
            "(define (p cwv a) (cwv (lambda () (values '(import (re981 b)) here)) eval))
             (define (q a) (p call-with-values a) (note (list a (eval 'x here))) (again 5))
             (q 'mine)"
                .to_string(),
            "((mine 1) (mine 5))",
            "((mine 1))",
        ),
        (
            "eval as a prompt's abort handler",
            "(define tag (default-continuation-prompt-tag))
             (define (p a)
               (call-with-continuation-prompt
                 (lambda () (abort-current-continuation tag '(import (re981 b)) here))
                 tag
                 eval))
             (define (q a) (p a) (note (list a (eval 'x here))) (again 5))
             (q 'mine)"
                .to_string(),
            "((mine 1) (mine 5))",
            "((mine 1))",
        ),
        (
            "eval under call-with-values's name",
            "(define old call-with-values)
             (define (p) (call-with-values '(import (re981 b)) here))
             (define (q)
               (set! call-with-values eval)
               (p)
               (set! call-with-values old)
               (note (eval 'x here))
               (again 5))
             (note (call/cc (lambda (out)
                     (with-exception-handler (lambda (c) (out (error-object? c))) q))))"
                .to_string(),
            "(1 #t)",
            "(1)",
        ),
    ];
    for (what, program, vm, tw) in rows {
        let answers =
            on_both_with_libraries(root.path(), &format!("{RE981} {program} (reverse notes)"));
        assert_eq!(answers, (vm.into(), tw.into()), "{what}: (VM, tree-walker)");
    }
}

/// A continuation captured in the body of a library that never finished
/// loading, because the body failed or because it left the load by a jump:
/// what was left of the body went with the load, so `environment` has no
/// library to import from, and raises an error a program can catch (#981). On
/// the VM it returned an unspecified value. chibi 0.12.0 runs the rest of the
/// body (2026-12-28), which is #779's question; the tree-walker ends the form
/// that re-entered it.
#[test]
fn environment_refuses_to_return_a_library_whose_load_never_finished() {
    let root = libraries_that_capture();
    let refused = "the library (re981 NAME) is not loaded: a continuation captured in its body \
                   was resumed after its load had failed or been left";
    let program = |load: &str| {
        format!(
            "{RE981}
             (define (message c) (error-object-message c))
             (define (p) (guard (c (#t (note (message c)))) (note {load})))
             (p)
             (again 5)
             (note 'end)
             (reverse notes)"
        )
    };

    let (vm, tw) = on_both_with_libraries(root.path(), &program("(environment '(re981 f))"));
    assert!(vm.starts_with("(\"the body fails\" "), "VM: {vm}");
    assert!(vm.contains(&refused.replace("NAME", "f")), "VM: {vm}");
    assert!(vm.ends_with(" end)"), "VM: {vm}");
    assert_eq!(tw, "(\"the body fails\" end)", "tree-walker");

    let load = "(call/cc (lambda (c) (out! c) (environment '(re981 left))))";
    let (vm, tw) = on_both_with_libraries(root.path(), &program(load));
    assert!(vm.starts_with("(left "), "VM: {vm}");
    assert!(vm.contains(&refused.replace("NAME", "left")), "VM: {vm}");
    assert!(vm.ends_with(" end)"), "VM: {vm}");
    assert_eq!(tw, "(left end)", "tree-walker");
}

/// Code a host's primitive evaluates from Rust (`ApplyContext::eval_expr`)
/// has the primitive's Rust frame to return to, and nobody once that has
/// returned: a continuation captured in it and resumed later is refused where
/// it returns, as a callback's is (#972), and the caller's variables stay as
/// they were. The VM wrote the code's value into the caller's register 0, and
/// went on past the call (#981). The tree-walker ended the form (#1517); and
/// where such code brought back an earlier form, it answered the primitive with
/// that form's value and went on, where the primitive is to be left.
#[test]
fn code_a_host_primitive_evaluates_does_not_return_to_a_primitive_that_has_returned() {
    use patina_core::{Cx, Value};
    use patina_interpreter::{ApplyContext, Arity, EvalError, HostPrimitives, Interpreter, Step};
    use patina_runtime::Backend;

    fn start<'gc>(
        cx: &mut Cx<'gc>,
        ctx: &dyn ApplyContext,
        args: &[Value<'gc>],
    ) -> Result<Step<'gc>, EvalError> {
        let (env, _) = cx
            .get_environment_specifier(args[1])
            .ok_or_else(|| EvalError::TypeError("host-eval: no environment".to_string()))?;
        ctx.eval_expr(args[0].tagged(), &env)?;
        Ok(Step::Done(Value::fixnum(0)))
    }
    fn resume<'gc>(
        _: &mut Cx<'gc>,
        _: &dyn ApplyContext,
        _: Value<'gc>,
        value: Value<'gc>,
    ) -> Result<Step<'gc>, EvalError> {
        Ok(Step::Done(value))
    }

    /// The answers of a few programs, each run as a form or forms of its own
    /// after the ones before.
    fn answers<B: Backend + HostPrimitives>(mut interp: Interpreter<B>) -> Vec<String> {
        interp
            .register_resumable(
                &["host", "re981"],
                "host-eval",
                Arity::Exact(2),
                start,
                resume,
            )
            .expect("a host's primitive");
        let late = format!(
            "{RE981} (import (host re981))
             (define (p a)
               (let ((v (host-eval '(list (call/cc (lambda (c) (k! c) 1))) here)))
                 (note (list a v))
                 (guard (c (#t (note (list a 'inside)))) (again 5))
                 (note a)))
             (guard (c (#t (note (error-object? c)))) (p 'mine))
             (reverse notes)"
        );
        // The bodies of the libraries that the code imports run while the
        // primitive waits too. One that is left to a continuation from outside
        // leaves the primitive; and one brought back while the code runs, or
        // later, has nobody to return to either.
        let imports = [
            "(import (re981 left))",
            "(begin (import (re981 b)) (again 5))",
        ]
        .map(|form| {
            format!(
                "(set! notes '())
                     (guard (c (#t (note (error-object? c))))
                       (note (list 'first (call/cc (lambda (c) (out! c) (host-eval '{form} here)))))
                       (again 5))
                     (note 'end)
                     (reverse notes)"
            )
        });
        let earlier_form = "(set! notes '())
             (define n 0)
             (define r (+ 1 (call/cc (lambda (c) (k! c) 1))))
             (set! n (+ n 1))
             (if (< n 3) (note (list 'answered (host-eval '(again 10) here))))
             (list r n notes)";
        let imports = imports.iter().map(String::as_str);
        [late.as_str()]
            .into_iter()
            .chain(imports)
            .chain([earlier_form])
            .map(|program| {
                let value = interp.eval_program(program).expect("the program");
                interp.display_tagged(value)
            })
            .collect()
    }

    let root = libraries_that_capture();
    let vm = common::vm_interpreter();
    vm.backend()
        .prepend_library_search_path(root.path().to_path_buf());
    let tw = common::tree_walker_interpreter();
    tw.backend()
        .prepend_library_search_path(root.path().to_path_buf());
    let late = "((mine 0) #t)";
    let earlier_form = "(11 1 ())";
    assert_eq!(
        answers(vm),
        [late, "((first left) #t end)", "(#t end)", earlier_form]
    );
    // It still ends the form that re-enters a library's body after the load,
    // whoever asked for the load: #779's question.
    assert_eq!(
        answers(tw),
        [late, "((first left) end)", "(end)", earlier_form]
    );
}

/// Runs `program` on both backends with `root` searched for libraries first,
/// as a script's own directory is, and
/// answers each one's written value, or its error as `error: …`.
fn on_both_with_libraries(root: &std::path::Path, program: &str) -> (String, String) {
    use patina_interpreter::Interpreter;
    use patina_runtime::Backend;

    fn run<B: Backend>(interpreter: &Interpreter<B>, program: &str) -> String {
        match interpreter.eval_program(program) {
            Ok(value) => interpreter.display_tagged(value),
            Err(e) => format!("error: {e}"),
        }
    }

    let vm = common::vm_interpreter();
    vm.backend().prepend_library_search_path(root.to_path_buf());
    let tw = common::tree_walker_interpreter();
    tw.backend().prepend_library_search_path(root.to_path_buf());
    (run(&vm, program), run(&tw, program))
}

/// `environment` imports what its import sets said at the call, whatever a
/// library body loaded meanwhile does to the lists the program gave it: since
/// #947 it keeps the sets still to import as data across the loads, a copy
/// made at the call, as when it parsed every set once, at the start, into
/// Rust. Read from the lists themselves, a body that changed the second set's
/// library name made the call load a library that does not exist, and one
/// that changed the first set's selection imported the wrong name (review of
/// #947).
#[test]
fn environment_imports_the_sets_as_they_were_at_the_call() {
    let root = TempDir::new().expect("temp dir");
    let dir = root.path().join("frozen947");
    std::fs::create_dir_all(&dir).expect("library dir");
    std::fs::write(
        dir.join("box.sld"),
        "(define-library (frozen947 box) (import (scheme base)) (export sets set-sets!)
           (begin (define sets #f) (define (set-sets! s) (set! sets s))))",
    )
    .expect("library file");
    std::fs::write(
        dir.join("mutator.sld"),
        "(define-library (frozen947 mutator) (import (scheme base) (frozen947 box))
           (export y z)
           (begin
             (define y 1)
             (define z 2)
             (set-car! (cdr (cadr sets)) 'nosuch)
             (set-car! (cddr (car sets)) 'z)))",
    )
    .expect("library file");
    std::fs::write(
        dir.join("seven.sld"),
        "(define-library (frozen947 seven) (import (scheme base)) (export seven)
           (begin (define seven 7)))",
    )
    .expect("library file");
    let program = "(import (scheme base) (scheme eval) (frozen947 box))
        (define s1 (list 'only (list 'frozen947 'mutator) 'y))
        (define s2 (list 'frozen947 'seven))
        (set-sets! (list s1 s2))
        (define e (environment s1 s2))
        (list (eval 'y e) (eval 'seven e)
              (guard (c (#t 'no-z)) (eval 'z e)))";
    let (vm, tw) = on_both_with_libraries(root.path(), program);
    assert_eq!(vm, "(1 7 no-z)", "VM");
    assert_eq!(tw, "(1 7 no-z)", "tree-walker");
}

/// `scheme-report-environment` does without `(scheme inexact)` and
/// `(scheme complex)` when they fail to load, a body that raises included,
/// on both backends. A library of the program's searched before the bundled
/// one reaches that. Since #947 the VM loads from a stub frame, and a body
/// that fails leaves its frames above it: they are dropped, and the primitive
/// is resumed in its frame with the failure, where it was raised over them
/// instead, ending the program (review of #947). The program imports
/// `(patina internal r5rs)` rather than `(scheme r5rs)`, which imports both
/// libraries itself.
#[test]
fn scheme_report_environment_does_without_an_optional_library_that_fails() {
    let root = TempDir::new().expect("temp dir");
    let dir = root.path().join("scheme");
    std::fs::create_dir_all(&dir).expect("library dir");
    std::fs::write(
        dir.join("inexact.sld"),
        "(define-library (scheme inexact) (import (scheme base)) (export sin)
           (begin (define (sin x) 'fake) (car '())))",
    )
    .expect("library file");
    let program = "(import (scheme base) (scheme eval) (patina internal r5rs))
        (define (report) (let ((e (scheme-report-environment 5))) (list 'got (eval '(+ 1 2) e))))
        (list (report) (guard (c (#t 'no-sin)) (eval '(sin 0) (scheme-report-environment 5))))";
    let (vm, tw) = on_both_with_libraries(root.path(), program);
    assert_eq!(vm, "((got 3) no-sin)", "VM");
    assert_eq!(tw, "((got 3) no-sin)", "tree-walker");
}

/// A continuation captured in the body of a library one `environment` call
/// loaded, re-entered from the body of a library a later call loads, after
/// the first call has returned. On the VM the restored frames take the place
/// of the later call's stub frame, which since #947 holds the call: that call
/// has been left, and its load delivers nothing, as the first call returns
/// again (#981). So the first definition is made again, with its own
/// environment, and the later one is never made. Until #981 the later call's
/// environment was written into its destination register all the same, at its
/// caller's window, which the first call's caller holds now: the first
/// definition got it, and in the second program the caller's `who` did, whose
/// register the later call had used. The tree-walker makes neither call
/// again. chibi 0.12.0 defines `e2` in the first program, and refuses the
/// second as a circular load (2026-12-28).
#[test]
fn a_load_whose_frame_a_continuation_displaces_delivers_nothing() {
    let root = TempDir::new().expect("temp dir");
    let dir = root.path().join("displaced947");
    std::fs::create_dir_all(&dir).expect("library dir");
    std::fs::write(
        dir.join("box.sld"),
        "(define-library (displaced947 box) (import (scheme base)) (export kbox bump!)
           (begin (define kbox (vector #f)) (define n 0)
                  (define (bump!) (set! n (+ n 1)) n)))",
    )
    .expect("library file");
    std::fs::write(
        dir.join("a.sld"),
        "(define-library (displaced947 a) (import (scheme base) (displaced947 box)) (export av)
           (begin (define av (call/cc (lambda (c) (vector-set! kbox 0 c) 'a0)))))",
    )
    .expect("library file");
    std::fs::write(
        dir.join("b.sld"),
        "(define-library (displaced947 b) (import (scheme base) (displaced947 box)) (export bv)
           (begin (define bv 'b0)
                  (if (< (bump!) 2) ((vector-ref kbox 0) 'from-b))))",
    )
    .expect("library file");
    let program = "(import (scheme base) (scheme eval))
        (define e (environment '(displaced947 a) '(scheme base)))
        (define e2 (environment '(scheme base) '(displaced947 b)))
        (list (guard (c (#t 'no-bv)) (eval 'bv e))
              (guard (c (#t 'no-e2)) (eval 'e2 (interaction-environment))))";
    let (vm, tw) = on_both_with_libraries(root.path(), program);
    assert_eq!(vm, "(no-bv no-e2)", "VM");
    assert_eq!(tw, "(no-bv no-e2)", "tree-walker");

    let root = libraries_that_capture();
    let program = format!(
        "{RE981}
         (define (get name e) (guard (c (#t 'none)) (eval name e)))
         (define (show who a e)
           (note (list who (if (symbol? a) a 'an-environment) (get 'x e) (get 'y e))))
         (define (p a)
           (show 'first a (environment '(re981 b)))
           (show 'second (environment '(re981 v)) (environment '(re981 b))))
         (p 'mine)
         (reverse notes)"
    );
    let (vm, tw) = on_both_with_libraries(root.path(), &program);
    assert_eq!(
        vm, "((first mine 1 none) (first mine 5 none) (second an-environment 5 none))",
        "VM"
    );
    assert_eq!(
        tw, "((first mine 1 none) (second an-environment 5 none))",
        "tree-walker"
    );
}

/// The same within one call of `environment`, which loads two libraries: the
/// second one's body re-enters the first one's. The first load is over, so the
/// second is left, and the call goes on from where the first library was loaded: it
/// loads the second again (#1066). The VM took the first body's return for the
/// second's, whose body it met at the same depth of the stack, and went on with
/// what was left of that one, as the tree-walker does.
#[test]
fn a_load_left_for_an_earlier_one_of_its_call_is_made_again() {
    let root = TempDir::new().expect("temp dir");
    let dir = root.path().join("twice1066");
    std::fs::create_dir_all(&dir).expect("library dir");
    for (name, exports, body) in [
        (
            "box",
            "kbox note! notes",
            "(define kbox (vector #f)) (define all '())
             (define (note! x) (set! all (cons x all))) (define (notes) (reverse all))",
        ),
        (
            "a",
            "av",
            "(define av (call/cc (lambda (c) (vector-set! kbox 0 c) 'a0))) (note! av)",
        ),
        (
            "b",
            "bv",
            "(note! 'b-starts)
             (let ((k (vector-ref kbox 0))) (vector-set! kbox 0 #f) (if k (k 'from-b)))
             (note! (list 'b-goes-on av)) (define bv 'b0)",
        ),
    ] {
        let imports = match name {
            "box" => "",
            "a" => "(twice1066 box)",
            _ => "(twice1066 box) (twice1066 a)",
        };
        std::fs::write(
            dir.join(format!("{name}.sld")),
            format!(
                "(define-library (twice1066 {name}) (import (scheme base) {imports})
                   (export {exports}) (begin {body}))"
            ),
        )
        .expect("library file");
    }
    let program = "(import (scheme base) (scheme eval) (twice1066 box))
        (let ((e (environment '(twice1066 a) '(twice1066 b))))
          (list (eval 'av e) (eval 'bv e) (notes)))";
    let (vm, tw) = on_both_with_libraries(root.path(), program);
    assert_eq!(
        vm, "(from-b b0 (a0 b-starts b-starts (b-goes-on from-b)))",
        "VM"
    );
    assert_eq!(
        tw, "(from-b b0 (a0 b-starts (b-goes-on from-b)))",
        "tree-walker"
    );
}

/// A closure that a library's body form makes after a continuation captured
/// earlier in the form has re-entered it, once the load has returned, reads
/// the library's bindings, not the program's (#779, #836). The form's frame
/// runs no closure, and the closure's code reads through the link table its
/// unit shares with the form's code, linked in the library's environment;
/// until #836 the closure took that environment from the frame's closure
/// (`frame_globals`). `test_reentering_a_library_body_form_after_the_load`
/// makes its one closure before the capture, so it never makes one after the
/// re-entry. The re-entry redefines `g` with the fresh closure, and the
/// program, which binds `hidden` itself, goes on after the form that
/// re-entered it, so `n` stays 1; a collection comes between. Rust because
/// it needs a library on disk.
#[test]
fn a_closure_a_reentered_library_body_form_makes_reads_the_library_s_bindings() {
    let root = TempDir::new().expect("temp dir");
    let dir = root.path().join("reenter836");
    std::fs::create_dir_all(&dir).expect("library dir");
    std::fs::write(
        dir.join("body.sld"),
        "(define-library (reenter836 body) (import (scheme base)) (export k get-g)
           (begin
             (define hidden 'library)
             (define k #f)
             (define g (begin (call/cc (lambda (c) (set! k c))) (lambda () hidden)))
             (define (get-g) g)))",
    )
    .expect("library file");
    assert_library_program(
        root.path(),
        "(import (scheme base) (patina debug) (reenter836 body))
         (define hidden 'program)
         (define first (get-g))
         (define n 0)
         (set! n (+ n 1))
         (if (< n 2) (k #f))
         (gc)
         (list n (first) ((get-g)) (eq? first (get-g)) hidden)",
        "(1 library library #f program)",
    );
}

/// `(interaction-environment)` in a library's body, while the library loads,
/// is the program's environment, on every load path (#823). The VM answered
/// the library's own environment: its load pointed the machine's globals at
/// the library, and `interaction-environment` answered them. So a body that
/// `eval`ed `hidden` there read the library's binding, never the program's,
/// and the environment it kept was not the one the program later asked for.
/// A library body's forms read and define through their units' link tables,
/// linked in the library's environment (#824, #836), so the load no longer
/// swaps the globals.
///
/// The routes: a top-level `import`, with and without a program definition
/// of `hidden` after it, which loads before that definition, so `unbound`;
/// `environment` and an `eval`'d `import`, after the program defines
/// `hidden`, so `program`; and the environment the body kept, `eq?` to the
/// one the program asks for. Measured 2026-11-06 with chibi 0.12.0 and
/// Gauche 0.9.15, each writing what it answers:
/// - chibi answers as here on every route;
/// - Gauche answers as here on the `import` routes and `eq?`;
/// - through `environment` Gauche answers `unbound`, from its own
///   interaction environment, which is not the script's;
/// - after the `eval`'d `import` Gauche finds `seen` unbound in its
///   interaction environment.
///
/// Neither oracle answers the library's binding.
#[test]
fn test_interaction_environment_in_a_library_body_is_the_program_s() {
    let root = TempDir::new().expect("temp dir");
    let dir = root.path().join("reenter823");
    std::fs::create_dir_all(&dir).expect("library dir");
    std::fs::write(
        dir.join("ie.sld"),
        "(define-library (reenter823 ie)
           (import (scheme base) (scheme eval) (scheme repl))
           (export seen ie-at-load)
           (begin
             (define hidden 'library)
             (define ie-at-load (interaction-environment))
             (define seen (guard (e (#t 'unbound)) (eval 'hidden (interaction-environment))))))",
    )
    .expect("library file");
    for (program, expected) in [
        (
            "(import (scheme base) (reenter823 ie)) (list 'seen seen)",
            "(seen unbound)",
        ),
        (
            "(import (scheme base) (reenter823 ie)) (define hidden 'program) (list 'seen seen)",
            "(seen unbound)",
        ),
        (
            "(import (scheme base) (scheme eval))
             (define hidden 'program)
             (list 'seen (eval 'seen (environment '(reenter823 ie))))",
            "(seen program)",
        ),
        (
            "(import (scheme base) (scheme eval) (scheme repl))
             (define hidden 'program)
             (eval '(import (reenter823 ie)) (interaction-environment))
             (list 'seen (eval 'seen (interaction-environment)))",
            "(seen program)",
        ),
        (
            "(import (scheme base) (scheme repl) (reenter823 ie))
             (eq? ie-at-load (interaction-environment))",
            "#t",
        ),
    ] {
        assert_library_program(root.path(), program, expected);
    }
}

/// A one-argument `load` in a library's body loads into the interaction
/// environment, the program's (#823). `load` takes that environment from
/// the machine, so on the VM it loaded into the library, which then saw the
/// loaded definition and the program did not. Measured 2026-11-06: chibi
/// 0.12.0 and Gauche 0.9.15 (with `-I .`, to find the file) answer as here.
#[test]
fn test_one_argument_load_in_a_library_body_loads_into_the_interaction_environment() {
    let root = TempDir::new().expect("temp dir");
    let dir = root.path().join("reenter823");
    std::fs::create_dir_all(&dir).expect("library dir");
    let loaded = root.path().join("loaded.scm");
    std::fs::write(&loaded, "(define loaded-who 'loaded)").expect("loaded file");
    std::fs::write(
        dir.join("ld.sld"),
        format!(
            "(define-library (reenter823 ld)
               (export lib-sees)
               (import (scheme base) (scheme load))
               (begin
                 (load {:?})
                 (define lib-sees (guard (e (#t 'unbound)) loaded-who))))",
            loaded.to_string_lossy()
        ),
    )
    .expect("library file");
    assert_library_program(
        root.path(),
        "(import (scheme base) (scheme eval) (scheme repl) (reenter823 ld))
         (list 'lib-sees lib-sees
               'program-sees (guard (e (#t 'unbound)) (eval 'loaded-who (interaction-environment))))",
        "(lib-sees unbound program-sees loaded)",
    );
}

/// A program's top-level form, re-entered from a library's body while an
/// `import` loads it, reads the program's bindings, on both backends: the
/// tree-walker's answer, which the VM gives now that the load leaves the
/// machine's globals the program's (#823). The VM resolved the form against
/// the library being loaded, so it read the library's `x` and assigned the
/// library's `seen`.
///
/// A regression pin, not scored against the oracles, which split here (the
/// owner's ruling R3 on #782). Measured 2026-11-06 on this program:
/// - chibi 0.12.0 reads the program's bindings too, writing `(seen (program))`:
///   it evaluates `cons`'s operands right to left, so the `seen` it conses
///   onto was read before the capture;
/// - Gauche 0.9.15 resolves the form against the library and stops with
///   `seen` unbound while it loads `caller`.
#[test]
fn test_a_program_form_resumed_during_an_import_reads_the_program_s_bindings() {
    let root = TempDir::new().expect("temp dir");
    let dir = root.path().join("reenter823");
    std::fs::create_dir_all(&dir).expect("library dir");
    std::fs::write(
        dir.join("store.sld"),
        "(define-library (reenter823 store)
           (import (scheme base))
           (export put! resume)
           (begin (define k #f)
                  (define (put! c) (set! k c))
                  (define (resume) (k 1))))",
    )
    .expect("library file");
    std::fs::write(
        dir.join("caller.sld"),
        "(define-library (reenter823 caller)
           (import (scheme base) (reenter823 store))
           (export)
           (begin (define x 'library) (define seen 'library-seen) (resume)))",
    )
    .expect("library file");
    assert_library_program(
        root.path(),
        "(import (scheme base) (reenter823 store))
         (define x 'program)
         (define seen '())
         (set! seen (cons (if (= 1 (call/cc (lambda (c) (put! c) 0))) x 'first) seen))
         (import (reenter823 caller))
         (list 'seen seen)",
        "(seen (program first))",
    );
}

/// A raise in the body of a library that an `eval`'d `import` loads, caught
/// by a `guard` around the `eval`: the handler escapes out of the load. The
/// VM ran the rest of the library body after the escape, registered the
/// half-run library and bound its exports, then pushed `eval`'s stub frame
/// onto the stack the escape had restored, so the stub's value landed in a
/// register of the `guard`'s frame — `a` below — and the second `import`
/// found the library loaded. chibi raises twice and leaves `f` unbound, as
/// the tree-walker does; Gauche raises once, finds its half-loaded module the
/// second time, and leaves `f` unbound too. Rust because it needs a library
/// on disk and `eval`'s environment to see the script's definitions.
#[test]
fn test_escaping_out_of_a_library_body_an_eval_import_loads() {
    use patina_interpreter::Interpreter;
    use patina_runtime::Backend;

    fn run<B: Backend>(interpreter: &Interpreter<B>, program: &str) -> String {
        let value = interpreter
            .eval_program(program)
            .unwrap_or_else(|e| panic!("{program}: {e}"));
        interpreter.display_tagged(value)
    }

    let root = TempDir::new().expect("temp dir");
    let dir = root.path().join("escape482");
    std::fs::create_dir_all(&dir).expect("library dir");
    std::fs::write(
        dir.join("raises.sld"),
        "(define-library (escape482 raises) (import (scheme base)) (export f)
           (begin (define f 1) (car '()) (set! f 2)))",
    )
    .expect("library file");
    const PROGRAM: &str = r#"(import (scheme base) (scheme eval) (scheme repl))
        (define (attempt)
          (let ((a 10))
            (list (guard (e (#t 'raised))
                    (eval '(import (escape482 raises)) (interaction-environment))
                    'imported)
                  a)))
        (list (attempt) (attempt)
              (guard (e (#t 'unbound)) (eval 'f (interaction-environment))))"#;
    const EXPECTED: &str = "((raised 10) (raised 10) unbound)";

    let vm = common::vm_interpreter();
    vm.backend()
        .add_library_search_path(root.path().to_path_buf());
    assert_eq!(run(&vm, PROGRAM), EXPECTED, "VM");

    let tw = common::tree_walker_interpreter();
    tw.backend()
        .add_library_search_path(root.path().to_path_buf());
    assert_eq!(run(&tw, PROGRAM), EXPECTED, "tree-walker");
}

/// A continuation captured around an open that ran out of descriptors,
/// collected at its call and tried again (#607), re-entered after the open
/// returned: each time round the table is full again, of ports nothing
/// reaches, and the open collects and retries again. The VM collects in
/// `resume_stub`'s collecting frame over the suspended caller and the
/// tree-walker under the primitive's `ResumePrimitive` continuation, so a
/// continuation captured before the call, re-entered, makes the call anew,
/// and one captured in the procedure `(patina internal io)`'s
/// `call-with-input-file` calls after its retried open resumes the primitive
/// again, which closes the port again. Captured before the open, in a
/// `dynamic-wind` body whose before thunk fills the table on every entry,
/// and with the open in tail position. `load`'s read collects and retries
/// too: captured before it, and in a form of the file it loaded after the
/// collection, re-entered once the load has returned, which finishes that
/// form and evaluates none after it.
///
/// chibi 0.12 answers the same, run under `ulimit -n 64` with the standard
/// `call-with-input-file` (measured 2026-10-04, `load` the same day);
/// Gauche 0.9.15 does not retry, and fails the first open or `load` that
/// finds the table full, as before #607 both backends did. The table here
/// is [`ScarceFs`]'s, so the test sets no limit on the process its
/// neighbours share. Unix only, as the retry is: elsewhere
/// `out_of_descriptors` tells no failed open apart, so none collects.
#[cfg(unix)]
#[test]
fn test_reentering_around_an_open_that_collected_and_retried() {
    let dir = TempDir::new().expect("temp dir");
    let data = scratch_path(&dir, "data.txt");
    std::fs::write(&data, "hello").expect("data file");
    let loaded = scratch_path(&dir, "loaded.scm");
    std::fs::write(
        &loaded,
        format!(
            "(define loaded-k #f)\n\
             (define loaded-n 0)\n\
             (define loaded-char\n\
               (call/cc (lambda (c) (set! loaded-k c) (read-char (open-input-file \"{data}\")))))\n\
             (set! loaded-n (+ loaded-n 1))\n"
        ),
    )
    .expect("loaded file");
    let program = format!(
        r#"(import (scheme base) (scheme file) (scheme load) (patina debug)
                   (rename (only (patina internal io) call-with-input-file)
                           (call-with-input-file prim-call-with-input-file)))
           (define held '())
           ;; Every descriptor taken, by ports nothing reaches once this returns.
           (define (exhaust!)
             (let loop ()
               (let ((p (guard (e ((file-error? e) #f)) (open-input-file "{data}"))))
                 (when p (set! held (cons p held)) (loop))))
             (set! held '()))
           (define k #f)
           (define (before)
             (let ((n 0) (seen '()))
               (let ((c (begin (call/cc (lambda (c) (set! k c)))
                               (exhaust!)
                               (read-char (open-input-file "{data}")))))
                 (set! n (+ n 1))
                 (set! seen (cons c seen))
                 (if (< n 3) (k #f) seen))))
           (define (wound)
             (let ((n 0) (log '()))
               (let ((c (dynamic-wind
                          (lambda () (exhaust!) (set! log (cons 'in log)))
                          (lambda () (call/cc (lambda (c) (set! k c)))
                                     (read-char (open-input-file "{data}")))
                          (lambda () (set! log (cons 'out log))))))
                 (set! n (+ n 1))
                 (if (< n 3) (k #f) (list c (reverse log))))))
           (define (opened) (exhaust!) (open-input-file "{data}"))
           (define (tail)
             (let ((n 0) (seen '()))
               (let ((p (begin (call/cc (lambda (c) (set! k c))) (opened))))
                 (set! n (+ n 1))
                 (set! seen (cons (read-char p) seen))
                 (if (< n 3) (k #f) seen))))
           (define (internal)
             (let ((n 0) (seen '()))
               (exhaust!)
               (let ((c (prim-call-with-input-file "{data}"
                          (lambda (p)
                            (let ((c (read-char p)))
                              (call/cc (lambda (c) (set! k c)))
                              c)))))
                 (set! n (+ n 1))
                 (set! seen (cons c seen))
                 (if (< n 3) (k #f) seen))))
           (define (loading)
             (let ((n 0) (seen '()))
               (let ((c (begin (call/cc (lambda (c) (set! k c)))
                               (exhaust!)
                               (load "{loaded}")
                               loaded-char)))
                 (set! n (+ n 1))
                 (set! seen (cons c seen))
                 (cond ((< n 3) (k #f))
                       ((< n 5) (loaded-k #\i))
                       (else (list seen loaded-n))))))
           (define (collections) (cdr (assq 'collections (gc-stats))))
           (define c0 (collections))
           (list (before) (wound) (tail) (internal) (loading) (> (collections) c0))"#
    );
    const EXPECTED: &str = concat!(
        r"((#\h #\h #\h) (#\h (in out in out in out)) (#\h #\h #\h) (#\h #\h #\h) ",
        r"((#\i #\i #\h #\h #\h) 1) #t)"
    );

    fn run<B: patina_runtime::Backend>(
        interpreter: &patina_interpreter::Interpreter<B>,
        program: &str,
    ) -> String {
        let value = interpreter
            .eval_program(program)
            .unwrap_or_else(|e| panic!("{program}: {e}"));
        interpreter.display_tagged(value)
    }

    let vm = patina_interpreter::Interpreter::new(patina_vm::VmBackend::with_fs(ScarceFs::new()));
    assert_eq!(run(&vm, &program), EXPECTED, "VM");
    let tw = common::tree_walker_interpreter_with_fs(ScarceFs::new());
    assert_eq!(run(&tw, &program), EXPECTED, "tree-walker");
}

/// The native filesystem with a table of [`ScarceFs::CAP`] descriptors: an
/// open while that many of its handles are alive fails with `EMFILE`, as
/// one beyond `RLIMIT_NOFILE` does. A handle is alive until its reader or
/// writer drops, which for a port is when it is closed or a collection
/// drops it, so a port nothing reaches holds its descriptor until a
/// collection, as a real one does. A file read whole, by `load` or the
/// library loader, takes one only while it is read, and fails as an open
/// does while the table is full.
#[cfg(unix)]
struct ScarceFs {
    open: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(unix)]
impl ScarceFs {
    const CAP: usize = 8;

    fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            open: Default::default(),
        })
    }

    /// Take a descriptor for `inner`, or fail as an open past the limit does.
    fn take<T>(&self, inner: std::io::Result<T>) -> std::io::Result<Counted<T>> {
        use std::sync::atomic::Ordering;
        // EMFILE: 24 on Linux and on macOS. `out_of_descriptors` is what the
        // open primitives ask, so ask it too.
        let full = std::io::Error::from_raw_os_error(24);
        assert!(patina_core::port::out_of_descriptors(&full));
        if self.open.load(Ordering::SeqCst) >= Self::CAP {
            return Err(full);
        }
        let inner = inner?;
        self.open.fetch_add(1, Ordering::SeqCst);
        Ok(Counted {
            inner,
            open: std::sync::Arc::clone(&self.open),
        })
    }
}

/// A [`ScarceFs`] handle, which gives its descriptor back when it drops.
#[cfg(unix)]
struct Counted<T> {
    inner: T,
    open: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

#[cfg(unix)]
impl<T> Drop for Counted<T> {
    fn drop(&mut self) {
        self.open.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

#[cfg(unix)]
impl<T: std::io::Read> std::io::Read for Counted<T> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

#[cfg(unix)]
impl<T: std::io::BufRead> std::io::BufRead for Counted<T> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        self.inner.fill_buf()
    }

    fn consume(&mut self, amount: usize) {
        self.inner.consume(amount)
    }
}

#[cfg(unix)]
impl<T: std::io::Write> std::io::Write for Counted<T> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.inner.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(unix)]
impl patina_core::vfs::WritePort for Counted<Box<dyn patina_core::vfs::WritePort>> {
    fn finalize(&mut self) -> std::io::Result<()> {
        self.inner.finalize()
    }
}

#[cfg(unix)]
impl patina_core::FileSystem for ScarceFs {
    fn open_read(
        &self,
        path: &std::path::Path,
    ) -> std::io::Result<Box<dyn patina_core::vfs::ReadPort>> {
        Ok(Box::new(self.take(patina_core::NativeFs.open_read(path))?))
    }

    fn open_write(
        &self,
        path: &std::path::Path,
    ) -> std::io::Result<Box<dyn patina_core::vfs::WritePort>> {
        Ok(Box::new(self.take(patina_core::NativeFs.open_write(path))?))
    }

    fn file_exists(&self, path: &std::path::Path) -> bool {
        patina_core::NativeFs.file_exists(path)
    }

    fn is_file(&self, path: &std::path::Path) -> bool {
        patina_core::NativeFs.is_file(path)
    }

    fn remove_file(&self, path: &std::path::Path) -> std::io::Result<()> {
        patina_core::NativeFs.remove_file(path)
    }

    fn read_to_string(&self, path: &std::path::Path) -> std::io::Result<String> {
        let _descriptor = self.take(Ok(()))?;
        patina_core::NativeFs.read_to_string(path)
    }

    fn canonicalize(&self, path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
        patina_core::NativeFs.canonicalize(path)
    }

    fn is_dir(&self, path: &std::path::Path) -> bool {
        patina_core::NativeFs.is_dir(path)
    }

    fn read_dir(&self, path: &std::path::Path) -> std::io::Result<Vec<String>> {
        patina_core::NativeFs.read_dir(path)
    }

    fn create_dir(&self, path: &std::path::Path) -> std::io::Result<()> {
        patina_core::NativeFs.create_dir(path)
    }

    fn create_dir_all(&self, path: &std::path::Path) -> std::io::Result<()> {
        patina_core::NativeFs.create_dir_all(path)
    }

    fn remove_dir(&self, path: &std::path::Path) -> std::io::Result<()> {
        patina_core::NativeFs.remove_dir(path)
    }

    fn current_dir(&self) -> std::io::Result<std::path::PathBuf> {
        patina_core::NativeFs.current_dir()
    }

    fn set_current_dir(&self, path: &std::path::Path) -> std::io::Result<()> {
        patina_core::NativeFs.set_current_dir(path)
    }
}

/// A dead file port is written out after the collection that finds it, not
/// inside it (#785): its writer's drop, which a `FileSystem` other than the
/// operating system's supplies, finds the heap not borrowed and the
/// collection already counted, and comes before the interpreter is dropped.
/// At a safe point's collection (allocation under stress), at one asked for
/// at a call (`(gc)` under `PATINA_GC=0`'s mode, where nothing else
/// collects), and, for a port a global keeps, when the interpreter is
/// dropped, on both backends.
#[test]
fn a_dead_file_port_is_written_out_after_its_collection() {
    use patina_core::GcMode;

    /// Run `program` and drop the interpreter, answering what each writer
    /// found as it dropped.
    fn watched<B: patina_runtime::Backend>(
        make: impl FnOnce(std::sync::Arc<dyn patina_core::FileSystem>) -> B,
        program: &str,
    ) -> Vec<WatchedDrop> {
        let fs = WatchFs::new();
        let interp = patina_interpreter::Interpreter::new(make(fs.clone()));
        WatchFs::watch(interp.backend().heap());
        if let Err(e) = interp.eval_program(program) {
            panic!("{program}: {e}");
        }
        fs.torn_down
            .store(true, std::sync::atomic::Ordering::SeqCst);
        drop(interp);
        fs.seen.lock().unwrap().clone()
    }

    let root = TempDir::new().expect("temp dir");
    // An interval of polls the bootstrap crosses a few times, and the
    // loop after the drop at least twice.
    let stress = GcMode::Stress(4096);
    for mode in [GcMode::Off, stress] {
        for backend in ["VM", "tree-walker"] {
            let dir = root.path().join(format!("{backend}-{mode}"));
            std::fs::create_dir(&dir).expect("a directory per run");
            let drop_port = format!(
                r#"(define (drop-port name)
                     (write-string name (open-output-file (string-append "{}/" name))))"#,
                dir.display()
            );
            let (program, expected) = match mode {
                GcMode::Off => (
                    format!(
                        "(import (scheme base) (scheme file) (patina debug))
                         {drop_port}
                         (drop-port \"at-call\")
                         (gc)"
                    ),
                    &["at-call"][..],
                ),
                _ => (
                    format!(
                        "(import (scheme base) (scheme file))
                         {drop_port}
                         (drop-port \"safe-point\")
                         (let loop ((i 0)) (when (< i 10000) (make-vector 4) (loop (+ i 1))))
                         (define kept (open-output-file \"{}/teardown\"))
                         (write-string \"teardown\" kept)",
                        dir.display()
                    ),
                    &["safe-point", "teardown"][..],
                ),
            };
            let seen = match backend {
                "VM" => watched(
                    |fs| patina_vm::VmBackend::with_fs_and_gc_mode(fs, mode),
                    &program,
                ),
                _ => watched(
                    |fs| patina_tree_walker::TreeWalker::with_fs_and_gc_mode(fs, mode),
                    &program,
                ),
            };
            let names: Vec<&str> = seen.iter().map(|drop| drop.name.as_str()).collect();
            assert_eq!(names, expected, "{backend}, {mode}");
            for drop in &seen {
                assert!(
                    drop.heap_free,
                    "{backend}, {mode}: {} was written out under a heap borrow",
                    drop.name
                );
                let kept = drop.name == "teardown";
                assert_eq!(
                    drop.torn_down,
                    kept,
                    "{backend}, {mode}: {} was written out {}",
                    drop.name,
                    if kept {
                        "before its interpreter was dropped"
                    } else {
                        "only when its interpreter was dropped"
                    }
                );
                if !kept {
                    assert!(
                        drop.collections >= 1,
                        "{backend}, {mode}: {} was written out before its collection was counted",
                        drop.name
                    );
                }
                let text = std::fs::read_to_string(dir.join(&drop.name)).unwrap();
                assert_eq!(text, drop.name, "{backend}, {mode}");
            }
            if matches!(mode, GcMode::Off) {
                assert_eq!(
                    seen[0].collections, 1,
                    "{backend}: the one `(gc)` ran first"
                );
            }
        }
    }
}

thread_local! {
    /// The heap a [`WatchFs`] writer reports on when it drops: the test's
    /// interpreter's, held weakly so that it is dropped with it.
    static WATCHED: std::cell::RefCell<patina_core::WeakHeap> =
        const { std::cell::RefCell::new(patina_core::WeakHeap::new()) };
}

/// The native filesystem, whose writers note, as they drop, whether the
/// heap [`WATCHED`] names is borrowed, how many collections it has run, and
/// whether its interpreter is being dropped.
struct WatchFs {
    seen: std::sync::Arc<std::sync::Mutex<Vec<WatchedDrop>>>,
    torn_down: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

/// What a [`WatchFs`] writer found as it dropped.
#[derive(Clone, Debug)]
struct WatchedDrop {
    name: String,
    heap_free: bool,
    collections: u64,
    torn_down: bool,
}

impl WatchFs {
    fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            seen: Default::default(),
            torn_down: Default::default(),
        })
    }

    fn watch(heap: &patina_core::SharedHeap) {
        WATCHED.with(|watched| *watched.borrow_mut() = heap.downgrade());
    }
}

/// A [`WatchFs`] writer.
struct Watched {
    inner: Box<dyn patina_core::vfs::WritePort>,
    name: String,
    seen: std::sync::Arc<std::sync::Mutex<Vec<WatchedDrop>>>,
    torn_down: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for Watched {
    fn drop(&mut self) {
        let heap = WATCHED
            .with(|watched| watched.borrow().upgrade())
            .expect("the watched heap is alive while its ports drop");
        let heap_free = !heap.is_borrowed();
        let collections = heap.try_borrow().map_or(0, |heap| heap.gc_collections());
        self.seen.lock().unwrap().push(WatchedDrop {
            name: std::mem::take(&mut self.name),
            heap_free,
            collections,
            torn_down: self.torn_down.load(std::sync::atomic::Ordering::SeqCst),
        });
    }
}

impl std::io::Write for Watched {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.inner.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

impl patina_core::vfs::WritePort for Watched {
    fn finalize(&mut self) -> std::io::Result<()> {
        self.inner.finalize()
    }
}

impl patina_core::FileSystem for WatchFs {
    fn open_read(
        &self,
        path: &std::path::Path,
    ) -> std::io::Result<Box<dyn patina_core::vfs::ReadPort>> {
        patina_core::NativeFs.open_read(path)
    }

    fn open_write(
        &self,
        path: &std::path::Path,
    ) -> std::io::Result<Box<dyn patina_core::vfs::WritePort>> {
        Ok(Box::new(Watched {
            inner: patina_core::NativeFs.open_write(path)?,
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            seen: std::sync::Arc::clone(&self.seen),
            torn_down: std::sync::Arc::clone(&self.torn_down),
        }))
    }

    fn file_exists(&self, path: &std::path::Path) -> bool {
        patina_core::NativeFs.file_exists(path)
    }

    fn is_file(&self, path: &std::path::Path) -> bool {
        patina_core::NativeFs.is_file(path)
    }

    fn remove_file(&self, path: &std::path::Path) -> std::io::Result<()> {
        patina_core::NativeFs.remove_file(path)
    }

    fn read_to_string(&self, path: &std::path::Path) -> std::io::Result<String> {
        patina_core::NativeFs.read_to_string(path)
    }

    fn canonicalize(&self, path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
        patina_core::NativeFs.canonicalize(path)
    }

    fn is_dir(&self, path: &std::path::Path) -> bool {
        patina_core::NativeFs.is_dir(path)
    }

    fn read_dir(&self, path: &std::path::Path) -> std::io::Result<Vec<String>> {
        patina_core::NativeFs.read_dir(path)
    }

    fn create_dir(&self, path: &std::path::Path) -> std::io::Result<()> {
        patina_core::NativeFs.create_dir(path)
    }

    fn create_dir_all(&self, path: &std::path::Path) -> std::io::Result<()> {
        patina_core::NativeFs.create_dir_all(path)
    }

    fn remove_dir(&self, path: &std::path::Path) -> std::io::Result<()> {
        patina_core::NativeFs.remove_dir(path)
    }

    fn current_dir(&self) -> std::io::Result<std::path::PathBuf> {
        patina_core::NativeFs.current_dir()
    }

    fn set_current_dir(&self, path: &std::path::Path) -> std::io::Result<()> {
        patina_core::NativeFs.set_current_dir(path)
    }
}
