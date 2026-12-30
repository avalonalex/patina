//! Ctrl-C stops a tight loop (#701; `PRD/GC_PRD.md` §12, DESIGN Appendix F).
//!
//! A host posts `SIGNAL` through its interpreter's interrupt handle, from
//! another thread, as the REPL's SIGINT handler does from a signal handler.
//! The running evaluation raises a non-continuable `&interrupt` at its next
//! poll. The condition is not an error object (owner decision on #701,
//! 2026-10-13): `(patina interrupt)`'s `interrupt?` answers `#t` for it and
//! `error-object?` `#f`, so a guard that catches errors lets it through.
//! Unhandled, the evaluation answers an error whose diagnostic kind is
//! `interrupt`, which a script runner turns into exit status 130.

mod common;
use common::{tree_walker_interpreter, vm_interpreter};
use patina_core::{SlotVisitor, Trace, WeakRoots};
use patina_interpreter::{Backend, HeapConfig, Interpreter, InterruptHandle, event};
use patina_runtime::{DiagnosticKind, HasDiagnostic};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// How an evaluation ended.
#[derive(Debug, PartialEq)]
enum Outcome {
    /// Its value, written.
    Value(String),
    /// The interrupt, which nothing handled.
    Interrupted,
    /// Any other error.
    Error(String),
}

use Outcome::{Interrupted, Value};

fn outcome<E: HasDiagnostic + std::fmt::Display>(result: Result<String, E>) -> Outcome {
    match result {
        Ok(value) => Value(value),
        Err(e) if e.diagnostic().kind == DiagnosticKind::Interrupt => Interrupted,
        Err(e) => Outcome::Error(e.to_string()),
    }
}

/// Run `program` on `interp` while another thread posts `SIGNAL` to it
/// soon after it starts.
fn run_interrupted<B: Backend>(interp: &Interpreter<B>, program: &str) -> Outcome
where
    B::Error: HasDiagnostic,
{
    let handle = interp.interrupt_handle();
    let (finished, done) = std::sync::mpsc::channel::<()>();
    let poster = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        assert!(handle.post(event::SIGNAL), "the interpreter is alive");
        // A loop the interrupt does not stop never returns: end the run
        // rather than hang it.
        if done.recv_timeout(Duration::from_secs(60)).is_err() {
            eprintln!("the interrupt did not stop the program within 60 s");
            std::process::abort();
        }
    });
    let result = interp
        .eval_program(program)
        .map(|value| interp.display_tagged(value));
    finished.send(()).expect("the poster waits");
    poster.join().expect("the poster");
    outcome(result)
}

/// `program`, interrupted, on each backend.
fn on_both(program: &str) -> [(&'static str, Outcome); 2] {
    [
        ("vm", run_interrupted(&vm_interpreter(), program)),
        (
            "tree-walker",
            run_interrupted(&tree_walker_interpreter(), program),
        ),
    ]
}

/// Assert that `program`, interrupted, ends as `expected` on both backends.
fn assert_both(program: &str, expected: Outcome) {
    for (backend, outcome) in on_both(program) {
        assert_eq!(outcome, expected, "{backend}: {program}");
    }
}

/// DESIGN Appendix F's test: a self-tail loop that allocates nothing stops
/// with the condition. It passes a poll at every iteration, the loop's own
/// entry.
#[test]
fn a_tight_loop_stops_with_the_interrupt() {
    assert_both("(let loop () (loop))", Interrupted);
}

/// Loops of other shapes stop as well: one that calls primitives, one
/// through a global's self tail call, one that writes the heap, and one
/// beneath a thousand frames of non-tail recursion, which the interrupt
/// abandons. (Unbounded recursion abandoned that way overflows the
/// tree-walker's Rust stack whatever abandons it, #725.)
#[test]
fn other_loops_stop_too() {
    for program in [
        "(let loop ((i 0)) (loop (+ i 1)))",
        "(define (spin n) (if (< n 0) n (spin (+ n 1)))) (spin 0)",
        "(define v (make-vector 1 0))
         (let loop () (vector-set! v 0 (+ 1 (vector-ref v 0))) (loop))",
        "(define (deep n) (if (= n 1000) (let loop () (loop)) (+ 1 (deep (+ n 1)))))
         (deep 0)",
    ] {
        assert_both(program, Interrupted);
    }
}

/// `interrupt?` catches it, and the guard's body is abandoned.
#[test]
fn interrupt_p_catches_it() {
    assert_both(
        "(import (patina interrupt))
         (guard (e ((interrupt? e) 'stopped))
           (let loop () (loop)))",
        Value("stopped".into()),
    );
}

/// It is not an error object: a guard on `error-object?` lets it through to
/// the top level, as Racket's `exn:break` passes an `exn:fail?` handler.
#[test]
fn a_guard_on_errors_lets_it_through() {
    assert_both(
        "(guard (e ((error-object? e) 'swallowed))
           (let loop () (loop)))",
        Interrupted,
    );
    assert_both(
        "(import (patina interrupt))
         (guard (e (#t (list (error-object? e) (interrupt? e)
                             (file-error? e) (read-error? e))))
           (let loop () (loop)))",
        Value("(#f #t #f #f)".into()),
    );
}

/// A `guard` whose clauses decline handles a refused capture of the raise's
/// continuation while it makes one (#1346), and that handler is for nothing
/// else: an interrupt that lands there reaches the program too. The program
/// spends its time on such raises, and is interrupted again and again.
#[test]
fn a_guard_lets_it_through_while_it_captures() {
    fn check<B: Backend>(backend: &str, interp: &Interpreter<B>)
    where
        B::Error: HasDiagnostic,
    {
        for round in 0..40 {
            let outcome = run_interrupted(
                interp,
                "(define (spin)
                   (guard (outer ((number? outer) outer))
                     (guard (inner ((string? inner) inner))
                       (raise 1)))
                   (spin))
                 (spin)",
            );
            assert_eq!(outcome, Interrupted, "{backend}, round {round}");
        }
    }
    check("vm", &vm_interpreter());
    check("tree-walker", &tree_walker_interpreter());
}

/// It is raised non-continuably: a handler that returns raises a secondary
/// exception, as for any `raise`.
#[test]
fn it_is_not_continuable() {
    assert_both(
        "(import (patina interrupt))
         (guard (e ((interrupt? e) 'interrupt) (#t 'secondary))
           (with-exception-handler
             (lambda (e) 'returned)
             (lambda () (let loop () (loop)))))",
        Value("secondary".into()),
    );
}

/// The guard's escape unwinds the loop's dynamic extent: the after thunk
/// runs.
#[test]
fn the_after_thunks_run_on_the_way_out() {
    assert_both(
        "(import (patina interrupt))
         (define cleaned #f)
         (guard (e ((interrupt? e) cleaned))
           (dynamic-wind
             (lambda () #f)
             (lambda () (let loop () (loop)))
             (lambda () (set! cleaned #t))))",
        Value("#t".into()),
    );
}

/// One that nothing handles runs them too, as any error does that nothing
/// handles (#776), before the evaluation answers it.
#[test]
fn an_unhandled_one_runs_the_after_thunks() {
    fn check<B: Backend>(backend: &str, interp: &Interpreter<B>)
    where
        B::Error: HasDiagnostic,
    {
        let looping = "(define p (make-parameter 'old))
            (define log '())
            (parameterize ((p 'new))
              (dynamic-wind (lambda () #f)
                            (lambda () (let loop () (loop)))
                            (lambda () (set! log (cons (p) log)))))";
        assert_eq!(run_interrupted(interp, looping), Interrupted, "{backend}");
        let after = interp.eval_program("(list log (p))").unwrap();
        assert_eq!(interp.display_tagged(&after), "((new) old)", "{backend}");
    }
    check("vm", &vm_interpreter());
    check("tree-walker", &tree_walker_interpreter());
}

/// A second one ends the form there and then: an after thunk that never returns,
/// or that starts the form again, does not keep a program from being stopped.
#[test]
fn a_second_one_stops_the_after_thunks() {
    fn check<B: Backend>(backend: &str, interp: &Interpreter<B>, after: &str)
    where
        B::Error: HasDiagnostic,
    {
        let handle = interp.interrupt_handle();
        let (finished, done) = std::sync::mpsc::channel::<()>();
        let poster = std::thread::spawn(move || {
            for _ in 0..1200 {
                let waited = done.recv_timeout(Duration::from_millis(50));
                if waited != Err(std::sync::mpsc::RecvTimeoutError::Timeout) {
                    return;
                }
                handle.post(event::SIGNAL);
            }
            eprintln!("the interrupts did not stop the program within 60 s");
            std::process::abort();
        });
        let program = format!(
            "(define outer 'not-run)
             (define (forever) (let loop () (loop)))
             (dynamic-wind
               (lambda () #f)
               (lambda ()
                 (let ((k (call-with-current-continuation (lambda (k) k))))
                   (dynamic-wind (lambda () #f) forever (lambda () {after}))))
               (lambda () (set! outer 'run)))"
        );
        let result = interp
            .eval_program(&program)
            .map(|value| interp.display_tagged(value));
        finished.send(()).expect("the poster waits");
        poster.join().expect("the poster");
        // One posted since the evaluation ended.
        interp.take_interrupt();
        assert_eq!(outcome(result), Interrupted, "{backend} {after}");
        let outer = interp.eval_program("outer").unwrap();
        assert_eq!(
            interp.display_tagged(&outer),
            "not-run",
            "{backend} {after}"
        );
    }
    for after in ["(forever)", "(k k)"] {
        check("vm", &vm_interpreter(), after);
        check("tree-walker", &tree_walker_interpreter(), after);
    }
}

/// A loop a primitive runs, beneath a `NoGcScope`, where collections stay
/// deferred, still takes the interrupt: here `(test from-rust)`'s
/// `member`, which calls its comparator from Rust on a nested loop.
#[test]
fn a_nested_loop_takes_it_too() {
    assert_both(
        "(import (prefix (test from-rust) host:))
         (host:member 1 '(2) (lambda (a b) (let loop () (loop))))",
        Interrupted,
    );
    assert_both(
        "(import (patina interrupt) (prefix (test from-rust) host:))
         (guard (e ((interrupt? e) 'stopped))
           (host:member 1 '(2) (lambda (a b) (let loop () (loop)))))",
        Value("stopped".into()),
    );
}

/// A post while nothing runs stops the next evaluation at its start, and
/// only that one; the interpreter runs on after an interrupt, as after any
/// error that reaches the top level.
#[test]
fn a_post_between_evaluations_stops_the_next_only() {
    fn check<B: Backend>(backend: &str, interp: Interpreter<B>)
    where
        B::Error: HasDiagnostic,
    {
        let run = |program: &str| {
            outcome(
                interp
                    .eval_program(program)
                    .map(|value| interp.display_tagged(value)),
            )
        };
        assert!(interp.interrupt_handle().post(event::SIGNAL));
        assert_eq!(run("(define x 2) (+ x 1)"), Interrupted, "{backend}");
        assert_eq!(run("(define y 2) (+ y 1)"), Value("3".into()), "{backend}");
        assert_eq!(
            run_interrupted(&interp, "(let loop () (loop))"),
            Interrupted,
            "{backend}"
        );
        assert_eq!(run("(+ y 2)"), Value("4".into()), "{backend}");
    }
    check("vm", vm_interpreter());
    check("tree-walker", tree_walker_interpreter());
}

/// A post while nothing runs, cleared before the next evaluation, stops
/// nothing (#831): the evaluation answers its value. The first clear answers
/// that a signal was posted, and a second that none is. A collection posted
/// with the signal stays posted, and the next evaluation runs it.
#[test]
fn a_cleared_post_stops_nothing() {
    fn check<B: Backend>(backend: &str, interp: Interpreter<B>)
    where
        B::Error: HasDiagnostic,
    {
        let run = |program: &str| {
            outcome(
                interp
                    .eval_program(program)
                    .map(|value| interp.display_tagged(value)),
            )
        };
        assert!(!interp.take_interrupt(), "{backend}: nothing was posted");
        assert!(interp.interrupt_handle().post(event::SIGNAL));
        assert!(interp.take_interrupt(), "{backend}: the post is cleared");
        assert!(!interp.take_interrupt(), "{backend}: and cleared once");
        assert_eq!(run("(define x 2) (+ x 1)"), Value("3".into()), "{backend}");

        let before = interp.gc_stats().collections;
        assert!(
            interp
                .interrupt_handle()
                .post(event::SIGNAL | event::GC_MAJOR)
        );
        assert!(interp.take_interrupt(), "{backend}: the signal is cleared");
        assert_eq!(run("(+ x 2)"), Value("4".into()), "{backend}");
        assert!(
            interp.gc_stats().collections > before,
            "{backend}: the collection posted with it did not run"
        );
    }
    check("vm", vm_interpreter());
    check("tree-walker", tree_walker_interpreter());
}

/// Posts an interrupt while a collection traces it, if armed.
struct PostsWhenTraced {
    handle: InterruptHandle,
    armed: Cell<bool>,
}

impl Trace for PostsWhenTraced {
    fn trace<V: SlotVisitor + ?Sized>(&self, _visitor: &mut V) {
        if self.armed.take() {
            assert!(self.handle.post(event::SIGNAL), "the interpreter is alive");
        }
    }
}

/// An interrupt that comes while a collection makes room for a large
/// request may abandon the call before it is made again, as the
/// tree-walker does (5e.8, #1057). The next large request is a call of its
/// own, and has the collection it needs: a heap that is told it has had one
/// ends the process.
fn collects_after_an_interrupted_request<B: Backend>(interp: &Interpreter<B>) -> Outcome
where
    B::Error: HasDiagnostic,
{
    let run = |program: &str| {
        let result = interp.eval_program(program);
        outcome(result.map(|value| interp.display_tagged(value)))
    };
    let poster = Rc::new(RefCell::new(PostsWhenTraced {
        handle: interp.interrupt_handle(),
        armed: Cell::new(false),
    }));
    let heap = interp.backend().heap().clone();
    let roots = Box::new(WeakRoots::new(&poster));
    let _token = heap.borrow().root_set().register(roots);

    // 40 MiB of the 64, live at a collection, and then not. 8 that stay.
    run("(import (scheme base) (patina debug))
         (define kept (make-vector 1048576 0))
         (define table (make-vector 5242880 0))
         (gc)
         (set! table #f)");
    poster.borrow().armed.set(true);
    let interrupted = run("(vector-length (make-vector 4194304 0))");
    assert!(!poster.borrow().armed.get(), "the request collected");
    interp.take_interrupt();
    // 8 MiB of garbage in vectors too small to ask for room, beside as much
    // that is live, and a request for 45 MiB.
    let next = run("(do ((i 0 (+ i 1))) ((= i 1100)) (make-vector 1000 0))
         (vector-length (make-vector 5900000 0))");
    assert_eq!(next, Value("5900000".into()));
    interrupted
}

#[test]
fn a_request_after_an_interrupted_one_has_its_collection() {
    let mut config = HeapConfig::new();
    config.max_heap(64 << 20);
    collects_after_an_interrupted_request(&Interpreter::new_vm_with_config(&config));
    let tree_walker = Interpreter::new_tree_walker_with_config(&config);
    assert_eq!(
        collects_after_an_interrupted_request(&tree_walker),
        Interrupted
    );
}
