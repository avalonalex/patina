//! The switches that are for tests (#1441), and the size of the code that is
//! made.

use super::calls::{evaluate, interpreter};
use super::*;
use crate::VmBackend;
use patina_core::GC_CHECK;

/// `PATINA_JIT_STOP`: so many bodies are compiled, and no more.
#[test]
fn a_machine_stops_after_so_many_bodies() {
    let some = |stop| Switches {
        stop: Some(stop),
        ..Mode::Eager.into()
    };
    let forms = "(define (f x) (car x)) (define (g x) (cons x x)) (f (g 1)) (g (f '(2)))";
    for stop in [1, 3, 1_000] {
        let Some(interpreter) = interpreter(VmBackend::new(), some(stop)) else {
            return;
        };
        assert_eq!(evaluate(&interpreter, forms), "(2 . 2)");
        let machine = interpreter.backend().machine();
        let machine = machine.borrow();
        let bodies = machine.jit.as_ref().unwrap().sizes.len() as u64;
        assert!(if stop == 1_000 {
            bodies > 5
        } else {
            bodies == stop
        });
    }
}

/// `PATINA_JIT_EXIT`: compiled code leaves far more often than it does by
/// itself, at instructions of every kind that it has, and the answers stay.
#[test]
fn compiled_code_leaves_as_often_as_it_is_told() {
    let program = "
        (define v (make-vector 3 1))
        (define port (open-output-string))
        (define (sum l) (if (pair? l) (+ (sum (cdr l)) (car l)) 0))
        (define (loop n x)
          (vector-set! v 1 x)
          (write-char #\\x port)
          (if (< n 1) (vector-ref v 1) (loop (- n 1) (* x 1.5))))
        (define (again n) (if (= n 0) '() (cons (cons n (loop 3 1.)) (again (- n 1)))))
        (let ((l (again 40))) (list (sum (map car l)) (cdar l)
          (string-length (get-output-string port))))";
    let mut counts = Vec::new();
    let mut seen = Vec::new();
    // Many, since a loop falls in step with some of them.
    for every in 0..=30 {
        let switches = Switches {
            exit_every: (every > 0).then_some(every),
            ..Mode::Eager.into()
        };
        let Some(interpreter) = interpreter(VmBackend::new(), switches) else {
            return;
        };
        let machine = interpreter.backend().machine();
        let record = |left| machine.borrow().jit.as_ref().unwrap().left_at.replace(left);
        record(Some(Vec::new()));
        assert_eq!(
            evaluate(&interpreter, program),
            "(820 3.375 160)",
            "{every}"
        );
        let left = record(None).unwrap();
        counts.push(left.len());
        seen.extend(left);
    }
    // After each, the interpreter goes on to the next call.
    assert!(
        5 * counts[0] < counts[30] && counts[30] < counts[1],
        "{counts:?}"
    );
    const KINDS: [&str; 12] = [
        "Add",
        "SubImm",
        "Mul",
        "Cons",
        "Car",
        "Cdr",
        "VectorRef",
        "VectorSet",
        "TestJumpUnless",
        "Call",
        "TailCall",
        "Return",
    ];
    for kind in KINDS {
        let name = format!("{kind} {{");
        assert!(
            seen.iter().any(|at| at.starts_with(&name)),
            "never left at a {kind}"
        );
    }
}

/// The instructions of the machine that ten small procedures come to. More of
/// them is slower code, which no other test would see. Where they are fewer, or
/// more for a good reason, change the figure here.
///
/// In the build that is shipped, since a check build's code has the checks. And
/// on arm64 alone, whose instructions are all of one length, and which the
/// processor's options do not change here.
#[test]
fn small_procedures_come_to_so_many_instructions() {
    const PROCEDURES: [(&str, &str, &str, usize); 10] = [
        (
            "fib",
            "4",
            "(define (fib n) (if (< n 2) n (+ (fib (- n 1)) (fib (- n 2)))))",
            406,
        ),
        (
            "tak",
            "3 2 1",
            "(define (tak x y z)
            (if (not (< y x)) z (tak (tak (- x 1) y z) (tak (- y 1) z x) (tak (- z 1) x y))))",
            548,
        ),
        (
            "count",
            "4",
            "(define (count n) (if (= n 0) 'done (count (- n 1))))",
            127,
        ),
        (
            "len",
            "'(1 2) 0",
            "(define (len l n) (if (pair? l) (len (cdr l) (+ n 1)) n))",
            104,
        ),
        (
            "copy",
            "'(1 2)",
            "(define (copy l) (if (pair? l) (cons (car l) (copy (cdr l))) '()))",
            114,
        ),
        (
            "fill",
            "v 2 0",
            "(define (fill v i x) (if (< i 0) v (begin (vector-set! v i x) (fill v (- i 1) x))))",
            101,
        ),
        (
            "sum",
            "v 2 0",
            "(define (sum v i s) (if (< i 0) s (sum v (- i 1) (+ s (vector-ref v i)))))",
            229,
        ),
        (
            "poly",
            "2.",
            "(define (poly x) (+ 1.5 (* x (- (* x 2.5) 0.5))))",
            164,
        ),
        ("adder", "4", "(define (adder n) (lambda (x) (+ x n)))", 34),
        (
            "name",
            "'a",
            "(define (name x) (string-append (symbol->string x) \"!\"))",
            62,
        ),
    ];
    let Some(interpreter) = interpreter(VmBackend::new(), Mode::Eager) else {
        return;
    };
    if GC_CHECK || !cfg!(target_arch = "aarch64") {
        return;
    }
    evaluate(&interpreter, "(define v (make-vector 3 1))");
    let machine = interpreter.backend().machine();
    let found = PROCEDURES.map(|(name, args, define, _)| {
        evaluate(&interpreter, &format!("{define} ({name} {args})"));
        // The procedure is compiled last, when it is called.
        let machine = machine.borrow();
        let sizes = &machine.jit.as_ref().unwrap().sizes;
        (name, sizes.last().unwrap() / 4)
    });
    let pinned = PROCEDURES.map(|(name, _, _, size)| (name, size));
    assert_eq!(found, pinned);
}
