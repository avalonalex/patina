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
//!
//! The last tests nest what runs, not what is written: recursions through
//! `dynamic-wind` and its like (#769), a host's primitive that calls back into
//! the program, and libraries that import one another (#1520). And data a
//! program builds, which has no limit to its depth, is written at any (#668).

mod common;
use common::{
    tree_walker_interpreter, try_eval_program_tree_walker, try_eval_program_vm, vm_interpreter,
};
use patina_core::walk::MAX_REENTRY_DEPTH;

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

/// A procedure whose body defines a procedure, and so on, with nothing else
/// around the definitions: a body desugars them by a way of its own
/// (`Desugarer::desugar_body`), beside that of an expression.
#[test]
fn procedures_defined_in_one_another_run_on_a_small_stack() {
    on_small_stack(|| {
        let depth = 1_000;
        let program = format!(
            "(import (scheme base))\n{}(define (f) 1){}\n(f)",
            "(define (f) ".repeat(depth),
            " (f))".repeat(depth)
        );
        assert_runs(&program, "1", &format!("procedures {depth} deep"));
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

/// Code that is long and not nested. Each expression of a body but the last
/// goes to a continuation whose body is the rest, and the CPS transform made
/// those by recursing: the tree-walker aborted on a body of 20,000 on the main
/// thread's stack (#1413).
#[test]
fn a_body_of_many_expressions_runs_on_a_small_stack() {
    on_small_stack(|| {
        let many = "(set! n (+ n 1)) ".repeat(50_000);
        let program = format!(
            "(import (scheme base))
             (define n 0)
             (define (body) {many} n)
             (define (in-a-form) (when #t {many} n))
             (begin {many} (list (body) (in-a-form)))"
        );
        assert_runs(&program, "(100000 150000)", "three bodies of 50,000");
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
/// into a single use is. The search for what a body defines, which was a pass of
/// its own until #889, bounded only how deep it follows an expansion: it reached
/// the bound 2^65 times, and the program hung (#1406).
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

/// The procedures whose thunk runs under a step the tree-walker comes back to:
/// a definition of `(under thunk)` for each.
const UNDER: [(&str, &str); 4] = [
    (
        "dynamic-wind",
        "(dynamic-wind (lambda () #f) thunk (lambda () #f))",
    ),
    (
        "call-with-values",
        "(call-with-values thunk (lambda (v) v))",
    ),
    (
        "with-exception-handler",
        "(with-exception-handler (lambda (e) (raise e)) thunk)",
    ),
    ("force", "(force (make-promise* thunk))"),
];

/// A recursion as deep through each of them, which ends by returning, by an
/// escape, or by an error nothing catches. The tree-walker kept what each comes
/// back to in the step itself, and copied all of it at every call: 20,000
/// levels took 17 seconds, and 300,000 aborted the process as they were
/// dropped (#769).
#[test]
fn a_recursion_through_a_procedure_that_takes_a_thunk_runs_as_deep() {
    on_small_stack(|| {
        for (name, under) in UNDER {
            let program = format!(
                "(import (scheme base) (scheme lazy))
                 (define-syntax make-promise*
                   (syntax-rules () ((_ thunk) (delay (thunk)))))
                 (define (under thunk) {under})
                 (define (tail n end)
                   (if (= n 0) (end) (under (lambda () (tail (- n 1) end)))))
                 (define (pending n end)
                   (if (= n 0) (end) (+ 1 (under (lambda () (pending (- n 1) end))))))"
            );
            let answers = format!(
                "{program}
                 (list (tail {DEEP_RECURSION} (lambda () 0))
                       (pending {DEEP_RECURSION} (lambda () 0))
                       (call-with-values
                         (lambda ()
                           (call/cc (lambda (k) (tail 20000 (lambda () (k 1 2))))))
                         list))"
            );
            assert_runs(&answers, "(0 300000 (1 2))", name);
            let error = format!("{program} (tail {DEEP_RECURSION} (lambda () (car '())))");
            for (backend, outcome) in on_both_backends(&error) {
                let error = outcome.expect_err("the recursion ends in an error");
                assert!(
                    error.contains("car expects a pair"),
                    "an uncaught error under {name} on the {backend}: {error}"
                );
            }
        }
    });
}

/// `(nest n)`: a datum `n` deep whose levels are, in turn, each kind of datum
/// the writer goes into.
const NEST: &str = "
    (import (scheme base) (scheme write))
    (define (nest n)
      (do ((i 0 (+ i 1))
           (x 'x (case (modulo i 5)
                   ((0) (list x))
                   ((1) (vector x))
                   ((2) (cons 1 x))
                   ((3) (list 'quote x))
                   (else (guard (e (#t e)) (error \"m\" x))))))
          ((= i n) x)))
    (define (text write x)
      (let ((port (open-output-string)))
        (write x port)
        (get-output-string port)))";

/// Data has no limit to its depth, and is written at any. The writer recursed
/// for each level, and both backends aborted at 25,000 on the main thread
/// (#668).
#[test]
fn data_nested_a_million_deep_is_written_on_a_small_stack() {
    on_small_stack(|| {
        let program = format!(
            "{NEST}
             (define deep (nest 1000000))
             (map (lambda (write) (string-length (text write deep)))
                  (list write display write-shared write-simple))"
        );
        // Five levels are `#<error-object: m '(1 . #((x)))>`, 31 characters
        // around the datum inside, and `write-simple`'s `(quote …)` is 7 more
        // than `'`.
        assert_runs(
            &program,
            "(6200001 6200001 6200001 7600001)",
            "a million levels",
        );
    });
}

/// The text of a datum that contains itself has no end without datum labels,
/// so `write-simple` refuses it, whichever way the cycle goes. It aborted the
/// process, or filled the memory where the cycle is a list's (#668). One that
/// only shares its parts is written, however often it comes back to them.
#[test]
fn write_simple_refuses_a_datum_that_contains_itself() {
    on_small_stack(|| {
        let program = format!(
            "{NEST}
             (define (refused? x)
               (guard (e ((error-object? e) #t)) (text write-simple x) #f))
             (define a (list 1 2)) (set-car! a a)
             (define b (list 1 2)) (set-cdr! (cdr b) b)
             (define c (vector 1 2)) (vector-set! c 1 c)
             (define d (list 1))
             (define e (guard (e (#t e)) (error \"boom\" d)))
             (set-car! d e)
             ;; 100 GB of text by the time a million of its pairs are written.
             (define f (list (make-string 200000 #\\a))) (set-cdr! f f)
             (define shared (make-vector 1100000 (list 1)))
             (list (map refused? (list a b c d e f))
                   (string-length (text write-simple shared))
                   (text write a))"
        );
        assert_runs(
            &program,
            "((#t #t #t #t #t #t) 4400002 \"#0=(#0# 2)\")",
            "circular data",
        );
    });
}

/// `(f n)`, which is `n` by way of `n` calls that a host's `call-with-port` makes
/// back into the program, each inside the one before; `(f/end n end)` calls
/// `end` in the innermost. `(tell thunk)` is what a program sees of a condition.
const CALLING_BACK: &str = "
    (import (scheme base) (scheme write) (patina limits)
            (prefix (only (test from-rust) call-with-port) host:))
    (define (f/end n end)
      (if (= n 0)
          (end)
          (+ 1 (host:call-with-port (current-input-port)
                 (lambda (port) (f/end (- n 1) end))))))
    (define (f n) (f/end n (lambda () 0)))
    (define (tell thunk)
      (guard (e ((stack-exhausted? e)
                 (list (error-object? e) (error-object-message e) (error-object-irritants e))))
        (thunk)))";

/// Calls from Rust nest to the limit, on a stack a fifth of the size they need,
/// and one more is an error the program catches. The process aborted, some 600
/// deep on this stack (#1520). The limit is on what runs at once: the machine
/// is as it was after a refusal, and after a jump out of the innermost call.
#[test]
fn calls_from_rust_nest_to_the_limit_and_no_further() {
    let limit = MAX_REENTRY_DEPTH;
    let over = limit + 1;
    let refused = format!("(#t \"stack exhausted\" ({limit}))");
    let program = format!(
        "{CALLING_BACK}
         (list (tell (lambda () (f {limit})))
               (tell (lambda () (f {over})))
               (tell (lambda () (f 1000000)))
               (call/cc (lambda (k) (f/end {limit} (lambda () (k 'out)))))
               (tell (lambda () (f {limit}))))"
    );
    let expected = format!("({limit} {refused} {refused} out {limit})");
    on_small_stack(move || assert_runs(&program, &expected, "calls from Rust"));
}

/// The condition is raised in the innermost call that ran, where its handler
/// runs. One that calls back from there is refused in its turn, by a condition
/// for the next handler out.
#[test]
fn a_handler_at_the_limit_that_calls_back_is_refused_too() {
    let program = format!(
        "{CALLING_BACK}
         (define seen '())
         (define (note e)
           (set! seen (cons (stack-exhausted? e) seen)))
         (list
           (guard (e (#t (note e) 'the-outer))
             (with-exception-handler
               (lambda (e) (note e) (f 1))
               (lambda () (f 1000000))))
           seen)"
    );
    on_small_stack(move || assert_runs(&program, "(the-outer (#t #t))", "a handler"));
}

/// A library's body runs on a call from Rust too. One loaded at the limit is
/// refused with the same condition, and loads once there is room.
#[test]
fn a_library_loaded_at_the_limit_is_refused_and_loads_later() {
    let limit = MAX_REENTRY_DEPTH;
    let program = format!(
        "{CALLING_BACK}
         (import (scheme eval))
         (define (count)
           (eval '(vector-count odd? #(1 2 3)) (environment '(scheme base) '(srfi 133))))
         (list (tell (lambda () (f/end {limit} count))) (count))"
    );
    let expected = format!("((#t \"stack exhausted\" ({limit})) 2)");
    on_small_stack(move || assert_runs(&program, &expected, "a library"));
}

/// Uncaught, the condition ends the program as any error does, and says what it
/// ran into. So does another error met that deep: on the VM each call it passed
/// out of put \"Internal error: runtime error:\" before its message.
#[test]
fn an_error_met_in_nested_calls_from_rust_is_reported_once() {
    let programs = [
        (
            format!("{CALLING_BACK} (f 1000000)"),
            "stack exhausted: 2000 calls",
        ),
        (
            format!("{CALLING_BACK} (f/end 500 (lambda () (car 5)))"),
            "car expects a pair",
        ),
    ];
    on_small_stack(move || {
        for (program, says) in programs {
            for (backend, outcome) in on_both_backends(&program) {
                let error = outcome.expect_err("uncaught");
                assert!(error.contains(says), "{backend}: {error}");
                assert!(!error.contains("Internal error"), "{backend}: {error}");
            }
        }
    });
}

/// Code that a host's primitive evaluates from Rust (`ApplyContext::eval_expr`)
/// is held to the same limit.
#[test]
fn code_evaluated_from_rust_nests_to_the_limit_and_no_further() {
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
    fn deepest<B: Backend + HostPrimitives>(mut interp: Interpreter<B>) -> String {
        interp
            .register_resumable(
                &["host", "re1520"],
                "host-eval",
                Arity::Exact(2),
                start,
                resume,
            )
            .expect("registers");
        let value = interp
            .eval_program(
                "(import (scheme base) (scheme repl) (patina limits) (host re1520))
                 (define here (interaction-environment))
                 (define deepest 0)
                 (define (down)
                   (set! deepest (+ deepest 1))
                   (host-eval '(down) here))
                 (list (guard (e ((stack-exhausted? e) 'refused)) (host-eval '(down) here))
                       deepest)",
            )
            .expect("runs");
        interp.display_tagged(&value)
    }
    on_small_stack(|| {
        let expected = format!("(refused {MAX_REENTRY_DEPTH})");
        assert_eq!(deepest(vm_interpreter()), expected, "vm");
        assert_eq!(deepest(tree_walker_interpreter()), expected, "tree-walker");
    });
}

/// Each library's import loads the next inside its own load. Nothing limits
/// them but how many there are; the main thread's 8 MiB overflowed before 4,000.
/// A program's `import` and `environment` load by different ways on the VM.
#[test]
fn libraries_that_import_one_another_load_however_long_the_chain() {
    const CHAIN: usize = 1_000;
    let dir = tempfile::tempdir().expect("a directory");
    let libraries = dir.path().join("chain");
    std::fs::create_dir(&libraries).expect("a directory");
    for i in 0..=CHAIN {
        let (import, value) = match i {
            0 => (String::new(), "0".to_string()),
            _ => (format!("(chain l{})", i - 1), format!("(+ 1 v{})", i - 1)),
        };
        std::fs::write(
            libraries.join(format!("l{i}.sld")),
            format!(
                "(define-library (chain l{i}) (export v{i})
                   (import (scheme base) {import})
                   (begin (define v{i} {value})))"
            ),
        )
        .expect("a library");
    }
    let programs = [
        format!("(import (scheme base) (chain l{CHAIN})) v{CHAIN}"),
        format!(
            "(import (scheme base) (scheme eval))
             (eval 'v{CHAIN} (environment '(chain l{CHAIN})))"
        ),
    ];
    let root = dir.path().to_path_buf();
    on_small_stack(move || {
        for program in &programs {
            let vm = vm_interpreter();
            vm.backend().add_library_search_path(root.clone());
            let value = vm.eval_program(program).expect("loads");
            assert_eq!(vm.display_tagged(&value), "1000", "vm: {program}");

            let tree_walker = tree_walker_interpreter();
            (tree_walker.backend()).add_library_search_path(root.clone());
            let value = tree_walker.eval_program(program).expect("loads");
            assert_eq!(
                tree_walker.display_tagged(&value),
                "1000",
                "tree-walker: {program}"
            );
        }
    });
}
