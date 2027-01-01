//! A host catches a panic of its own primitive's and goes on with the
//! interpreter, on both backends (#1459).
//!
//! A panic leaves a form as an error that nothing handles does, by the rules of
//! `patina_runtime::abandoned_form`: its frames, handlers and prompts go, the
//! `after` thunks of its open extents run, and then the host gets the panic. So
//! each row here is a session, in which every form after the one that panicked
//! answers what it would have answered without it.
//!
//! Or the host's primitive keeps the panic of its callback to itself, or an error,
//! and the form goes on (#1607).

mod common;

use common::{tree_walker_interpreter, vm_interpreter};
use patina_core::{Cx, Value};
use patina_interpreter::{
    ApplyContext, Arity, Backend, EvalError, HostPrimitives, Interpreter, PrimClass, PrimSpec, Step,
};
use std::panic::{AssertUnwindSafe, catch_unwind};

const PANIC: &str = "panic: a host's own";

fn panics<'gc>(_: &mut Cx<'gc>, _: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    panic!("a host's own")
}

/// `(panics-after f)` calls `f`, and panics once it has returned.
fn calls<'gc>(
    _: &mut Cx<'gc>,
    _: &dyn ApplyContext,
    args: &[Value<'gc>],
) -> Result<Step<'gc>, EvalError> {
    Ok(Step::Call {
        callee: args[0],
        args: Default::default(),
        state: Value::UNSPECIFIED,
    })
}

fn panics_on_the_answer<'gc>(
    _: &mut Cx<'gc>,
    _: &dyn ApplyContext,
    _: Value<'gc>,
    _: Value<'gc>,
) -> Result<Step<'gc>, EvalError> {
    panic!("a host's own")
}

/// `(ends f)` calls `f` from Rust, and says how the call ended: 0 for a value, 1 for
/// an error and 2 for a panic, which it keeps to itself. `(ends f #f)` panics for
/// either, and `(ends f #t)` raises an error of its own. With a third argument `g` it
/// keeps to itself how `f` ended, and does all this for `g`.
fn ends<'gc>(
    cx: &mut Cx<'gc>,
    context: &dyn ApplyContext,
    args: &[Value<'gc>],
) -> Result<Step<'gc>, EvalError> {
    let mut ending = |f| match catch_unwind(AssertUnwindSafe(|| context.apply_in(cx, f, &[]))) {
        Ok(Ok(_)) => Ok(0),
        Ok(Err(EvalError::ContinuationEscape)) => Err(EvalError::ContinuationEscape),
        Ok(Err(_)) => Ok(1),
        Err(_) => Ok(2),
    };
    let mut ended = ending(args[0])?;
    if let Some(&next) = args.get(2) {
        ended = ending(next)?;
    }
    match args.get(1) {
        Some(&Value::FALSE) if ended > 0 => panic!("a host's own"),
        Some(&Value::TRUE) if ended > 0 => Err(EvalError::TypeError("the host's".into())),
        _ => Ok(Step::Done(Value::fixnum(ended))),
    }
}

fn never_resumed<'gc>(
    _: &mut Cx<'gc>,
    _: &dyn ApplyContext,
    _: Value<'gc>,
    _: Value<'gc>,
) -> Result<Step<'gc>, EvalError> {
    unreachable!("it asks for nothing")
}

const SESSION: &str = "
    (import (scheme base) (scheme eval) (scheme lazy) (scheme process-context)
            (scheme repl) (scheme write) (patina debug) (patina internal control) (host))
    (define log '())
    (define (note x) (set! log (cons x log)) x)
    (define (noted) (let ((l (reverse log))) (set! log '()) l))
    (define p (make-parameter 'outer))
    (define k #f)
    (define (f p n) (list 'f (p n)))
    (define (g p) (list 'g (f p 1)))
    (define (extent name thunk) (dynamic-wind (lambda () #f) thunk (lambda () (note name))))
    (define (extent-that-does last thunk) (dynamic-wind (lambda () #f) thunk last))
    (define (churn n) (if (> n 0) (begin (make-vector 100 n) (churn (- n 1)))))
    (define (collections) (cdr (assq 'collections (gc-stats))))";

fn session<B: Backend + HostPrimitives>(mut interp: Interpreter<B>) -> Interpreter<B> {
    let spec = PrimSpec {
        f: panics,
        arity: Arity::Min(0),
        class: PrimClass::Leaf,
    };
    (interp.register_primitive(&["host"], "panics", spec)).unwrap();
    interp
        .register_resumable(
            &["host"],
            "panics-after",
            Arity::Exact(1),
            calls,
            panics_on_the_answer,
        )
        .unwrap();
    interp
        .register_resumable(&["host"], "ends", Arity::Range(1, 3), ends, never_resumed)
        .unwrap();
    interp.eval_program(SESSION).unwrap();
    interp
}

/// What `ends` answered, raised or panicked with.
fn outcome(ends: impl FnOnce() -> Result<String, String>) -> String {
    match catch_unwind(AssertUnwindSafe(ends)) {
        Ok(Ok(answer)) => answer,
        Ok(Err(error)) => format!("error: {error}"),
        Err(panic) => match panic.downcast_ref::<&str>() {
            Some(message) => format!("panic: {message}"),
            None => format!("panic: {:?}", panic.downcast_ref::<String>()),
        },
    }
}

fn evaluates<B: Backend>(interp: &mut Interpreter<B>, form: &str) -> String {
    outcome(|| match interp.eval_program(form) {
        Ok(value) => Ok(interp.display_tagged(&value)),
        Err(error) => Err(error.to_string()),
    })
}

/// Each form with its answer. An error's is matched by the end of its message.
type Session = &'static [(&'static str, &'static str)];

fn holds<B: Backend>(backend: &str, interp: &mut Interpreter<B>, session: Session) {
    for (form, expected) in session {
        let answer = evaluates(interp, form);
        let matches = match expected.strip_prefix("error: ") {
            Some(message) => answer.starts_with("error: ") && answer.contains(message),
            None => answer == *expected,
        };
        assert!(
            matches,
            "on the {backend}, {form}\n  answered {answer}\n  instead of {expected}\n  in {session:?}"
        );
    }
}

fn holds_on_both(sessions: &[Session]) {
    for session in sessions {
        holds("VM", &mut self::session(vm_interpreter()), session);
        holds(
            "tree-walker",
            &mut self::session(tree_walker_interpreter()),
            session,
        );
    }
}

#[test]
fn the_next_form_does_not_return_into_the_one_that_panicked() {
    holds_on_both(&[
        // The issue's.
        &[
            ("(g panics)", PANIC),
            ("(f - 2)", "(f -2)"),
            ("(g panics)", PANIC),
            ("(g panics)", PANIC),
            ("(f - 3)", "(f -3)"),
        ],
        &[
            (
                "(define (deep n) (if (= n 0) (panics) (+ 1 (deep (- n 1)))))",
                "#<unspecified>",
            ),
            ("(deep 10000)", PANIC),
            ("(f - 2)", "(f -2)"),
        ],
        // In code that `eval` runs, that a primitive which calls back runs, that
        // a promise holds, and that is resumed.
        &[
            (
                "(list (eval '(list (panics)) (environment '(scheme base) '(host))))",
                PANIC,
            ),
            ("(f - 2)", "(f -2)"),
            (
                "(list (eval '(list 1) (environment '(scheme base))))",
                "((1))",
            ),
        ],
        &[
            ("(list (panics-after (lambda () (note 'called))))", PANIC),
            ("(noted)", "(called)"),
            ("(list (panics-after (lambda () (panics))))", PANIC),
            ("(f - 2)", "(f -2)"),
        ],
        &[
            ("(define again #f)", "#<unspecified>"),
            (
                "(define q (delay (if again 'forced (begin (set! again #t) (panics)))))",
                "#<unspecified>",
            ),
            ("(list (force q))", PANIC),
            ("(list (force q))", "(forced)"),
        ],
        &[
            (
                "(list 1 (call/cc (lambda (c) (set! k c) 2)) (if again 'done (begin (set! again #t) (panics))))",
                "error: again",
            ),
            ("(define again #f)", "#<unspecified>"),
            (
                "(list 1 (call/cc (lambda (c) (set! k c) 2)) (if again 'done (begin (set! again #t) (panics))))",
                PANIC,
            ),
            ("(k 7)", "(1 7 done)"),
        ],
    ]);
}

#[test]
fn its_handlers_and_prompts_are_gone() {
    holds_on_both(&[
        &[
            (
                "(with-exception-handler (lambda (e) 'handled) (lambda () (list (panics))))",
                PANIC,
            ),
            ("(raise-continuable 'x)", "error: unhandled exception: x"),
            ("(guard (e (#t (list 'caught e))) (raise 'y))", "(caught y)"),
        ],
        // It is no error that a program can take.
        &[
            ("(guard (e (#t (note 'caught))) (list (panics)))", PANIC),
            ("(noted)", "()"),
            ("(raise 'x)", "error: unhandled exception: x"),
        ],
        &[
            (
                "(call-with-continuation-prompt (lambda () (list (panics))))",
                PANIC,
            ),
            (
                "(abort-current-continuation (default-continuation-prompt-tag) (lambda () 5))",
                "error: no matching prompt tag",
            ),
        ],
    ]);
}

#[test]
fn its_extents_are_left_as_an_errors_are() {
    holds_on_both(&[
        &[
            ("(parameterize ((p 'inner)) (list (panics)))", PANIC),
            ("(p)", "outer"),
        ],
        &[
            (
                "(parameterize ((current-output-port (open-output-string))) (list (panics)))",
                PANIC,
            ),
            ("(define out (open-output-string))", "#<unspecified>"),
            (
                "(parameterize ((current-output-port out)) (write 'x))",
                "#<unspecified>",
            ),
            ("(string->symbol (get-output-string out))", "x"),
        ],
        // Innermost first, each once, and those of a callee and of `eval` too.
        &[
            (
                "(extent 'outer (lambda () (extent 'inner (lambda () (g panics)))))",
                PANIC,
            ),
            ("(noted)", "(inner outer)"),
            (
                "(extent 'outer (lambda () (panics-after (lambda () (extent 'over (lambda () 1))))))",
                PANIC,
            ),
            ("(noted)", "(over outer)"),
            (
                "(extent 'outer (lambda () (panics-after (lambda () (extent 'inner panics)))))",
                PANIC,
            ),
            ("(noted)", "(inner outer)"),
            (
                "(extent 'outer (lambda () (eval '(dynamic-wind (lambda () #f) panics (lambda () #f))
                                                 (environment '(scheme base) '(host)))))",
                PANIC,
            ),
            ("(noted)", "(outer)"),
            ("(extent 'whole (lambda () 1))", "1"),
            ("(noted)", "(whole)"),
        ],
        // Those that a procedure opened which a primitive called from Rust, and
        // then those around the primitive.
        &[
            (
                "(extent 'outer (lambda ()
                   (list (ends (lambda () (extent 'inner (lambda () (list (panics))))) #f))))",
                PANIC,
            ),
            ("(noted)", "(inner outer)"),
        ],
        // Also where the primitive panics at the error, as `unwrap` does.
        &[
            (
                "(extent 'outer (lambda ()
                   (list (ends (lambda ()
                                 (parameterize ((p 'inner))
                                   (extent 'inner (lambda () (list (raise 'x))))))
                               #f))))",
                PANIC,
            ),
            ("(noted)", "(inner outer)"),
            ("(p)", "outer"),
        ],
        // Of two such calls, the one that it lets go: the first was kept.
        &[
            (
                "(define (second first then)
                   (extent 'outer (lambda ()
                     (list (ends (lambda () (extent 'first first)) #f
                                 (lambda () (extent 'second then)))))))",
                "#<unspecified>",
            ),
            ("(define (fails) (list (raise 'x)))", "#<unspecified>"),
            ("(second panics panics)", PANIC),
            ("(noted)", "(second outer)"),
            ("(second fails panics)", PANIC),
            ("(noted)", "(second outer)"),
            ("(second panics fails)", PANIC),
            ("(noted)", "(second outer)"),
            ("(second fails fails)", PANIC),
            ("(noted)", "(second outer)"),
            ("(second panics list)", "(0)"),
            ("(noted)", "(second outer)"),
        ],
        // An extent that is being entered is not one that is open.
        &[
            (
                "(extent 'outer (lambda () (dynamic-wind panics (lambda () 1) (lambda () (note 'after)))))",
                PANIC,
            ),
            ("(noted)", "(outer)"),
        ],
    ]);
}

#[test]
fn an_after_thunk_runs_as_one_does_after_an_error() {
    holds_on_both(&[
        // One that raises ends, and the panic is still what the host gets.
        &[
            (
                "(extent 'outer (lambda ()
                   (extent-that-does (lambda () (note 'raises) (raise 'x)) (lambda () (list (panics))))))",
                PANIC,
            ),
            ("(noted)", "(raises outer)"),
            ("(f - 2)", "(f -2)"),
        ],
        // The first error gives way to a panic, and the rest are left.
        &[
            (
                "(extent 'outer (lambda () (extent-that-does panics (lambda () (raise 'x)))))",
                PANIC,
            ),
            ("(noted)", "(outer)"),
        ],
        // The second panic stops it.
        &[
            (
                "(extent 'outer (lambda () (extent-that-does panics (lambda () (list (panics))))))",
                PANIC,
            ),
            ("(noted)", "()"),
            ("(f - 2)", "(f -2)"),
            ("(extent 'whole (lambda () 1))", "1"),
            ("(noted)", "(whole)"),
        ],
        // One that goes elsewhere is followed there, and has no prompt to go to.
        &[
            ("(list 'k (call/cc (lambda (c) (set! k c) 1)))", "(k 1)"),
            (
                "(extent 'outer (lambda ()
                   (extent-that-does (lambda () (note 'jumps) (k 2)) (lambda () (list (panics))))))",
                PANIC,
            ),
            ("(noted)", "(jumps outer)"),
            (
                "(call-with-continuation-prompt (lambda ()
                   (extent-that-does (lambda ()
                                       (note 'aborts)
                                       (abort-current-continuation (default-continuation-prompt-tag) list))
                                     (lambda () (list (panics))))))",
                PANIC,
            ),
            ("(noted)", "(aborts)"),
            ("(f - 2)", "(f -2)"),
        ],
        // An `exit` in one leaves what is left. This process goes on.
        &[
            (
                "(extent 'outer (lambda ()
                   (extent-that-does (lambda () (note 'exits) (exit 3)) (lambda () (list (panics))))))",
                PANIC,
            ),
            ("(noted)", "(exits outer)"),
            ("(f - 2)", "(f -2)"),
        ],
        // One that a panic stops ends nothing either.
        &[
            (
                "(extent 'outer (lambda () (extent-that-does panics (lambda () (exit 3)))))",
                PANIC,
            ),
            ("(noted)", "(outer)"),
            ("(f - 2)", "(f -2)"),
        ],
    ]);
}

/// A panic that leaves a primitive's callback leaves the call: a jump to an earlier
/// form has no callback to leave, and an error is not taken for the callback's.
#[test]
fn a_callback_that_panicked_is_over() {
    const CAPTURES: (&str, &str) = ("(list 'k (call/cc (lambda (c) (set! k c) 1)))", "(k 1)");
    const JUMPS: (&str, &str) = ("(k 2)", "(k 2)");
    const CATCHES: (&str, &str) = ("(list (guard (e (#t 'caught)) (car 1)))", "(caught)");
    holds_on_both(&[
        &[
            CAPTURES,
            ("(list (ends (lambda () (list (panics))) #f))", PANIC),
            CATCHES,
            JUMPS,
        ],
        &[
            CAPTURES,
            ("(list (ends (lambda () (list (raise 'x))) #f))", PANIC),
            CATCHES,
            JUMPS,
        ],
        // Or where the primitive caught it.
        &[
            CAPTURES,
            (
                "(let ((n 0))
                   (let ((again (call/cc (lambda (c) c))))
                     (set! n (+ n 1))
                     (let ((ended (ends (lambda () (list (panics))))))
                       (if (< n 3) (again again) (list ended n)))))",
                "(2 3)",
            ),
            JUMPS,
        ],
    ]);
}

/// The run that panicked gives the collector's driver back (#702), or no later one
/// would collect.
#[test]
fn later_forms_collect() {
    holds_on_both(&[&[
        ("(begin (churn 100000) (> (collections) 0))", "#t"),
        ("(g panics)", PANIC),
        ("(define before (collections))", "#<unspecified>"),
        ("(gc)", "#<unspecified>"),
        ("(> (collections) before)", "#t"),
        ("(churn 100000)", "#<unspecified>"),
        ("(> (collections) (+ before 1))", "#t"),
        // One in the load that a load stub lent its driver to, and one after it.
        (
            "(list (eval '(list (panics)) (environment '(scheme base) '(host))))",
            PANIC,
        ),
        (
            "(let ((before (collections))) (gc) (> (collections) before))",
            "#t",
        ),
    ]]);
}

/// A panic in a library's body leaves the library not loaded, however it was
/// asked for, and the next attempt runs the body again.
#[test]
fn a_library_whose_body_panicked_can_be_loaded_again() {
    let files = tempfile::tempdir().expect("a directory");
    for (name, body) in [
        (
            "once",
            "(define-library (once) (import (scheme base) (host) (count)) (export x)
               (begin (define x (if (= (count!) 1) (list (panics)) 'loaded))))",
        ),
        (
            "over",
            "(define-library (over) (import (scheme base) (once)) (export y)
               (begin (define y (list 'over x))))",
        ),
        (
            "count",
            "(define-library (count) (import (scheme base)) (export count!)
               (begin (define n 0) (define (count!) (set! n (+ n 1)) n)))",
        ),
    ] {
        std::fs::write(files.path().join(format!("{name}.sld")), body).expect("a file");
    }
    let sessions: &[Session] = &[
        &[
            ("(import (once))", PANIC),
            (
                "(dynamic-wind (lambda () #f) panics (lambda () (note 'out)))",
                PANIC,
            ),
            ("(noted)", "(out)"),
        ],
        &[
            ("(import (once))", PANIC),
            ("(import (once))", "#<unspecified>"),
            ("x", "loaded"),
        ],
        &[
            ("(import (over))", PANIC),
            ("(f - 2)", "(f -2)"),
            ("(import (over))", "#<unspecified>"),
            ("y", "(over loaded)"),
        ],
        &[
            (
                "(extent 'outer (lambda () (list (eval 'x (environment '(once))))))",
                PANIC,
            ),
            ("(noted)", "(outer)"),
            ("(list (eval 'x (environment '(once))))", "(loaded)"),
        ],
        &[
            ("(eval '(import (over)) (interaction-environment))", PANIC),
            ("(f - 2)", "(f -2)"),
            ("(list (eval 'y (environment '(over))))", "((over loaded))"),
        ],
        &[
            (
                "(define-library (here) (import (scheme base) (host)) (export z) (begin (define z (panics))))",
                PANIC,
            ),
            ("(import (here))", "error: not found"),
            (
                "(define-library (here) (import (scheme base)) (export z) (begin (define z 5)))",
                "#<unspecified>",
            ),
            ("(import (here))", "#<unspecified>"),
            ("z", "5"),
        ],
    ];
    for steps in sessions {
        let mut vm = session(vm_interpreter());
        (vm.backend()).add_library_search_path(files.path().to_path_buf());
        holds("VM", &mut vm, steps);
        let mut tree_walker = session(tree_walker_interpreter());
        (tree_walker.backend()).add_library_search_path(files.path().to_path_buf());
        holds("tree-walker", &mut tree_walker, steps);
    }
}

/// `Interpreter::call` is an evaluation too.
fn a_call_that_panics<B: Backend + HostPrimitives>(interp: Interpreter<B>) {
    let mut interp = session(interp);
    interp
        .eval_program("(define (inner) (parameterize ((p 'inner)) (g panics)))")
        .unwrap();
    let inner = interp.lookup("inner").unwrap();
    for _ in 0..3 {
        let answer = outcome(|| match interp.call(&inner, &[]) {
            Ok(value) => Ok(interp.display_tagged(&value)),
            Err(error) => Err(error.to_string()),
        });
        assert_eq!(answer, PANIC);
        let parameter = interp.lookup("p").unwrap();
        let answer = interp.call(&parameter, &[]).unwrap();
        assert_eq!(interp.display_tagged(&answer), "outer");
    }
}

#[test]
fn a_hosts_call_is_left_the_same_way() {
    a_call_that_panics(vm_interpreter());
    a_call_that_panics(tree_walker_interpreter());
}

/// A primitive that goes on after its callback's error, or its panic: its answer is
/// for the code that called it, with nothing of the callback's left.
#[test]
fn a_primitive_may_keep_its_callbacks_failure() {
    const DEFINITIONS: (&str, &str) = (
        "(begin (define (h t) (list 'h (ends t) (f - 3)))
                (define (fails) (list (raise 'x)))
                (define (breaks) (list (panics)))
                (define before 0))",
        "#<unspecified>",
    );
    holds_on_both(&[
        &[
            DEFINITIONS,
            ("(list (h (lambda () 1)) 'after)", "((h 0 (f -3)) after)"),
            ("(list (h fails) 'after)", "((h 1 (f -3)) after)"),
            ("(list (h breaks) 'after)", "((h 2 (f -3)) after)"),
            ("(list (h panics) 'after)", "((h 2 (f -3)) after)"),
            (
                "(list (h (lambda () (list (ends breaks) (ends fails) (fails)))) 'after)",
                "((h 1 (f -3)) after)",
            ),
            ("(f - 2)", "(f -2)"),
        ],
        // The handlers, prompts and extents there are the call's again.
        &[
            DEFINITIONS,
            (
                "(define (kept fails)
                   (with-exception-handler (lambda (e) (list 'outer e))
                     (lambda ()
                       (list (ends (lambda ()
                                     (with-exception-handler (lambda (e) (raise 'again))
                                       (lambda ()
                                         (call-with-continuation-prompt
                                           (lambda () (extent 'in fails)))))))
                             (raise-continuable 'y)))))",
                "#<unspecified>",
            ),
            ("(kept breaks)", "(2 (outer y))"),
            (
                "(list (extent 'around (lambda () (list (ends (lambda () (extent 'in breaks))) 'on))) (noted))",
                "((2 on) (around))",
            ),
            (
                "(list (extent 'around (lambda () (list (ends (lambda () (extent 'in fails))) 'on))) (noted))",
                "((1 on) (around))",
            ),
            (
                "(begin (ends (lambda () (call-with-continuation-prompt fails)))
                        (ends (lambda () (call-with-continuation-prompt breaks)))
                        (abort-current-continuation (default-continuation-prompt-tag) list))",
                "error: no matching prompt tag",
            ),
        ],
        // And what it calls next finds none of the callback's.
        &[
            DEFINITIONS,
            (
                "(define (next fails)
                   (list (ends (lambda () (guard (e ((eq? e 'next) (note 'wrong))) (fails)))
                               'and
                               (lambda () (list (raise 'next))))
                         (ends (lambda () (call-with-continuation-prompt fails))
                               'and
                               (lambda ()
                                 (abort-current-continuation (default-continuation-prompt-tag) list)))
                         (ends (lambda () (extent 'kept fails))
                               'and
                               (lambda () (call/cc (lambda (c) (extent 'in (lambda () (c 1)))))))
                         (noted)))",
                "#<unspecified>",
            ),
            ("(next breaks)", "(1 1 0 (in))"),
            ("(next fails)", "(1 1 0 (in))"),
        ],
        // An error of its own is raised where it was called.
        &[
            DEFINITIONS,
            (
                "(list (guard (e (#t (list 'caught (error-object? e)))) (list (ends breaks #t))) 'after)",
                "((caught #t) after)",
            ),
            (
                "(with-exception-handler (lambda (e) 'not-mine)
                   (lambda ()
                     (guard (e (#t (list 'caught (noted))))
                       (extent 'out (lambda ()
                         (ends (lambda () (with-exception-handler (lambda (e) (note 'wrong)) breaks)) #t))))))",
                "(caught (out))",
            ),
            ("(list (ends breaks #t))", "error: the host's"),
            ("(f - 2)", "(f -2)"),
        ],
        // The form collects again once it has a panic behind it.
        &[
            DEFINITIONS,
            (
                "(begin (set! before (collections)) (ends breaks) (gc) (> (collections) before))",
                "#t",
            ),
            (
                "(begin (set! before (collections)) (ends breaks) (churn 100000) (> (collections) before))",
                "#t",
            ),
        ],
        // A panic that comes after one that was kept leaves its own extents.
        &[
            DEFINITIONS,
            (
                "(extent 'out (lambda () (ends (lambda () (extent 'kept breaks))) (list (panics))))",
                PANIC,
            ),
            ("(noted)", "(out)"),
            (
                "(extent 'out (lambda () (ends (lambda () (extent 'kept breaks))) (list (raise 'x))))",
                "error: unhandled exception: x",
            ),
            ("(noted)", "(out)"),
        ],
    ]);
}

/// A callback that jumps past the primitive leaves the extents on its way first, and
/// the prompts. Where the `after` thunk of one fails and the primitive goes on, the
/// program is in all of them still (#1610).
#[test]
fn a_callbacks_jump_that_fails_has_left_nothing() {
    const DEFINITIONS: (&str, &str) = (
        "(begin (define (fails) (list (raise 'x)))
                (define (breaks) (list (panics)))
                (define (once fails)
                  (let ((first #t))
                    (lambda ()
                      (note 'after)
                      (if first (begin (set! first #f) (fails))))))
                (define (leaving fails body)
                  (call/cc (lambda (k)
                    (extent-that-does (once fails) (lambda () (body (lambda () (k 'left)))))))))",
        "#<unspecified>",
    );
    holds_on_both(&[
        // The extent that ends next is the one the callback jumped out of, and not
        // the `parameterize` around it.
        &[
            DEFINITIONS,
            (
                "(define (parameter fails)
                   (let ((inside (call/cc (lambda (out)
                                   (parameterize ((p 'inner))
                                     (let ((ended (leaving fails ends)))
                                       (out (list ended (p)))))))))
                     (list inside (p) (noted))))",
                "#<unspecified>",
            ),
            ("(parameter fails)", "((1 inner) outer (after after))"),
            ("(parameter breaks)", "((2 inner) outer (after after))"),
        ],
        &[
            DEFINITIONS,
            (
                "(parameterize ((p 'inner)) (call/cc (lambda (k) (extent-that-does fails (lambda () (ends (lambda () (k 1))))))))",
                "error: unhandled exception: x",
            ),
            ("(p)", "outer"),
            (
                "(parameterize ((p 'inner)) (call/cc (lambda (k) (extent-that-does breaks (lambda () (ends (lambda () (k 1))))))))",
                PANIC,
            ),
            ("(p)", "outer"),
        ],
        &[
            DEFINITIONS,
            (
                "(define (prompt fails)
                   (list (leaving fails
                           (lambda (leave)
                             (call-with-continuation-prompt
                               (lambda ()
                                 (ends leave)
                                 (abort-current-continuation (default-continuation-prompt-tag)
                                                             (lambda () 'aborted))))))
                         (noted)))",
                "#<unspecified>",
            ),
            ("(prompt fails)", "(aborted (after after))"),
            ("(prompt breaks)", "(aborted (after after))"),
        ],
        // What the primitive calls next can make the same jump, and its own error
        // leaves the extent as any error there does.
        &[
            DEFINITIONS,
            (
                "(define (again fails)
                   (list (leaving fails (lambda (leave) (ends leave 'and leave))) (noted)))",
                "#<unspecified>",
            ),
            ("(again fails)", "(left (after after))"),
            ("(again breaks)", "(left (after after))"),
            (
                "(guard (e (#t (list 'caught (noted)))) (leaving breaks (lambda (leave) (ends leave #t))))",
                "(caught (after after))",
            ),
        ],
    ]);
}
