//! What a helper does for compiled code (#1441): that it answers and fails as the
//! interpreter does, and for which operands the instruction stays the
//! interpreter's.

use super::calls::{evaluate, interpreter};
use super::*;
use crate::VmBackend;
use patina_core::{Cx, GC_CHECK, GcMode, HeapConfig, Value};
use patina_interpreter as host;
use patina_interpreter::{EvalError, Interpreter, PrimClass, PrimSpec};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// What `program` answers, and what compiled code left at on the way: but for
/// the form's return, which is the last, and where it left at more than returns,
/// for every other, since the interpreter's frames return to it.
fn leaves(interpreter: &Interpreter<VmBackend>, program: &str) -> (String, Vec<String>) {
    let machine = interpreter.backend().machine();
    let record = |left| match &machine.borrow().jit {
        Some(jit) => jit.left_at.replace(left),
        None => None,
    };
    record(Some(Vec::new()));
    let answer = evaluate(interpreter, program);
    let left = record(None).unwrap_or_default();
    let name = |text: &String| text.split([' ', '{']).next().unwrap().to_string();
    let mut names: Vec<_> = left.iter().map(name).collect();
    if names.iter().any(|name| name != "Return") {
        names.retain(|name| name != "Return");
    } else {
        names.pop();
    }
    (answer, names)
}

const PROCEDURES: &str = "
    (define g 1)
    (define h list-copy)
    (define (adds a) (lambda (b) (+ a b)))
    (define (counts n) (lambda () (set! n (+ n 1)) n))
    (define (both n) (cons (lambda (m) (set! n m)) (lambda () n)))
    (define (many a b c) (lambda () (list c b a many)))
    (define (loops n) (let loop ((i 0)) (if (< i n) (loop (+ i 1)) (list i loops))))
    (define (sets x) (set! g x) g)
    (define (replaces x) (set! h x) (h '(1 2)))
    (define (measures x) (length x))
    (define (measures-two x y) (cons (length x) (length y)))
    (define (gives x) (vector x 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16))
    (define (gives-more x) (vector x 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17))
    (define (calls p x) (cons (p x) 1))
    (define (calls-last p x) (p x))
    (define (calls-two p x y) (p x y))
    (define (spreads p x l) (cons (apply p x l) 1))
    (define (spreads-last p x l) (apply p x l))
    (define (rest a . r) (cons r a))
    (define (all . r) r)
    (define (two a b) (list b a))
    (define parameter (make-parameter 5))
    (define (reads) (parameter))
    (define ring (list 1 2))
    (define (up-to n) (if (= n 0) '() (cons n (up-to (- n 1)))))
    (define (fails p . l)
      (call/cc (lambda (k)
        (with-exception-handler
          (lambda (e) (k (if (error-object? e) (cons (error-object-message e) (error-object-irritants e)) e)))
          (lambda () (apply p l))))))";

/// Which calls and objects stay in compiled code, and which are the
/// interpreter's. Each answers what the interpreter alone does.
#[test]
fn a_helper_does_what_the_interpreter_does_or_nothing() {
    let sides = [Mode::Off, Mode::Eager].map(|mode| interpreter(VmBackend::new(), mode));
    let [Some(off), Some(eager)] = sides else {
        return;
    };
    for side in [&off, &eager] {
        evaluate(side, PROCEDURES);
        // Compiled, each of them, by a first call.
        for call in [
            "(rest 1)",
            "(all 1)",
            "(two 1 2)",
            "(up-to 1)",
            "((adds 1) 2)",
        ] {
            evaluate(side, call);
        }
    }
    let rows: &[(&str, &[&str])] = &[
        ("((adds 1) 2)", &[]),
        ("((many 1 '(2) 3.5))", &[]),
        (
            "(let ((c (counts 5))) (c) (c) (list (c) ((counts 0))))",
            &[],
        ),
        ("(let ((p (both 1))) ((car p) '(2)) ((cdr p)))", &[]),
        ("(loops 5)", &[]),
        ("(list (sets '(2)) g)", &[]),
        // A primitive goes from the name.
        ("(replaces cdr)", &["StoreGlobal"]),
        ("(measures '(1 2))", &[]),
        ("(vector-length (gives 1))", &[]),
        ("(vector-length (gives-more 1))", &["CallPrimitive"]),
        // Primitives as values, and `values`.
        ("(calls cdr '(1 2))", &[]),
        ("(calls vector-length '#(1 2))", &[]),
        ("(list (calls-last cdr '(1 2)))", &[]),
        ("(calls values 3)", &[]),
        ("(list (calls-last values 3))", &[]),
        // To a procedure that is new each time, and so not compiled.
        (
            "(call-with-values (lambda () (calls-two values 1 2)) list)",
            &["Call", "TailCall"],
        ),
        // Lists of the rest.
        ("(calls rest 1)", &[]),
        ("(calls all 1)", &[]),
        ("(list (all))", &[]),
        ("(list (calls-last rest 1))", &[]),
        ("(list (calls-two rest 1 '(2)))", &[]),
        ("(list (calls-two two 1 '(2)))", &[]),
        // Lists of arguments.
        ("(spreads two 1 '(2))", &[]),
        ("(spreads rest 1 '(2 3))", &[]),
        ("(spreads cons 1 '(2))", &[]),
        ("(spreads values 1 '())", &[]),
        ("(list (spreads-last two 1 '(2)))", &[]),
        ("(list (spreads-last rest 1 '()))", &[]),
        ("(list (spreads-last list 1 '(2 3)))", &[]),
        ("(length (car (spreads list 0 (up-to 15))))", &[]),
        ("(length (car (spreads list 0 (up-to 16))))", &["Apply"]),
        ("(length (car (spreads all 0 (up-to 40))))", &["Apply"]),
        // What the interpreter alone calls.
        ("(list (calls-last parameter 1))", &["TailCall"]),
        (
            "(+ 1 (call/cc (lambda (k) (calls k 2))))",
            &["Call", "Call"],
        ),
    ];
    for &(program, expected) in rows {
        // The first compiles what it has of its own.
        let [_, (answer, left)] = [(); 2].map(|()| leaves(&eager, program));
        evaluate(&off, program);
        assert_eq!(answer, evaluate(&off, program), "{program}");
        assert_eq!(left, expected, "{program}: {answer}");
    }
}

/// An error of a helper's is raised where the interpreter raises it, with its
/// message, and one that nothing handles is shown at the same place. What has
/// no helper fails there too.
#[test]
fn a_helpers_error_is_the_interpreters() {
    let sides = [Mode::Off, Mode::Eager].map(|mode| interpreter(VmBackend::new(), mode));
    let [Some(off), Some(eager)] = sides else {
        return;
    };
    // The call, and what compiled code left at.
    let rows: &[(&str, &[&str])] = &[
        ("(fails measures 5)", &["CallPrimitive"]),
        ("(fails measures ring)", &["CallPrimitive"]),
        ("(fails measures-two '(1) 5)", &["CallPrimitive"]),
        ("(fails measures-two 5 '(1))", &["CallPrimitive"]),
        ("(fails calls car 5)", &["Call"]),
        ("(fails calls length 5)", &["Call"]),
        ("(fails calls-last length 5)", &["TailCall"]),
        ("(fails spreads car 5 '())", &["Apply"]),
        ("(fails spreads-last length 5 '())", &["TailApply"]),
        // Of so many arguments, or no such list of them.
        ("(fails calls cons 1)", &["Call"]),
        ("(fails calls two 1)", &["Call"]),
        ("(fails calls 5 1)", &["Call"]),
        ("(fails calls-two parameter 1 2)", &["TailCall"]),
        ("(fails spreads cons 1 '())", &["Apply"]),
        ("(fails spreads two 1 '(2 3))", &["Apply"]),
        ("(fails spreads two 1 '(2 . 3))", &["Apply"]),
        ("(fails spreads list 1 ring)", &["Apply"]),
        ("(fails spreads list 1 5)", &["Apply"]),
        ("(fails calls raise 'it)", &["Call"]),
    ];
    for side in [&off, &eager] {
        evaluate(side, PROCEDURES);
        evaluate(side, "(set-cdr! (cdr ring) ring) (two 1 2)");
    }
    for &(program, expected) in rows {
        let (answer, left) = leaves(&eager, program);
        assert_eq!(answer, evaluate(&off, program), "{program}");
        // The handler is the interpreter's to find, and the last call its escape.
        let own = left.iter().filter(|name| expected.contains(&&***name));
        assert!(own.count() >= 1, "{program}: {left:?}");
        // With no handler, and the place in the text.
        let program = program.replace("(fails ", "(list (").replace(")", ")\n") + ")";
        let program = program.replace("(list (", "(define (id x) x)\n  (list 1\n   (");
        let shown = [&off, &eager].map(|side| {
            #[expect(
                clippy::disallowed_methods,
                reason = "[test] an evaluation from outside any loop, as an embedder's"
            )]
            let (result, map) = side.eval_program_with_source_name(&program, "a-file");
            host::format_interpreter_error(&result.unwrap_err(), &map.borrow())
        });
        assert_eq!(shown[0], shown[1], "{program}");
    }
}

/// Code that calls a primitive by its name sees the name redefined, whether by
/// itself, by what it calls or by the host.
#[test]
fn compiled_code_sees_a_called_primitive_redefined() {
    let program = "
        (define (measure x) (list (length x) (change) (length x)))
        (define (change) (if later (set! length vector)) later)
        (define later #f)
        (define before (measure '(1 2)))
        (set! later #t)
        (list before (measure '(1 2)) (measure '(1 2)))";
    for mode in [Mode::Off, Mode::Eager] {
        let Some(interpreter) = interpreter(VmBackend::new(), mode) else {
            continue;
        };
        let answer = evaluate(&interpreter, program);
        assert_eq!(answer, "((2 #f 2) (2 #t #((1 2))) (#((1 2)) #t #((1 2))))");
        let program = "(define (joins x y) (append x y)) (joins '(1) '(2))";
        assert_eq!(evaluate(&interpreter, program), "(1 2)");
        let list = interpreter.lookup("list").unwrap();
        interpreter.define("append", &list);
        assert_eq!(evaluate(&interpreter, "(joins '(1) '(2))"), "((1) (2))");
    }
}

/// A primitive that the limit has no room for asks for a collection, and has
/// it, though compiled code made the call; and the one that no collection helps
/// is raised the same condition.
#[test]
fn a_call_that_needs_a_collection_first_has_it() {
    let program = "
        (define (make n) (vector-length (make-vector n 0)))
        (define (make-by p n) (vector-length (p n 0)))
        (define (repeat p k) (if (> k 1) (begin (p) (repeat p (- k 1))) (p)))
        (define (try thunk)
          (call/cc (lambda (k)
            (with-exception-handler (lambda (e) (k (error-object-message e))) thunk))))
        (list (repeat (lambda () (make 3000000)) 9)
              (repeat (lambda () (make-by make-vector 3000000)) 9)
              (repeat (lambda () (apply make '(3000000))) 9)
              (try (lambda () (make 30000000))))";
    let mut answers = Vec::new();
    for mode in [Mode::Off, Mode::Eager] {
        let mut config = HeapConfig::new();
        // A check build holds what a collection freed for two more.
        config.max_heap(if GC_CHECK { 192 } else { 64 } << 20);
        let interpreter = interpreter(VmBackend::with_config(&config), mode);
        answers.extend(interpreter.map(|interpreter| evaluate(&interpreter, program)));
    }
    assert!(
        answers[0].starts_with("(3000000 3000000 3000000 "),
        "{}",
        answers[0]
    );
    assert!(
        answers.iter().all(|answer| *answer == answers[0]),
        "{answers:?}"
    );
}

/// A collection that is posted while a deep recursion returns waits no longer
/// than the interpreter's. Compiled returns do not ask for it, and the stack has
/// room by then, so that no call was the interpreter's either: the helper that
/// allocates leaves.
#[test]
fn a_posted_collection_waits_no_longer_than_the_interpreters() {
    let program = "
        (define (deep n k)
          (if (= n 0) 0 (let ((r (deep (- n 1) k))) (+ r (vector-length (make-vector k r))))))
        (deep 1 1) (deep 50000 0) (deep 50000 0)
        (deep 50000 1000)
        (cdr (assq 'wait-max-bytes (gc-stats)))";
    for mode in [Mode::Off, Mode::Eager] {
        let Some(interpreter) = interpreter(VmBackend::with_gc_mode(GcMode::On), mode) else {
            continue;
        };
        evaluate(&interpreter, "(import (patina debug))");
        // 400 MB are made on the way back, of which 64 MiB may wait.
        let waited: usize = evaluate(&interpreter, program).parse().unwrap();
        assert!((60 << 20..80 << 20).contains(&waited), "{mode:?}: {waited}");
    }
}

/// A host's primitives: one that allocates a good deal is called by compiled
/// code, and leaves a heap in which the verifier finds nothing wrong at the
/// collections before and after; one that may wait is not.
#[test]
fn a_hosts_primitives_are_called_by_their_class() {
    fn chain<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
        let mut list = args[1];
        for n in 0..args[0].as_fixnum().unwrap_or(0) {
            let part = cx.alloc_vector(vec![Value::fixnum(n), list]);
            list = cx.alloc_pair(part, args[1]);
        }
        Ok(list)
    }
    let program = "
        (import (host lists))
        (define (chains n l) (if (= n 0) l (chains (- n 1) (cons (chain 40 l) (keep l)))))
        (define (keep l) (let ((new (list 1 2 3))) (if (pair? l) new l)))
        (define (waits) (cons (chain-slowly 2 1) (chain 2 1)))
        (define (size x) (if (pair? x) (+ 1 (size (cdr x))) (vector-length (car (car made)))))
        (define made (chains 30 '(1)))
        (list (size made) (car (chain 3 1)))";
    let zeal = if GC_CHECK {
        GcMode::ZealMajor
    } else {
        GcMode::Stress(1)
    };
    let mut answers = Vec::new();
    for (gc, mode) in [
        (GcMode::On, Mode::Off),
        (GcMode::On, Mode::Eager),
        (zeal, Mode::Eager),
    ] {
        let Some(mut interpreter) = interpreter(VmBackend::with_gc_mode(gc), mode) else {
            continue;
        };
        for (name, class) in [
            ("chain", PrimClass::Leaf),
            ("chain-slowly", PrimClass::Transfer),
        ] {
            let arity = host::Arity::Exact(2);
            let spec = PrimSpec {
                f: chain,
                arity,
                class,
            };
            interpreter
                .register_primitive(&["host", "lists"], name, spec)
                .unwrap();
        }
        answers.push(evaluate(&interpreter, program));
        if matches!((gc, mode), (GcMode::On, Mode::Eager)) {
            evaluate(&interpreter, "(waits)");
            assert_eq!(leaves(&interpreter, "(waits)").1, ["CallPrimitive"]);
        }
    }
    assert!(
        answers.iter().all(|answer| *answer == answers[0]),
        "{answers:?}"
    );
}

/// A primitive that has done something by the time it fails is called once, and
/// so is one whose value goes to a frame of the interpreter's.
#[test]
fn a_helper_calls_a_primitive_once() {
    fn puts<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
        let (first, rest) = (cx.car(args[0]), cx.cdr(args[0]));
        let new = cx.alloc_pair(first, rest);
        cx.set_cdr(args[0], new);
        if args[1].is_fixnum() {
            return Ok(args[1]);
        }
        Err(EvalError::TypeError("puts: no number".into()))
    }
    let program = "
        (import (host))
        (define l (list 0))
        (define (calls p x) (list (p l x)))
        (define (calls-last p x) (p l x))
        (define (names x) (list (puts l x)))
        (define (try f . r)
          (call/cc (lambda (k) (with-exception-handler (lambda (e) (k 'raised)) (lambda () (apply f r))))))
        (define (all) (list (try calls puts 1) (try calls-last puts 1) (try names 1)
                            (try calls puts 'a) (try calls-last puts 'a) (try names 'a)))
        (all)
        (calls-last puts 1)
        (list (all) (length l))";
    for mode in [Mode::Off, Mode::Eager] {
        let Some(mut interpreter) = interpreter(VmBackend::new(), mode) else {
            continue;
        };
        let (arity, class) = (host::Arity::Exact(2), PrimClass::Leaf);
        #[rustfmt::skip]
        let spec = PrimSpec { f: puts, arity, class };
        (interpreter.register_primitive(&["host"], "puts", spec)).unwrap();
        let answer = evaluate(&interpreter, program);
        assert_eq!(answer, "(((1) 1 (1) raised raised raised) 14)");
    }
}

/// A panic of a primitive's comes out of the evaluation as the interpreter's
/// does, and not through compiled code, which could not let it by. The next
/// evaluation finds nothing of it (#1459).
#[test]
fn a_panic_in_a_helper_is_the_evaluations() {
    fn panics<'gc>(_: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
        panic!("a host's own, of {:?}", args[0].as_fixnum());
    }
    for (mode, program) in [
        (Mode::Off, "(f #f 1)"),
        (Mode::Eager, "(f #f 1)"),
        (Mode::Eager, "(f panics 1)"),
    ] {
        let Some(mut interpreter) = interpreter(VmBackend::new(), mode) else {
            continue;
        };
        let (arity, class) = (host::Arity::Exact(1), PrimClass::Leaf);
        #[rustfmt::skip]
        let spec = PrimSpec { f: panics, arity, class };
        (interpreter.register_primitive(&["host"], "panics", spec)).unwrap();
        evaluate(
            &interpreter,
            "(import (host)) (define (f p n) (cons 1 (if p (p n) (panics n)))) (f list 1)",
        );
        let result = catch_unwind(AssertUnwindSafe(|| evaluate(&interpreter, program)));
        let panic = result.expect_err("no answer");
        let message = panic.downcast_ref::<String>().expect("a message");
        assert_eq!(message, "a host's own, of Some(1)");
        assert_eq!(evaluate(&interpreter, "(list (f - 2))"), "((1 . -2))");
    }
}

/// A call that a helper would make waits where something is posted, as one in
/// line does: so a loop of nothing else ends at an interrupt.
#[test]
fn an_interrupt_ends_a_loop_of_helpers_calls() {
    for program in [
        "(define (spin . l) (apply spin l)) (spin 1)",
        "(define (spin n . l) (spin n)) (spin 1)",
        "(define (spin p) (p 1) (apply spin (list p))) (spin -)",
    ] {
        let Some(interpreter) = interpreter(VmBackend::new(), Mode::Eager) else {
            return;
        };
        let handle = interpreter.interrupt_handle();
        let waits = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            handle.post(patina_core::event::SIGNAL);
        });
        let answer = evaluate(&interpreter, program);
        assert!(answer.contains("nterrupt"), "{answer}");
        waits.join().unwrap();
        assert_eq!(evaluate(&interpreter, "(+ 1 2)"), "3");
    }
}

/// The primitives that take the context and that compiled code does not call
/// even so, since they may wait: a new one that may wait belongs here.
#[test]
fn compiled_code_calls_no_primitive_that_may_wait() {
    let mut state = VmState::on_a_fresh_heap();
    state.install_primitives();
    let all = &state.primitive_registry;
    let waits = (0..).map_while(|n| Some((n, all.get_by_index(n)?)));
    let mut waits: Vec<_> = waits
        .filter(|&(n, primitive)| {
            all.cx_handler(n).is_some() && primitive.class() == PrimClass::Transfer
        })
        .map(|(_, primitive)| primitive.name)
        .collect();
    waits.sort();
    let known = [
        "notify-idle",
        "peek-char",
        "peek-u8",
        "read",
        "read",
        "read-bytevector",
        "read-bytevector!",
        "read-char",
        "read-line",
        "read-string",
        "read-u8",
    ];
    assert_eq!(waits, known);
    let leaf = |name: &str, count| all.leaf(all.resolve_index(name).unwrap(), count).is_some();
    assert!(leaf("scheme.base/length", 1) && !leaf("scheme.base/length", 2));
}

/// A cell's instructions leave where there is no cell, which a program cannot
/// come to: a number that is an object of the same tag, and one that is none.
#[test]
fn what_is_no_cell_is_the_interpreters() {
    let Some(mut state) = machine(Mode::Eager) else {
        return;
    };
    let (one, two) = (fixnum(1), fixnum(2));
    // Too large for a word.
    let real = state.heap.borrow().alloc_real(1e300);
    let pair = state.heap.borrow().alloc_pair(one, two);
    let cell = state.heap.borrow().alloc_mutable_cell(one);
    let reads = operations::compile_one(&mut state, Instruction::ReadCell { cell: 0, dst: 5 });
    let writes = operations::compile_one(&mut state, Instruction::WriteCell { cell: 0, src: 1 });
    for (word, stays) in [(real, false), (pair, false), (one, false), (cell, true)] {
        let args = [word, two, one, one, one, fixnum(7)];
        let read = [(0, fixnum(7)), (1, one)][usize::from(stays)];
        assert_eq!(operations::enter(&state, reads, &args), read);
        assert_eq!(operations::enter(&state, writes, &args).0, read.0);
    }
    let args = [cell, two, one, one, one, fixnum(7)];
    assert_eq!(operations::enter(&state, reads, &args), (1, two));
}
