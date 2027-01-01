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
//! and the form goes on (#1607). The callback has left its extents then (#1608).

mod common;
#[path = "host_panics/random.rs"]
mod random;

use common::{tree_walker_interpreter, vm_interpreter};
use patina_core::{Cx, Value};
use patina_interpreter::{
    ApplyContext, Arity, Backend, EvalError, HeapConfig, HostPrimitives, Interpreter,
    InterruptHandle, PrimClass, PrimSpec, Step, event,
};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;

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

/// `(passes-on f)` calls `f` from Rust, and answers 0 or the call's error.
fn passes_on<'gc>(
    cx: &mut Cx<'gc>,
    context: &dyn ApplyContext,
    args: &[Value<'gc>],
) -> Result<Step<'gc>, EvalError> {
    context.apply_in(cx, args[0], &[])?;
    Ok(Step::Done(Value::fixnum(0)))
}

/// What a call from Rust that is no callback's came to, as `ends` says it.
fn ending<'gc, T>(call: impl FnOnce() -> Result<T, EvalError>) -> Result<Step<'gc>, EvalError> {
    Ok(Step::Done(Value::fixnum(
        match catch_unwind(AssertUnwindSafe(call)) {
            Ok(Ok(_)) => 0,
            Ok(Err(EvalError::ContinuationEscape)) => return Err(EvalError::ContinuationEscape),
            Ok(Err(_)) => 1,
            Err(_) => 2,
        },
    )))
}

/// `(evaluates datum environment)`, as `(ends f)`.
fn evaluates_from_rust<'gc>(
    cx: &mut Cx<'gc>,
    context: &dyn ApplyContext,
    args: &[Value<'gc>],
) -> Result<Step<'gc>, EvalError> {
    let (env, _) = cx
        .get_environment_specifier(args[1])
        .expect("an environment");
    ending(|| context.eval_expr(args[0].tagged(), &env))
}

/// `(loads 'name)`, as `(ends f)`, for the library `(name)`.
fn loads_from_rust<'gc>(
    cx: &mut Cx<'gc>,
    context: &dyn ApplyContext,
    args: &[Value<'gc>],
) -> Result<Step<'gc>, EvalError> {
    let name = [cx.get_symbol_name(args[0]).expect("a name").to_string()];
    ending(|| context.load_scheme_library(cx, &name))
}

/// `(calls-then-loads f 'name)` calls `f`, keeps to itself how that ended, and answers
/// 0 or the load's error. With a third argument it panics for the error.
fn calls_then_loads<'gc>(
    cx: &mut Cx<'gc>,
    context: &dyn ApplyContext,
    args: &[Value<'gc>],
) -> Result<Step<'gc>, EvalError> {
    ending(|| context.apply_in(cx, args[0], &[]))?;
    let name = [cx.get_symbol_name(args[1]).expect("a name").to_string()];
    let loaded = context.load_scheme_library(cx, &name);
    assert!(loaded.is_ok() || args.len() == 2, "a host's own");
    loaded?;
    Ok(Step::Done(Value::fixnum(0)))
}

fn never_resumed<'gc>(
    _: &mut Cx<'gc>,
    _: &dyn ApplyContext,
    _: Value<'gc>,
    _: Value<'gc>,
) -> Result<Step<'gc>, EvalError> {
    unreachable!("it asks for nothing")
}

type StepStart =
    for<'gc> fn(&mut Cx<'gc>, &dyn ApplyContext, &[Value<'gc>]) -> Result<Step<'gc>, EvalError>;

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
    for (name, arity, start) in [
        ("passes-on", 1, passes_on as StepStart),
        ("evaluates", 2, evaluates_from_rust),
        ("loads", 1, loads_from_rust),
    ] {
        (interp.register_resumable(&["host"], name, Arity::Exact(arity), start, never_resumed))
            .unwrap();
    }
    interp
        .register_resumable(
            &["host"],
            "calls-then-loads",
            Arity::Range(2, 3),
            calls_then_loads,
            never_resumed,
        )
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
        // Of two such calls, each as it ends.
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
            ("(noted)", "(first second outer)"),
            ("(second fails panics)", PANIC),
            ("(noted)", "(first second outer)"),
            ("(second panics fails)", PANIC),
            ("(noted)", "(first second outer)"),
            ("(second fails fails)", PANIC),
            ("(noted)", "(first second outer)"),
            ("(second panics list)", "(0)"),
            ("(noted)", "(first second outer)"),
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
            ("(noted)", "(in)"),
            (
                "(list (extent 'around (lambda () (list (ends (lambda () (extent 'in breaks))) 'on))) (noted))",
                "((2 on) (in around))",
            ),
            (
                "(list (extent 'around (lambda () (list (ends (lambda () (extent 'in fails))) 'on))) (noted))",
                "((1 on) (in around))",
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
            ("(next breaks)", "(1 1 0 (kept in))"),
            ("(next fails)", "(1 1 0 (kept in))"),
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
        // What comes after one that was kept leaves the extents that are open then.
        &[
            DEFINITIONS,
            (
                "(extent 'out (lambda () (ends (lambda () (extent 'kept breaks))) (list (panics))))",
                PANIC,
            ),
            ("(noted)", "(kept out)"),
            (
                "(extent 'out (lambda () (ends (lambda () (extent 'kept breaks))) (list (raise 'x))))",
                "error: unhandled exception: x",
            ),
            ("(noted)", "(kept out)"),
        ],
    ]);
}

/// The extents that a callback had opened are left when an error or a panic leaves
/// it, before the primitive sees either, as `guard` leaves them (#1608).
#[test]
fn a_callback_that_failed_has_left_its_extents() {
    const DEFINITIONS: (&str, &str) = (
        "(begin (define (fails) (list (raise 'x)))
                (define (breaks) (list (panics)))
                (define (notes) (list (note 'next)))
                (define (error-note e) (note (if (error-object? e) 'error e))))",
        "#<unspecified>",
    );
    holds_on_both(&[
        // The issue's.
        &[
            (
                "(list (ends (lambda () (parameterize ((p 'inner)) (list (raise 'x))))) (p))",
                "(1 outer)",
            ),
            (
                "(list (ends (lambda () (parameterize ((p 'inner)) (list (panics))))) (p))",
                "(2 outer)",
            ),
        ],
        // Innermost first, each once, before the primitive's next call and before
        // it goes on.
        &[
            DEFINITIONS,
            (
                "(define (both fails)
                   (list (ends (lambda () (extent 'a (lambda () (list (extent 'b fails)))))
                               'and
                               notes)
                         (noted)))",
                "#<unspecified>",
            ),
            ("(both fails)", "(0 (b a next))"),
            ("(both breaks)", "(0 (b a next))"),
            ("(both panics)", "(0 (b a next))"),
            // One that is being entered, or has been left, is not open.
            (
                "(list (ends (lambda () (dynamic-wind fails list (lambda () (note 'wrong))))) (noted))",
                "(1 ())",
            ),
            (
                "(list (ends (lambda () (extent 'over list) (fails))) (noted))",
                "(1 (over))",
            ),
        ],
        // A call inside a call leaves its own, and the outer one the rest.
        &[
            DEFINITIONS,
            (
                "(define (nested fails)
                   (list (ends (lambda ()
                                 (extent 'a (lambda ()
                                   (note (ends (lambda () (extent 'b fails))))
                                   (extent 'c fails)))))
                         (noted)))",
                "#<unspecified>",
            ),
            ("(nested fails)", "(1 (b 1 c a))"),
            ("(nested breaks)", "(2 (b 2 c a))"),
        ],
        // In the form's own order when nobody keeps the error.
        &[
            DEFINITIONS,
            (
                "(extent 'outer (lambda () (list (ends (lambda () (extent 'inner fails)) #t))))",
                "error: the host's",
            ),
            ("(noted)", "(inner outer)"),
            ("(p)", "outer"),
        ],
        // A thunk runs under the handlers of its own `dynamic-wind` call, which the
        // primitive's answer finds in effect again.
        &[
            DEFINITIONS,
            (
                "(define (handled fails)
                   (with-exception-handler (lambda (e) (note (list 'outer e)) 'back)
                     (lambda ()
                       (list (ends (lambda ()
                                     (with-exception-handler (lambda (e) (note 'wrong) 'inner)
                                       (lambda ()
                                         (with-exception-handler (lambda (e) (raise 'again))
                                           (lambda () (fails)))))
                                     1))
                             (raise-continuable 'y)
                             (noted)))))",
                "#<unspecified>",
            ),
            ("(handled breaks)", "(2 back ((outer y)))"),
            (
                "(with-exception-handler (lambda (e) (error-note e) 'back)
                   (lambda ()
                     (list (ends (lambda ()
                                   (extent-that-does (lambda () (note (raise-continuable 'thunk)))
                                                     breaks)))
                           (raise-continuable 'y)
                           (noted))))",
                "(2 back (thunk back y))",
            ),
            (
                "(list (ends (lambda ()
                               (with-exception-handler (lambda (e) (note (list 'its e)) 'own)
                                 (lambda ()
                                   (extent-that-does (lambda () (note (raise-continuable 'thunk)))
                                                     breaks)))))
                       (noted))",
                "(2 ((its thunk) own))",
            ),
        ],
        // The first error is the one that the primitive gets.
        &[
            DEFINITIONS,
            (
                "(extent 'outer (lambda ()
                   (list (ends (lambda () (extent 'rest (lambda () (extent-that-does fails (lambda () (car 1)))))))
                         (noted))))",
                "(1 (rest))",
            ),
            ("(noted)", "(outer)"),
            // A panic comes before an error, whichever was first, and a second one
            // stops the thunks of the call.
            (
                "(list (ends (lambda () (extent 'rest (lambda () (extent-that-does breaks fails)))))
                       (ends (lambda () (extent 'rest (lambda () (extent-that-does fails breaks)))))
                       (noted))",
                "(2 2 (rest rest))",
            ),
            (
                "(extent 'outer (lambda ()
                   (list (ends (lambda () (extent 'rest (lambda () (extent-that-does breaks breaks)))))
                         (noted)
                         (ends notes))))",
                "(2 () 0)",
            ),
            ("(noted)", "(next outer)"),
        ],
        // A thunk that jumps goes where it says: out of the call, whose error is
        // gone as one that `guard` was taking would be, or back into it.
        &[
            DEFINITIONS,
            (
                "(list (call/cc (lambda (c)
                         (extent 'around (lambda ()
                           (ends (lambda ()
                                   (extent 'rest (lambda ()
                                     (extent-that-does (lambda () (note 'jumps) (c 'out)) fails)))))))))
                       (noted)
                       (ends notes))",
                "(out (jumps rest around) 0)",
            ),
            ("(noted)", "(next)"),
            (
                "(list (call/cc (lambda (c) (ends (lambda () (extent-that-does (lambda () (c 'out)) breaks)))))
                       (raise-continuable 'y))",
                "error: unhandled exception: y",
            ),
            (
                "(list (call-with-continuation-prompt
                         (lambda ()
                           (ends (lambda ()
                                   (extent-that-does
                                     (lambda () (abort-current-continuation (default-continuation-prompt-tag) 5))
                                     fails))))
                         (default-continuation-prompt-tag)
                         list))",
                "((5))",
            ),
            (
                "(define (back fails)
                   (list (ends (lambda ()
                                 (let ((again (call/cc (lambda (c) c))))
                                   (if (procedure? again)
                                       (extent-that-does (lambda () (note 'jumps) (again 1)) fails)
                                       (extent 'back (lambda () (note 'over)))))))
                         (noted)))",
                "#<unspecified>",
            ),
            ("(back fails)", "(1 (jumps over back))"),
            ("(back breaks)", "(2 (jumps over back))"),
            ("(f - 2)", "(f -2)"),
        ],
    ]);
}

/// A call that ran out of stack has room for its thunks, and the primitive's answer
/// has the stack's limit where it was.
#[test]
fn a_callback_that_ran_out_of_stack_leaves_its_extents() {
    const DEEP: (&str, &str) = ("(define (deep) (+ 1 (deep)))", "#<unspecified>");
    const RUNS_OUT: (&str, &str) = (
        "(list (ends (lambda () (parameterize ((p 'inner)) (extent 'in (lambda () (deep)))))) (p) (noted))",
        "(1 outer (in))",
    );
    // Of 2 MiB, which the recursion fills at once.
    let mut vm = session(Interpreter::new_vm_with_config(
        HeapConfig::new().max_stack(2 << 20),
    ));
    holds(
        "VM",
        &mut vm,
        &[
            DEEP,
            RUNS_OUT,
            RUNS_OUT,
            // A thunk that runs out of it in its turn can catch that.
            (
                "(list (ends (lambda ()
                               (extent-that-does
                                 (lambda () (note (guard (e (#t 'caught)) (deep))))
                                 deep)))
                       (noted))",
                "(1 (caught))",
            ),
            ("(guard (e (#t (list 'caught))) (deep))", "(caught)"),
        ],
    );
}

/// An error that the primitive passes on is reported as one that no primitive was in
/// the way of: first, with those of the thunks since, in order.
#[test]
fn an_error_that_is_passed_on_keeps_what_came_after_it() {
    fn on<B: Backend + HostPrimitives>(backend: &str, interp: Interpreter<B>) {
        let mut interp = session(interp);
        for through in ["passes-on", "(lambda (f) (f))"] {
            let report = evaluates(
                &mut interp,
                &format!(
                    "(extent-that-does (lambda () (raise 'fourth))
                       (lambda ()
                         (list ({through} (lambda ()
                           (extent-that-does (lambda () (raise 'third))
                             (lambda ()
                               (extent-that-does (lambda () (raise 'second))
                                 (lambda () (list (raise 'first)))))))))))"
                ),
            );
            let lines: Vec<_> = (report.lines())
                .filter_map(|line| Some(line.split_once("unhandled exception: ")?.1))
                .collect();
            assert_eq!(
                lines,
                ["first", "second", "third", "fourth"],
                "on the {backend}, through {through}: {report}"
            );
        }
    }
    on("VM", vm_interpreter());
    on("tree-walker", tree_walker_interpreter());
}

/// What a primitive evaluates from Rust, or loads, is left like what it calls.
#[test]
fn code_that_a_primitive_ran_from_rust_has_left_its_extents() {
    let files = tempfile::tempdir().expect("a directory");
    for (name, body) in [
        ("fails", "(extent 'body (lambda () (raise 'x)))"),
        ("breaks", "(extent 'body (lambda () (list (panics))))"),
        ("outer", "(extent 'outer (lambda () (list (loads 'fails))))"),
        ("works", "(extent 'body (lambda () 1))"),
        // The first thunk that is run goes back into the body, which ends then.
        (
            "back",
            "(let ((again (call/cc (lambda (c) c))))
               (if (procedure? again)
                   (dynamic-wind (lambda () #f)
                                 (lambda () (raise 'x))
                                 (lambda () (extent 'jumps (lambda () 1)) (again 1)))
                   (extent 'over (lambda () 1))))",
        ),
        // From a callback of its own, which the jump leaves.
        (
            "back-from-a-call",
            "(let ((again (call/cc (lambda (c) c))))
               (if (procedure? again)
                   (dynamic-wind (lambda () #f)
                                 (lambda () (raise 'x))
                                 (lambda ()
                                   (ends (lambda () (again 1)))
                                   (extent 'wrong (lambda () 1))))
                   (extent 'over (lambda () 1))))",
        ),
        // A later form of the body to an earlier one.
        (
            "forms",
            "(call/cc (lambda (c) (keep! c) 1)))
             (define z (if (kept) (let ((k (kept))) (keep! #f) (extent 'jumps (lambda () (k 2)))) 3))
             (define w (extent 'last (lambda () 1))",
        ),
        ("keeps", "(call/cc (lambda (c) (keep! c) 1))"),
    ] {
        let library = format!(
            "(define-library ({name}) (import (scheme base) (host) (notes)) (export y)
               (begin (define y {body})))"
        );
        std::fs::write(files.path().join(format!("{name}.sld")), library).expect("a file");
    }
    let notes = "
        (define-library (notes) (import (scheme base)) (export extent noted keep! kept)
          (begin (define log '())
                 (define k #f)
                 (define (keep! c) (set! k c))
                 (define (kept) k)
                 (define (noted) (let ((l (reverse log))) (set! log '()) l))
                 (define (extent name thunk)
                   (dynamic-wind (lambda () #f) thunk (lambda () (set! log (cons name log)))))))";
    std::fs::write(files.path().join("notes.sld"), notes).expect("a file");
    const IMPORT: (&str, &str) = ("(import (notes))", "#<unspecified>");
    let sessions: &[Session] = &[
        &[
            IMPORT,
            (
                "(define (runs datum)
                   (noted)
                   (extent 'around (lambda ()
                     (list (evaluates datum (interaction-environment)) (p) (noted)))))",
                "#<unspecified>",
            ),
            ("(runs '(extent 'in (lambda () 1)))", "(0 outer (in))"),
            (
                "(runs '(parameterize ((p 'inner)) (extent 'in (lambda () (list (raise 'x))))))",
                "(1 outer (in))",
            ),
            (
                "(runs '(parameterize ((p 'inner)) (extent 'in (lambda () (list (panics))))))",
                "(2 outer (in))",
            ),
            // While it is expanded.
            ("(runs '(begin (import (fails)) 1))", "(1 outer (body))"),
            ("(runs '(begin (import (breaks)) 1))", "(2 outer (body))"),
            ("(runs '(import (fails)))", "(1 outer (body))"),
            ("(runs '(import (breaks)))", "(2 outer (body))"),
            ("(noted)", "(around)"),
        ],
        &[
            IMPORT,
            (
                "(define (loading name)
                   (noted)
                   (extent 'around (lambda ()
                     (parameterize ((p 'here)) (list (loads name) (p) (noted))))))",
                "#<unspecified>",
            ),
            ("(loading 'works)", "(0 here (body))"),
            ("(loading 'fails)", "(1 here (body))"),
            ("(loading 'breaks)", "(2 here (body))"),
            // A load inside a load: the outer one goes on.
            ("(loading 'outer)", "(0 here (body outer))"),
            // A thunk that jumps back into the body is followed there.
            ("(loading 'back)", "(1 here (jumps over))"),
            ("(loading 'back-from-a-call)", "(1 here (over))"),
            ("(loading 'forms)", "(0 here (jumps last))"),
            ("(noted)", "(around)"),
            ("(p)", "outer"),
        ],
        // `eval` is no such primitive. What its libraries had open is the form's.
        &[
            IMPORT,
            (
                "(define (import-in name)
                   (extent 'around (lambda ()
                     (list (eval (list 'import (list name)) (interaction-environment))))))",
                "#<unspecified>",
            ),
            ("(import-in 'fails)", "error: unhandled exception: x"),
            ("(noted)", "(body around)"),
            ("(import-in 'breaks)", PANIC),
            ("(noted)", "(body around)"),
            // And in a callback, the callback's. A jump goes where it did before.
            (
                "(list (call/cc (lambda (k)
                         (ends (lambda () (import-in 'breaks)))
                         (ends (lambda () (import-in 'fails)))
                         (k 'jumped)))
                       (noted))",
                "(jumped (body around body around))",
            ),
            // One back into a body that has been loaded in the callback stays in it.
            (
                "(let ((first #t))
                   (list (ends (lambda ()
                                 (import-in 'keeps)
                                 (if first (begin (set! first #f) ((kept) 2)))))
                         'on))",
                "(0 on)",
            ),
        ],
        // The handler that declined the first error is asked about the second.
        &[
            (
                "(define (after f name)
                   (call/cc (lambda (k)
                     (with-exception-handler
                       (lambda (e) (if (error-object? e) (k '(an error)) (raise-continuable e)))
                       (lambda () (list (calls-then-loads f name)))))))",
                "#<unspecified>",
            ),
            ("(after (lambda () (raise 'x)) 'missing)", "(an error)"),
            ("(after panics 'missing)", "(an error)"),
            ("(after (lambda () (raise 'y)) 'works)", "(0)"),
            (
                "(after (lambda () 1) 'fails)",
                "error: unhandled exception: x",
            ),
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

/// Posts an interrupt to the interpreter of [`interrupts_stop_a_call_as_they_stop_a_form`].
static INTERRUPT: Mutex<Option<InterruptHandle>> = Mutex::new(None);

fn interrupts<'gc>(_: &mut Cx<'gc>, _: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    let handle = INTERRUPT.lock().unwrap();
    assert!(handle.as_ref().expect("a handle").post(event::SIGNAL));
    Ok(Value::UNSPECIFIED)
}

/// One interrupt is an error like any other. A second one stops the thunks of the
/// call, and the form's own are still to run.
#[test]
fn interrupts_stop_a_call_as_they_stop_a_form() {
    fn on<B: Backend + HostPrimitives>(backend: &str, interp: Interpreter<B>) {
        let mut interp = session(interp);
        let spec = PrimSpec {
            f: interrupts,
            arity: Arity::Exact(0),
            class: PrimClass::Leaf,
        };
        (interp.register_primitive(&["interrupts"], "interrupt", spec)).unwrap();
        *INTERRUPT.lock().unwrap() = Some(interp.interrupt_handle());
        holds(
            backend,
            &mut interp,
            &[
                (
                    "(begin (import (interrupts))
                            (define (spin) (spin))
                            (define (interrupted) (interrupt) (spin))
                            (define (call last)
                              (ends (lambda () (extent 'rest (lambda ()
                                (extent-that-does last interrupted)))))))",
                    "#<unspecified>",
                ),
                (
                    "(list (call (lambda () (note 'last))) (noted))",
                    "(1 (last rest))",
                ),
                ("(list (call interrupted) (noted))", "(1 ())"),
                (
                    "(extent 'outer (lambda () (call interrupted) (list (raise 'x))))",
                    "error: unhandled exception: x",
                ),
                ("(noted)", "(outer)"),
                ("(guard (e (#t (list 'caught))) (interrupted))", "(caught)"),
            ],
        );
    }
    on("VM", vm_interpreter());
    on("tree-walker", tree_walker_interpreter());
}

/// Set, to a backend, where this test binary runs itself: an `exit` ends the process,
/// and the record of one that an error interrupted is the process's.
const EXITS: &str = "PATINA_TEST_HOST_PANICS_EXITS";

/// An `exit` in a thunk of a call that failed ends the process, once the extents
/// around the call are left too. The primitive has not had the error yet, so nobody
/// reports it, as nobody does where `guard` was to take it.
#[test]
fn an_exit_in_a_calls_thunk_ends_the_process() {
    const PROGRAM: &str = "
        (define (say x) (newline) (display x) (newline))
        (dynamic-wind (lambda () #f)
          (lambda ()
            (ends (lambda ()
                    (dynamic-wind (lambda () #f)
                      (lambda () (list (raise 'x)))
                      (lambda () (say '<thunk>) (exit 3)))))
            (say '<wrong>))
          (lambda () (say '<outer>)))";
    /// What errors, and whether the process is to end because it interrupted an
    /// `exit`.
    const INTERRUPTED: &[(&str, bool)] = &[
        ("(stopped)", true),
        ("(passes-on stopped)", true),
        ("(begin (ends stopped) (raise 'x))", false),
        ("(ends stopped #t fails)", false),
        // What a thunk keeps to itself after that is none of it.
        ("(extent-that-does keeps stopped)", true),
        (
            "(passes-on (lambda () (extent-that-does keeps stopped)))",
            true,
        ),
        (
            "(extent-that-does keeps (lambda () (passes-on stopped)))",
            true,
        ),
        (
            "(begin (ends (lambda () (extent-that-does keeps stopped))) (raise 'x))",
            false,
        ),
        // A panic takes the error's place.
        (
            "(begin (ends (lambda () (extent-that-does panics stopped))) (raise 'x))",
            false,
        ),
    ];
    fn exits<B: Backend + HostPrimitives>(interp: Interpreter<B>) {
        let mut interp = session(interp);
        interp
            .eval_program(
                "(define (fails) (list (raise 'y)))
                 (define (stopped) (extent-that-does fails (lambda () (exit 4))))
                 (define (keeps) (ends fails) (ends panics))",
            )
            .unwrap();
        for &(form, interrupted) in INTERRUPTED {
            let answer = evaluates(&mut interp, form);
            assert!(answer.starts_with("error"), "{form} answered {answer}");
            assert_eq!(
                patina_runtime::exit_status::exit_interrupted(),
                interrupted,
                "{form}: {answer}"
            );
        }
        let answer = evaluates(&mut interp, PROGRAM);
        unreachable!("answered {answer}");
    }
    match std::env::var(EXITS).as_deref() {
        Ok("VM") => exits(vm_interpreter()),
        Ok(_) => exits(tree_walker_interpreter()),
        Err(_) => {}
    }
    for backend in ["VM", "tree-walker"] {
        let this = std::env::current_exe().expect("this test binary");
        let child = std::process::Command::new(this)
            .env(EXITS, backend)
            .args([
                "--exact",
                "an_exit_in_a_calls_thunk_ends_the_process",
                "--nocapture",
                "--test-threads=1",
            ])
            .output()
            .expect("run this test");
        let said = String::from_utf8_lossy(&child.stdout);
        let errors = String::from_utf8_lossy(&child.stderr);
        assert_eq!(child.status.code(), Some(3), "{backend}: {said}\n{errors}");
        let said: Vec<_> = said.lines().filter(|line| line.starts_with('<')).collect();
        assert_eq!(said, ["<thunk>", "<outer>"], "{backend}");
    }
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

/// Such a jump has left extents of the primitive's own, which are not left again if the
/// primitive passes the failure on. What it had entered is the callback's to leave
/// (#1608).
#[test]
fn a_callbacks_jump_that_fails_leaves_each_extent_once() {
    const DEFINITIONS: (&str, &str) = (
        "(begin (define (fails) (list (raise 'x)))
                (define (breaks) (list (panics)))
                (define (jump through fails)
                  (extent 'around (lambda ()
                    (call/cc (lambda (k)
                      (extent-that-does (lambda () (note 'after) (fails))
                        (lambda () (extent 'inside (lambda ()
                          (list (through (lambda () (extent 'own (lambda () (k 1)))))))))))))))
                (define k #f)
                (define entering #f)
                (define (enter)
                  (extent 'entered (lambda ()
                    (dynamic-wind (lambda () (if entering (entering)))
                                  (lambda () (call/cc (lambda (c) (set! k c))))
                                  (lambda () (note 'wrong))))))
                (define (enters through fails)
                  (set! entering #f)
                  (enter)
                  (noted)
                  (set! entering fails)
                  (dynamic-wind
                    (lambda () (note 'into))
                    (lambda ()
                      (let ((answer (through (lambda () (extent 'own (lambda () (k 1)))))))
                        (list answer (noted))))
                    (lambda () (note 'around)))))",
        "#<unspecified>",
    );
    holds_on_both(&[
        // Passed on, as where no primitive is in the way.
        &[
            DEFINITIONS,
            ("(jump passes-on fails)", "error: unhandled exception: x"),
            ("(noted)", "(own inside after around)"),
            ("(jump passes-on breaks)", PANIC),
            ("(noted)", "(own inside after around)"),
            (
                "(jump (lambda (f) (f)) fails)",
                "error: unhandled exception: x",
            ),
            ("(noted)", "(own inside after around)"),
            ("(p)", "outer"),
        ],
        // Or through a call from Rust around that one, which keeps it.
        &[
            DEFINITIONS,
            (
                "(list (ends (lambda () (jump passes-on fails))) (noted))",
                "(1 (own inside after around))",
            ),
            (
                "(list (ends (lambda () (jump passes-on breaks))) (noted))",
                "(2 (own inside after around))",
            ),
        ],
        // Kept: in effect again, and left as they end.
        &[
            DEFINITIONS,
            (
                "(define (kept fails)
                   (let ((first #t))
                     (list (jump ends (lambda () (if first (begin (set! first #f) (fails)))))
                           (noted))))",
                "#<unspecified>",
            ),
            (
                "(kept fails)",
                "((1) (own inside after inside after around))",
            ),
            (
                "(kept breaks)",
                "((2) (own inside after inside after around))",
            ),
        ],
        // What was entered is left, and what was left for it is in effect again.
        &[
            DEFINITIONS,
            ("(enters ends fails)", "(1 (into own around entered))"),
            ("(noted)", "(around)"),
            ("(enters ends breaks)", "(2 (into own around entered))"),
            ("(noted)", "(around)"),
            ("(enters passes-on fails)", "error: unhandled exception: x"),
            ("(noted)", "(into own around entered)"),
            ("(enters passes-on breaks)", PANIC),
            ("(noted)", "(into own around entered)"),
        ],
        // A panic of the primitive's own for either is the failure passed on.
        &[
            DEFINITIONS,
            ("(jump (lambda (f) (ends f #f)) fails)", PANIC),
            ("(noted)", "(own inside after around)"),
            ("(jump (lambda (f) (ends f #f)) breaks)", PANIC),
            ("(noted)", "(own inside after around)"),
        ],
        // What fails later has extents of its own, in the primitive's next call back or
        // in the same form.
        &[
            DEFINITIONS,
            (
                "(define (once fails)
                   (let ((first #t)) (lambda () (if first (begin (set! first #f) (fails))))))",
                "#<unspecified>",
            ),
            (
                "(jump (lambda (f) (ends f #f (lambda () (extent 'next breaks)))) (once breaks))",
                PANIC,
            ),
            ("(noted)", "(own inside after next inside after around)"),
            (
                "(jump (lambda (f) (calls-then-loads f 'nowhere #f)) (once breaks))",
                PANIC,
            ),
            ("(noted)", "(own inside after inside after around)"),
            (
                "(begin (jump ends (once breaks)) (noted) (extent 'later (lambda () (list (panics)))))",
                PANIC,
            ),
            ("(noted)", "(later)"),
        ],
    ]);
}

/// A continuation that a thunk captured while a form was left ends the form that
/// resumes it. One that was captured while a callback was left has no primitive to
/// return to.
#[test]
fn what_is_left_of_leaving_can_be_resumed() {
    const AGAIN: (&str, &str) = (
        "(define (again) (let ((c k)) (set! k #f) (if c (c 1) 'spent)))",
        "#<unspecified>",
    );
    const LEFT: (&str, &str) = (
        "(define (left fails)
           (extent-that-does (lambda () (note 'out))
             (lambda ()
               (extent-that-does
                 (lambda () (call/cc (lambda (c) (set! k c))) (note 'in))
                 (lambda () (list (fails)))))))",
        "#<unspecified>",
    );
    holds_on_both(&[
        &[
            AGAIN,
            LEFT,
            ("(left (lambda () (car 1)))", "error: car expects a pair"),
            ("(noted)", "(in out)"),
            ("(list 'one (again))", "#<unspecified>"),
            ("(noted)", "(in out)"),
            ("(list 'two (again))", "(two spent)"),
            ("(left panics)", PANIC),
            ("(noted)", "(in out)"),
            ("(list 'one (again))", "#<unspecified>"),
            ("(noted)", "(in out)"),
            ("(f - 2)", "(f -2)"),
        ],
        &[
            AGAIN,
            LEFT,
            (
                "(list (ends (lambda () (left (lambda () (car 1))))) (noted))",
                "(1 (in out))",
            ),
            (
                "(list 'one (again))",
                "error: returned after the primitive had",
            ),
            ("(noted)", "(in out)"),
            (
                "(list (ends (lambda () (left panics))) (noted))",
                "(2 (in out))",
            ),
            (
                "(list 'one (again))",
                "error: returned after the primitive had",
            ),
            ("(noted)", "(in out)"),
            ("(f - 2)", "(f -2)"),
        ],
        // The handlers there were at the primitive's call are asked about that.
        &[
            AGAIN,
            (
                "(guard (e (#t (note 'handled)))
                   (list (ends (lambda ()
                     (extent-that-does
                       (lambda () (call/cc (lambda (c) (set! k c))) (note 'in))
                       panics)))))",
                "(2)",
            ),
            ("(noted)", "(in)"),
            ("(list 'one (again))", "handled"),
            ("(noted)", "(in handled)"),
        ],
        // And none that the call back had installed, which is over (#1614).
        &[
            AGAIN,
            (
                "(define (own fails)
                   (list (ends (lambda ()
                     (call/cc (lambda (out)
                       (with-exception-handler
                         (lambda (e) (note 'own) (if (eq? e 'q) 0 (out 0)))
                         (lambda ()
                           (extent-that-does
                             (lambda () (call/cc (lambda (c) (set! k c))) (note 'in))
                             fails)))))))))",
                "#<unspecified>",
            ),
            ("(own panics)", "(2)"),
            ("(noted)", "(in)"),
            (
                "(list 'one (again))",
                "error: returned after the primitive had",
            ),
            ("(noted)", "(in)"),
            ("(own (lambda () (raise 'q)))", "(1)"),
            ("(noted)", "(own in)"),
            (
                "(list 'one (again))",
                "error: returned after the primitive had",
            ),
            ("(noted)", "(in)"),
        ],
        // All the call back's extents are left by then, and not those around the call.
        &[
            AGAIN,
            LEFT,
            (
                "(extent 'around (lambda ()
                   (guard (e (#t (note 'handled)))
                     (list (ends (lambda () (extent 'outer (lambda () (left panics)))))))))",
                "(2)",
            ),
            ("(noted)", "(in out outer around)"),
            ("(list 'one (again))", "handled"),
            ("(noted)", "(in out outer handled around)"),
            (
                "(extent 'around (lambda ()
                   (guard (e (#t (note 'handled)))
                     (list (ends (lambda () (extent-that-does panics (lambda () (left panics)))))))))",
                "(2)",
            ),
            ("(noted)", "(in out around)"),
            ("(list 'one (again))", PANIC),
            ("(noted)", "(in out around)"),
            ("(f - 2)", "(f -2)"),
        ],
        // A handler is asked after that, and by a thunk only if it is around its extent.
        &[
            AGAIN,
            LEFT,
            (
                "(define (asking name thunk)
                   (call/cc (lambda (out)
                     (with-exception-handler (lambda (e) (note name) (out name)) thunk))))",
                "#<unspecified>",
            ),
            (
                "(asking 'asked (lambda () (list (ends (lambda () (left panics))))))",
                "(2)",
            ),
            ("(noted)", "(in out)"),
            ("(list 'one (again))", "asked"),
            ("(noted)", "(in out asked)"),
            (
                "(asking 'asked (lambda ()
                   (list (ends (lambda ()
                     (extent-that-does (lambda () (if k (note 'last) (car 1)))
                       (lambda () (asking 'own (lambda () (left panics))))))))))",
                "(2)",
            ),
            ("(noted)", "(in out last)"),
            ("(list 'one (again))", "asked"),
            ("(noted)", "(in out asked)"),
        ],
        // Nor is one around an extent that the call back's jump had entered.
        &[
            AGAIN,
            (
                "(begin
                   (define entering #f)
                   (define into #f)
                   (define (asking name thunk)
                     (call/cc (lambda (out)
                       (with-exception-handler (lambda (e) (note name) (out name)) thunk))))
                   (define (enter)
                     (extent-that-does
                       (lambda () (if entering (call/cc (lambda (c) (set! k c)))) (note 'entered))
                       (lambda ()
                         (dynamic-wind (lambda () (if entering (panics)))
                                       (lambda () (call/cc (lambda (c) (set! into c))))
                                       (lambda () #f))))))",
                "#<unspecified>",
            ),
            ("(begin (asking 'first enter) (noted))", "(entered)"),
            ("(set! entering #t)", "#<unspecified>"),
            (
                "(asking 'asked (lambda () (list (ends (lambda () (into 1))))))",
                "(2)",
            ),
            ("(noted)", "(entered)"),
            ("(list 'one (again))", "asked"),
            ("(noted)", "(entered asked)"),
        ],
    ]);
}

/// The same by a delimited continuation, which brings it under the handlers and into
/// the extents where it is called (#1614). On the VM: the tree-walker refuses the call
/// of one that was captured in a call back (`escape_from_primitive.rs`).
#[test]
fn what_is_left_of_leaving_can_be_called_elsewhere() {
    holds(
        "VM",
        &mut session(vm_interpreter()),
        &[
            (
                "(begin
                   (define (again) (let ((c k)) (set! k #f) (c 1)))
                   (define t (make-continuation-prompt-tag))
                   (define (delimited f) (call-with-continuation-prompt f t))
                   (define (grab) (call-with-composable-continuation (lambda (c) (set! k c)) t))
                   (define (left)
                     (list (ends (lambda ()
                       (extent 'outer (lambda ()
                         (call/cc (lambda (out)
                           (with-exception-handler (lambda (e) (note 'own) (out 0))
                             (lambda ()
                               (extent-that-does (lambda () (grab) (note 'in)) panics)))))))))))
                   (define (handling f) (guard (e (#t (note 'dead))) (f))))",
                "#<unspecified>",
            ),
            ("(delimited left)", "(2)"),
            ("(noted)", "(in outer)"),
            (
                "(extent 'around (lambda ()
                   (call/cc (lambda (out)
                     (with-exception-handler (lambda (e) (note 'asked) (out 'there)) again)))))",
                "there",
            ),
            ("(noted)", "(in outer asked around)"),
            ("(handling (lambda () (delimited left)))", "(2)"),
            ("(noted)", "(in outer)"),
            (
                "(extent 'around (lambda ()
                   (call/cc (lambda (out)
                     (with-exception-handler (lambda (e) (note 'asked) (out 'there)) again)))))",
                "there",
            ),
            ("(noted)", "(in outer asked around)"),
            ("(f - 2)", "(f -2)"),
        ],
    );
}

/// A callback's prompts are gone with its frames, also those outside the extents that
/// are left (#1608).
#[test]
fn a_callbacks_prompts_are_gone_in_its_thunks() {
    holds_on_both(&[&[
        (
            "(define (aborts fails)
               (ends (lambda ()
                 (call-with-continuation-prompt
                   (lambda ()
                     (extent-that-does
                       (lambda ()
                         (note 'after)
                         (abort-current-continuation (default-continuation-prompt-tag)
                                                     (lambda () (note 'landed))))
                       (lambda () (list (fails)))))))))",
            "#<unspecified>",
        ),
        (
            "(list (aborts (lambda () (raise 'x))) (noted))",
            "(1 (after))",
        ),
        ("(list (aborts panics) (noted))", "(2 (after))"),
    ]]);
}

/// A prompt that an `after` thunk opens, as its last call, is its own. An abort to it
/// stays inside what the primitive called or evaluated (#1618).
#[test]
fn an_after_thunk_may_abort_to_its_own_prompt() {
    const ABORTS: &str = "(call-with-continuation-prompt
                            (lambda ()
                              (abort-current-continuation (default-continuation-prompt-tag) 3))
                            (default-continuation-prompt-tag)
                            (lambda (x) (note x)))";
    fn on<B: Backend + HostPrimitives>(backend: &str, interp: Interpreter<B>) {
        let mut interp = session(interp);
        for (fails, ended) in [("(list (raise 'x))", 1), ("(list (panics))", 2), ("5", 0)] {
            let leaves = format!("(extent-that-does (lambda () {ABORTS}) (lambda () {fails}))");
            for form in [
                format!("(ends (lambda () {leaves}))"),
                format!("(evaluates '{leaves} (interaction-environment))"),
            ] {
                let answer = evaluates(&mut interp, &format!("(list {form} (noted))"));
                assert_eq!(answer, format!("({ended} (3))"), "{form} on the {backend}");
            }
        }
        // As the last call of what is evaluated.
        let answer = evaluates(
            &mut interp,
            &format!("(list (evaluates '{ABORTS} (interaction-environment)) (noted))"),
        );
        assert_eq!(answer, "(0 (3))", "on the {backend}");
    }
    on("VM", vm_interpreter());
    on("tree-walker", tree_walker_interpreter());
}
