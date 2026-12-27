//! Code nested deeply runs, or is refused with an error a program can catch,
//! on both backends. It never aborts the process (#617).
//!
//! Every stage between the reader and a backend walked code by recursing on
//! it, a native frame or more per level and no check, so code nested about
//! 1,000 deep overflowed the main thread's 8 MiB and aborted the process, and
//! on a 2 MiB thread nested `let` aborted from 243 levels. The walks now move
//! to a new stack segment when theirs runs low
//! (`patina_core::walk::ensure_sufficient_stack`), and the desugarer refuses a
//! form nested past `patina_core::walk::MAX_FORM_DEPTH`.
//!
//! The programs are generated, not checked in. Each runs on a thread with a
//! 2 MiB stack, the size `std::thread::spawn` gives a thread, set here rather
//! than left to the harness: an overflow aborts the whole test binary instead
//! of failing one test, which is also why these tests have a binary of their
//! own.
//!
//! The shapes no macro expands run 1,000 deep. `let`, `cond` and `and` run
//! 400 deep, past the 243 that aborted: expanding a macro copies what it
//! substitutes, so their cost grows with the square of their depth, and 1,000
//! nested `let`s take seconds even in a release build.

mod common;
use common::{try_eval_program_tree_walker, try_eval_program_vm};

/// The stack each test runs on.
const STACK: usize = 2 * 1024 * 1024;

/// A shape of nesting: what opens a level, what closes it, and the innermost
/// expression.
struct Shape {
    name: &'static str,
    open: &'static str,
    close: &'static str,
    innermost: &'static str,
}

const LET: Shape = Shape {
    name: "let",
    open: "(let ((a 1)) ",
    close: ")",
    innermost: "a",
};
const COND: Shape = Shape {
    name: "cond",
    open: "(cond (#t ",
    close: "))",
    innermost: "1",
};
const AND: Shape = Shape {
    name: "and",
    open: "(and #t ",
    close: ")",
    innermost: "1",
};
const THUNK: Shape = Shape {
    name: "thunk",
    open: "((lambda () ",
    close: "))",
    innermost: "1",
};
const LAMBDA: Shape = Shape {
    name: "lambda",
    open: "((lambda (a) ",
    close: ") 1)",
    innermost: "a",
};
const BEGIN: Shape = Shape {
    name: "begin",
    open: "(begin ",
    close: ")",
    innermost: "1",
};
const PLUS: Shape = Shape {
    name: "plus",
    open: "(- 2 ",
    close: ")",
    innermost: "1",
};
const IF: Shape = Shape {
    name: "if",
    open: "(if #t ",
    close: " 0)",
    innermost: "1",
};

/// The shapes a macro expands, at the depth they run here.
const EXPANDED: [&Shape; 3] = [&LET, &COND, &AND];

/// The shapes nothing expands but the desugarer's core forms.
const CORE: [&Shape; 5] = [&THUNK, &LAMBDA, &BEGIN, &PLUS, &IF];

/// A program whose one expression is `shape` nested `depth` deep. Inside a
/// call, so that a `begin` is an expression's and not spliced into the top
/// level, where nesting it is no nesting at all.
fn nested(shape: &Shape, depth: usize) -> String {
    format!(
        "(import (scheme base))\n(values {}{}{})",
        shape.open.repeat(depth),
        shape.innermost,
        shape.close.repeat(depth)
    )
}

/// A program that builds a datum nested `depth` deep with `quotation` and
/// measures it, without asking `write` to traverse it.
fn measured(quotation: &str, innermost: &str, depth: usize) -> String {
    format!(
        "(import (scheme base))\n\
         (let loop ((x {quotation}{}{innermost}{}) (n 0))\n\
           (if (pair? x) (loop (car x) (+ n 1)) (list n x)))",
        "(".repeat(depth),
        ")".repeat(depth)
    )
}

/// Run `test` on a thread with a [`STACK`]-sized stack.
fn on_small_stack(test: impl FnOnce() + Send + 'static) {
    let handle = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(test)
        .expect("spawn");
    if let Err(panic) = handle.join() {
        std::panic::resume_unwind(panic);
    }
}

/// `program`'s value on each backend, or its error.
fn on_both_backends(program: &str) -> [(&'static str, Result<String, String>); 2] {
    [
        ("vm", try_eval_program_vm(program)),
        ("tree-walker", try_eval_program_tree_walker(program)),
    ]
}

fn assert_runs(program: &str, expected: &str, case: &str) {
    for (backend, outcome) in on_both_backends(program) {
        assert_eq!(outcome.as_deref(), Ok(expected), "{case} on the {backend}");
    }
}

#[test]
fn code_that_nested_past_the_old_stack_limit_runs_on_a_small_stack() {
    on_small_stack(|| {
        for (shapes, depth) in [(&EXPANDED[..], 400), (&CORE[..], 1_000)] {
            for shape in shapes {
                let case = format!("{} nested {depth} deep", shape.name);
                assert_runs(&nested(shape, depth), "1", &case);
            }
        }
    });
}

#[test]
fn code_nested_just_short_of_the_limit_compiles_runs_and_is_dropped() {
    // Every tree a stage builds is as deep as this, and dropping one recursed
    // a level at a time with nothing to grow the stack: an unoptimized build
    // overflowed 2 MiB here until each tree's `Drop` checked.
    on_small_stack(|| {
        let depth = patina_core::walk::MAX_FORM_DEPTH - 10;
        assert_runs(&nested(&IF, depth), "1", &format!("if nested {depth} deep"));
    });
}

#[test]
fn a_quasiquote_template_nested_deeply_builds_its_datum() {
    on_small_stack(|| {
        assert_runs(&measured("`", "a", 5_000), "(5000 a)", "a template");
        assert_runs(
            &measured("`", ",(+ 1 1)", 5_000),
            "(5000 2)",
            "a template with an unquote",
        );
    });
}

#[test]
fn quoted_data_is_not_held_to_the_depth_of_code() {
    on_small_stack(|| {
        assert_runs(&measured("'", "a", 100_000), "(100000 a)", "a quoted datum");
    });
}

#[test]
fn a_cond_of_many_clauses_runs_on_a_small_stack() {
    // The clauses nest only once `cond` has expanded into `if`s, one inside
    // the next's alternative.
    on_small_stack(|| {
        let clauses: String = (1..=500).map(|i| format!("((= x {i}) {i}) ")).collect();
        let program = format!("(import (scheme base))\n(define x 500)\n(cond {clauses}(else 0))");
        assert_runs(&program, "500", "a cond of 500 clauses");
    });
}

/// Code past two of the VM's 16-bit counts (#1412), neither of which
/// Patina's language has. A procedure of 65,792 constants loads each: the VM
/// loaded the first for the 65,537th. One that needs more registers than a
/// frame of the VM has is refused by an error a program catches, where it
/// gave one register to two values and panicked; the tree-walker, which has
/// no registers, runs it.
#[test]
fn a_procedure_past_a_16_bit_count_runs_or_is_refused() {
    let rows: String = (0..257)
        .map(|row| {
            let strings: String = (0..256)
                .map(|i| format!(" \"{}\"", row * 256 + i))
                .collect();
            format!(" (list{strings})")
        })
        .collect();
    let constants = format!(
        "(import (scheme base))
         (define (f) (list{rows}))
         (define r (f))
         (list (car (car r)) (car (list-ref r 256)) (list-ref (list-ref r 256) 255))"
    );
    let operands = "(import (scheme base) (scheme eval) (scheme repl))
         (define form (list 'lambda '() (cons '+ (make-list 65540 1))))
         (guard (e ((error-object? e) 'refused))
           ((eval form (interaction-environment))))";
    on_small_stack(move || {
        assert_runs(&constants, "(\"0\" \"65536\" \"65791\")", "constants");
        let [vm, tree_walker] = on_both_backends(operands);
        assert_eq!(vm.1.as_deref(), Ok("refused"), "{}", vm.0);
        assert_eq!(tree_walker.1.as_deref(), Ok("65540"), "{}", tree_walker.0);
    });
}

/// `(guard … (eval <form> …))`: what a program sees of `form`, a `let` nested
/// `depth` deep that it builds at run time.
fn evaluated(depth: usize) -> String {
    format!(
        "(import (scheme base) (scheme eval))\n\
         (define (nest n)\n\
           (if (= n 0) 'a (list 'let '((a 1)) (nest (- n 1)))))\n\
         (guard (e ((error-object? e) (list 'refused (error-object-message e))))\n\
           (eval (nest {depth}) (environment '(scheme base))))"
    )
}

#[test]
fn code_nested_past_the_limit_is_refused_with_an_error_a_program_catches() {
    on_small_stack(|| {
        for depth in [10_000, 100_000] {
            for (backend, outcome) in on_both_backends(&evaluated(depth)) {
                let value = outcome.unwrap_or_else(|error| {
                    panic!("{depth} on the {backend}: the refusal was not caught: {error}")
                });
                assert!(
                    value.starts_with("(refused ") && value.contains("nested too deeply"),
                    "{depth} on the {backend}: {value}"
                );
            }
        }
    });
}

#[test]
fn a_program_nested_past_the_limit_is_refused_before_it_runs() {
    // The macro shapes are refused when what they substitute nests past the
    // limit, at the first expansion; the core shapes, by the desugarer when
    // it gets there. Not the applied `lambda`: the desugarer walks a binding
    // form's whole body at each level, so getting there takes it seconds, and
    // the cost grows with the square of the depth.
    on_small_stack(|| {
        for shape in [&LET, &COND, &AND, &THUNK, &BEGIN, &PLUS, &IF] {
            for depth in [10_000, 100_000] {
                for (backend, outcome) in on_both_backends(&nested(shape, depth)) {
                    let error = outcome.expect_err(&format!(
                        "{} nested {depth} deep on the {backend} was not refused",
                        shape.name
                    ));
                    assert!(
                        error.contains("nested too deeply"),
                        "{} nested {depth} deep on the {backend}: {error}",
                        shape.name
                    );
                }
            }
        }
        // A quasiquote template is held to the limit on its own, where no
        // macro use holds it.
        let program = format!(
            "(import (scheme base))\n(define x `{}a{})",
            "(".repeat(100_000),
            ")".repeat(100_000)
        );
        for (backend, outcome) in on_both_backends(&program) {
            let error = outcome.expect_err(&format!("a template on the {backend}"));
            assert!(error.contains("nested too deeply"), "{backend}: {error}");
        }
    });
}

/// A macro that expands into two uses of itself is refused as one that expands
/// into a single use is. A body is scanned for what its macros define before it
/// is desugared, and the scan bounded only how deep it follows an expansion: it
/// reached the bound 2^65 times, and the program hung (#1406).
#[test]
fn a_macro_that_uses_itself_twice_forever_is_refused_in_a_body() {
    const TWICE: &str = "(define-syntax twice \
                         (syntax-rules () ((_ x) (begin (twice x) (twice x)))))";
    on_small_stack(|| {
        for (whose, program) in [
            ("the program's", format!("{TWICE} (define (f) (twice 1))")),
            ("the body's", format!("(define (f) {TWICE} (twice 1))")),
        ] {
            let program = format!("(import (scheme base)) {program}");
            for (backend, outcome) in on_both_backends(&program) {
                let error = outcome.expect_err(&format!("{whose} macro on the {backend}"));
                assert!(
                    error.contains("nested too deeply"),
                    "{whose} macro on the {backend}: {error}"
                );
            }
        }
    });
}

/// How deep the recursions below go: the depth at which the tree-walker
/// aborted on the main thread's 8 MiB (#725).
const DEEP_RECURSION: usize = 300_000;

/// A recursion `DEEP_RECURSION` deep, ended by `end`: each pending `(+ 1 [])`
/// is a continuation that holds the next.
fn deep_recursion(end: &str) -> String {
    format!(
        "(import (scheme base) (patina debug))\n\
         (define (deep n k) (if (= n {DEEP_RECURSION}) {end} (+ 1 (deep (+ n 1) k))))\n"
    )
}

/// A continuation chain as deep as the recursion that built it, abandoned at
/// once, is dropped on a stack grown for it, as a deep tree is (#725). The
/// tree-walker's drop recursed once per level, and an escape out of 300,000
/// levels aborted the process.
#[test]
fn an_escape_out_of_a_deep_recursion_drops_its_continuation_chain() {
    on_small_stack(|| {
        let program = deep_recursion("(k 'escaped)") + "(call/cc (lambda (k) (deep 0 k)))";
        assert_runs(&program, "escaped", "an escape out of a deep recursion");
    });
}

/// The same chain, abandoned by an error nothing catches.
#[test]
fn an_uncaught_error_in_a_deep_recursion_drops_its_continuation_chain() {
    on_small_stack(|| {
        let program = deep_recursion("(car '())") + "(deep 0 #f)";
        for (backend, outcome) in on_both_backends(&program) {
            let error = outcome.expect_err("the recursion ends in an error");
            assert!(
                error.contains("car expects a pair"),
                "an uncaught error in a deep recursion on the {backend}: {error}"
            );
        }
    });
}

/// A `guard` keeps the chain alive in the continuation its handler captured,
/// so the drop comes when a collection frees that continuation: the abort
/// waited for it.
#[test]
fn a_collection_that_frees_a_deep_continuation_drops_its_chain() {
    on_small_stack(|| {
        let program = deep_recursion("(car '())")
            + "(define answer (guard (e (#t 'caught)) (deep 0 #f)))\n(gc)\nanswer";
        assert_runs(&program, "caught", "a guard, then a collection");
    });
}
