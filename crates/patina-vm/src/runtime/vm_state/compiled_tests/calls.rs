//! Calls, tail calls and returns between compiled procedures (#1441): the
//! frames they push, and that programs which call, escape, come back, overflow
//! and are interrupted do what the interpreter has them do.

use super::*;
use crate::VmBackend;
use crate::types::frame_stack::Frames;
use crate::types::{CallFrame, FrameStack};
use patina_core::{GcMode, HeapConfig, Mutator, event};
use patina_interpreter::Interpreter;

/// An interpreter whose tier is as `switches` say, or `None` where the tier
/// does not run.
pub(super) fn interpreter(
    backend: VmBackend,
    switches: impl Into<Switches>,
) -> Option<Interpreter<VmBackend>> {
    let switches = switches.into();
    let jit = Jit::new(switches, 8 << 20);
    if jit.is_none() && switches.mode != Mode::Off {
        return None;
    }
    let machine = backend.machine();
    machine.borrow_mut().replace_compiled_tier(jit);
    let interpreter = Interpreter::new(backend);
    evaluate(&interpreter, "(import (scheme base))");
    Some(interpreter)
}

/// What `program` answers, or its error, as text.
pub(super) fn evaluate(interpreter: &Interpreter<VmBackend>, program: &str) -> String {
    #[expect(
        clippy::disallowed_methods,
        reason = "[test] an evaluation from outside any loop, as an embedder's"
    )]
    match interpreter.eval_program(program) {
        Ok(value) => interpreter.display_tagged(&value),
        Err(error) => format!("error: {error}"),
    }
}

/// A body of `count` arguments whose constants are closures.
fn takes(count: u8, instructions: Vec<Instruction>, constants: &[TaggedValue]) -> CodeObject {
    let mut object = body(instructions, constants.to_vec(), 0);
    object.body.arity = Arity::Fixed(count.into());
    object
}

/// The frame that a call pushes is the one that the interpreter would, and so
/// is what is left of the caller's; a tail call takes that frame over, whatever
/// its size; and a return goes back to where the caller goes on.
#[test]
fn calls_push_and_leave_the_interpreters_frames() {
    let Some(mut state) = machine(Mode::Eager) else {
        return;
    };
    // What compiled code leaves at.
    let stop = |reg| Instruction::PushWind {
        before: reg,
        after: reg,
    };
    let ret = |val| Instruction::Return { val };
    let mut compiled = |object| {
        let (closure, code) = closure_of(&mut state, object);
        (state.jit.as_mut().unwrap()).compile(
            &state.heap.borrow(),
            &state.primitive_registry,
            code,
        );
        assert_ne!(code.tier.entry(), 0);
        (closure, code)
    };
    let mut large = takes(2, vec![stop(0), ret(1)], &[]);
    large.body.num_regs = 40;
    let (large, _) = compiled(large);
    let swap = Instruction::TailCall {
        func: 2,
        args: vec![1, 0],
    };
    let load = |dst| Instruction::LoadConst { dst, idx: 0 };
    let (swaps, _) = compiled(takes(2, vec![load(2), swap], &[large]));
    let (second, _) = compiled(takes(2, vec![ret(1)], &[]));
    let call = |dst| Instruction::Call {
        dst,
        func: 4,
        args: vec![1, 2],
    };
    let start = |callee| takes(3, vec![load(4), call(1), stop(5), ret(1)], &[callee]);
    let [(to_large, _), (to_second, _)] = [swaps, second].map(|to| compiled(start(to)));

    let header = FRAME_HEADER_BYTES / 8;
    let size = header + usize::from(REGS);
    for (closure, comes_back) in [(to_large, false), (to_second, true)] {
        let stack: Vec<_> = (0..200).map(|_| ValueSlot::new(fixnum(7))).collect();
        let desc = state.heap.borrow().get_vm_closure_code(closure).unwrap();
        let code = state.code_ref(desc).unwrap();
        // The bottom frame, as `FrameStack` pushes it, which returns to the
        // interpreter.
        let mut bottom = <FrameStack>::default();
        bottom.push(code, closure, 0, REGS, fixnum(0)).unwrap();
        for (word, given) in stack.iter().zip(bottom.words()).take(header) {
            word.set(given.get());
        }
        for (n, word) in stack[header..][..3].iter().enumerate() {
            word.set(fixnum(n as i64));
        }
        // Of no limit, which would be one of the machine's own stack.
        let vm = Mutator::new();
        // SAFETY: the body's code, and a stack of a frame for it and more.
        let left = unsafe {
            let entry = code.tier.entry();
            (state.jit.as_ref().unwrap()).enter(entry, &vm, stack.as_ptr(), closure)
        };
        let frame = (left.frame as usize - stack.as_ptr() as usize) / 8;
        if comes_back {
            // The value is in place, and the frame is as it was.
            assert_eq!((left.pc, frame), (2, 0));
            assert_eq!(stack[header + 1].get(), fixnum(2));
            continue;
        }
        assert_eq!((left.pc, frame), (0, size));
        let frames: Vec<_> = Frames::of_copy(&stack, size + header).collect();
        let [top, caller] = &frames[..] else {
            panic!("{} frames", frames.len());
        };
        let shown = |f: &CallFrame<'_>| (f.pc, f.register_base, f.num_regs, f.return_reg);
        assert_eq!(shown(top), (0, size + header, 40, 1));
        assert_eq!(shown(caller), (2, header, REGS, 0));
        assert_eq!((top.closure, caller.closure), (large, closure));
        assert_eq!(caller.desc, desc);
        assert_eq!(
            Some(top.desc),
            state.heap.borrow().get_vm_closure_code(large)
        );
        // Its arguments, the other way round; and the caller's register waits.
        let read = |reg: usize| stack[size + header + reg].get();
        assert_eq!([read(0), read(1)], [fixnum(2), fixnum(1)]);
        assert_eq!(stack[header + 1].get(), TaggedValue::UNSPECIFIED);
        // It returns to compiled code, but not in a continuation's copy.
        assert_ne!(stack[size].get(), fixnum(0));
        gc_roots::retire_snapshot(&stack, size + header, None, &state.heap.borrow());
        assert_eq!(stack[size].get(), fixnum(0));
    }
}

const PROLOGUE: &str = "
    (import (scheme base))
    (define ticks 0)
    (define out #f)
    (define (tick) (set! ticks (+ ticks 1)) (if (> ticks 600) (out 'long)))
    (define (first x) (if (pair? x) (car x) 7))
    (define (add a b) (if (and (number? a) (number? b)) (+ a b) (list a b)))
    (define left 0)
    (define (show x)
      (set! left (- left 1))
      (cond ((< left 0) 'more)
            ((pair? x) (cons (show (car x)) (show (cdr x))))
            ((or (number? x) (symbol? x) (boolean? x) (null? x)) x)
            ((error-object? x) (error-object-message x))
            (else 'other)))
    (define (run thunk)
      (set! ticks 0)
      (set! left 200)
      (set! saved #f) ; which could start another run again
      (show (call/cc (lambda (k)
        (set! out k)
        (with-exception-handler (lambda (e) (k (list 'raised e))) thunk)))))";

impl Random {
    /// An expression of the variables `n`, which is what is left to call with,
    /// `a` and `b`, in which calls of every kind meet.
    fn expression(&mut self, depth: usize) -> String {
        const LEAVES: [&str; 10] = ["n", "a", "b", "a", "b", "1", "'()", "g", "2.5", "(first a)"];
        const FORMS: [&str; 45] = [
            "(p0 (- n 1) _ _)",
            "(p1 (- n 1) _ _)",
            "(p2 (- n 1) _ _)",
            "(p0 (- n 1) a _)",
            "(p1 (- n 1) _ b)",
            "(rest (- n 1) _ _)",
            "(rest (- n 1) _)",
            "(q 3 _ _)",
            "(q 5 _ _)",
            "(q (- n 1) _ _)",
            "(cons _ _)",
            "(cons _ _)",
            "(cons _ (p2 (- n 1) _ _))",
            "(add 1 (p1 (- n 1) _ _))",
            "(if (pair? _) _ _)",
            "(if (pair? _) _ _)",
            "(let ((a _)) _)",
            "(let ((a _) (b _)) _)",
            "(let ((b (p1 (- n 1) _ _))) _)",
            "(let ((f (lambda (a) _))) (cons (f _) (f _)))",
            "(let loop ((i 4) (a _)) (if (= i 0) a (loop (- i 1) _)))",
            "(let loop ((i 0) (b _)) (if (< i 3) (cons (loop (+ i 1) _) b) b))",
            "(call/cc (lambda (k) _))",
            "(call/cc (lambda (k) (cons _ (k _))))",
            "(call/cc (lambda (k) (set! saved k) _))",
            "(let ((s saved)) (tick) (set! saved #f) (if s (s _) _))",
            "(begin (set! g _) _)",
            "(with-exception-handler (lambda (e) (cons e _)) (lambda () _))",
            "(with-exception-handler (lambda (e) _) (lambda () (raise-continuable _)))",
            "(call/cc (lambda (k) (with-exception-handler k (lambda () _))))",
            "(dynamic-wind (lambda () (tick)) (lambda () _) (lambda () (set! g n)))",
            "(call-with-values (lambda () (values _ _)) (lambda (a b) _))",
            "(apply p1 (- n 1) (list _ _))",
            "(add _ _)",
            "(apply rest (- n 1) (list _ _))",
            "(apply (if (pair? _) cons list) _ (list _))",
            "(let ((f (if (pair? _) car list))) (f _))",
            "((if (pair? _) list values) _)",
            "(let ((a _)) (let ((f (lambda () (set! a (cons a b)) a))) (cons (f) (cons a (f)))))",
            "(let ((a _) (f #f)) (set! f (lambda (x) (if (pair? x) (f (cdr x)) (cons x a)))) (set! a _) (f _))",
            "(list _ _ a b)",
            "(list-copy _)",
            "(begin (tick) (append (list _) (list a) _))",
            "(map (lambda (x) (cons x _)) (list a _))",
            "@",
        ];
        const RARE: [&str; 14] = [
            "(begin (set! q p0) _)",
            "(begin (set! p1 rest) _)",
            "(begin (set! p2 car) _)",
            "(p0 (- n 1) _)",
            "(q 3 _ _ _)",
            "(raise _)",
            "(car _)",
            "(begin (set! cdr car) _)",
            "(length _)",
            "(begin (set! list vector) _)",
            "(begin (set! append list) _)",
            "(vector-ref _ 1)",
            "(apply p1 _ _)",
            "(string-length _)",
        ];
        let leaf = depth == 0 || self.below(6) == 0;
        let form = match leaf {
            true => return LEAVES[self.below(LEAVES.len())].into(),
            false => FORMS[self.below(FORMS.len())],
        };
        let form = match form {
            "@" if self.below(3) == 0 => RARE[self.below(RARE.len())],
            "@" => "(p2 (- n 1) _ _)",
            form => form,
        };
        let mut text = String::new();
        for (n, part) in form.split('_').enumerate() {
            if n > 0 {
                text += &self.expression(depth - 1);
            }
            text += part;
        }
        text
    }

    fn program(&mut self) -> String {
        let mut text = String::from("(define g 5) (define saved #f)");
        for head in ["p0 n a b", "p1 n a b", "p2 n a b", "rest n a . b"] {
            let (leaf, body) = (self.expression(0), self.expression(4));
            text += &format!("(define ({head}) (tick) (if (< n 1) {leaf} {body}))\n");
        }
        // No call of `q` among them, which would not end.
        let [a, b] = [(); 2].map(|()| self.expression(0));
        text += &format!("(define (q n a b) (if (< n 1) (cons a b) (q (- n 1) {a} {b})))\n");
        text + "(cons (run (lambda () (p0 4 1 '(2)))) (run (lambda () (p1 3 '(1) 2))))"
    }
}

/// Random programs answer the same compiled and interpreted, with a collection
/// at every few polls too, and where code leaves at every few of its tests.
#[test]
fn compiled_programs_answer_as_the_interpreters_do() {
    let (mut answers, rounds) = (Vec::new(), if cfg!(debug_assertions) { 12 } else { 60 });
    let (first, times) = seeds();
    for round in 0..rounds * times {
        let exits = |every| Switches {
            exit_every: Some(every),
            ..Mode::Eager.into()
        };
        // New ones each time: a mark that a program sets stays.
        let stress = |interval| VmBackend::with_gc_mode(GcMode::Stress(interval));
        let every = [1, 2, 3, 5, 7, 11, 29][round as usize % 7];
        let sides = [
            (VmBackend::new(), Mode::Off.into()),
            (VmBackend::new(), Mode::Eager.into()),
            (stress(89 + 40 * (round as usize % 60)), Mode::Eager.into()),
            (stress(1_013), exits(every)),
        ];
        let sides = sides.map(|(backend, switches)| interpreter(backend, switches));
        let [Some(off), Some(eager), Some(stressed), Some(exiting)] = sides else {
            return;
        };
        for side in [&off, &eager, &stressed, &exiting] {
            evaluate(side, PROLOGUE);
        }
        for seed in 0..40 {
            let program = Random(first + round * 1_000 + seed).program();
            let answer = evaluate(&off, &program);
            for (side, is) in [
                (&eager, "compiled"),
                (&stressed, "stressed"),
                (&exiting, "leaving"),
            ] {
                let text = || format!("{is}, {first} + {round} * 1000 + {seed}: {program}");
                assert_eq!(evaluate(side, &program), answer, "{}", text());
            }
            answers.push(answer);
        }
    }
    // They are not all alike.
    let count = answers.len();
    answers.sort();
    answers.dedup();
    assert!(answers.len() > count / 4, "{} of {count}", answers.len());
}

/// A stack that a recursion fills is full at the same call, and is found so as
/// often; one that has to be granted more on the way is; and what the frames
/// hold is there on the way back.
#[test]
fn a_recursion_fills_the_stack_as_the_interpreters_does() {
    let program = "
        (define depth (vector 0))
        (define (down n) (vector-set! depth 0 n) (+ 1 (down (+ n 1))))
        (define (count n) (if (= n 0) 0 (+ 1 (count (- n 1)))))
        (define (down-by-list n . l) (vector-set! depth 0 n) (+ 1 (apply down-by-list (+ n 1) l)))
        (define (fill down)
          (call/cc (lambda (k) (with-exception-handler (lambda (e) (k (vector-ref depth 0))) (lambda () (down 0))))))
        (list (fill down) (fill down) (count 30000) (fill down) (fill down-by-list) (fill down-by-list))";
    let answers = [Mode::Off, Mode::Eager].map(|mode| {
        let mut config = HeapConfig::new();
        config.max_stack(4 << 20);
        let interpreter = interpreter(VmBackend::with_config(&config), mode)?;
        Some(evaluate(&interpreter, program))
    });
    let [Some(off), eager] = answers else {
        panic!("the interpreter runs everywhere");
    };
    assert!(off.contains(" 30000 "), "{off}");
    assert_eq!(eager.unwrap_or_else(|| off.clone()), off);
}

/// A call and a turn of a loop are polls that count, one each, in a build that
/// counts them: so the collections come at the same ones. But for a tail
/// `apply`, where the interpreter has two.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "a plain build counts none of them")]
fn compiled_polls_count_as_the_interpreters_do() {
    let program = "
        (import (patina debug))
        (define (fib n) (if (< n 2) n (+ (fib (- n 1)) (fib (- n 2)))))
        (define (loop n) (if (= n 0) 0 (loop (- n 1))))
        (define (even n) (if (= n 0) #t (odd (- n 1))))
        (define (odd n) (if (= n 0) #f (even (- n 1))))
        (define (all . l) l)
        (define (others n) (if (= n 0) 0 (begin (all n) (apply all '(1)) (others (- n 1)))))
        (define (primitives p n) (if (> n 0) (begin (p n) (primitives p (- n 1)))))
        (define (collections) (cdr (assq 'collections (gc-stats))))
        (define before (collections))
        (fib 12) (loop 3000) (even 3000) (others 1000) (primitives list 3000)
        (- (collections) before)";
    let counts = [Mode::Off, Mode::Eager].map(|mode| {
        let backend = VmBackend::with_gc_mode(GcMode::Stress(97));
        interpreter(backend, mode).map(|interpreter| evaluate(&interpreter, program))
    });
    if let [Some(off), Some(eager)] = counts {
        assert_eq!(eager, off);
        assert!(off.parse::<usize>().unwrap() > 60, "{off}");
    }
}

/// Loops of compiled code that call nothing else end at an interrupt: in one
/// procedure, which has no entry on the way, and in two.
#[test]
fn an_interrupt_ends_a_compiled_loop() {
    for program in [
        "(define (spin n) (spin n)) (spin 0)",
        "(let loop ((n 0)) (loop n))",
        "(define (ping n) (pong n)) (define (pong n) (ping n)) (ping 0)",
    ] {
        let Some(interpreter) = interpreter(VmBackend::new(), Mode::Eager) else {
            return;
        };
        let handle = interpreter.interrupt_handle();
        let waits = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            handle.post(event::SIGNAL);
        });
        let answer = evaluate(&interpreter, program);
        assert!(answer.contains("nterrupt"), "{answer}");
        waits.join().unwrap();
        assert_eq!(evaluate(&interpreter, "(+ 1 2)"), "3");
    }
}

/// What a procedure that is called redefines is seen where the call comes back,
/// and a loop whose own name is given another procedure goes there. One that
/// calls itself with too few arguments has the error.
#[test]
fn compiled_code_sees_what_its_callees_redefine() {
    let program = "
        (define (twice p) (let ((a (car p))) (change #t) (cons a (car p))))
        (define (change now) (if now (set! car cdr)))
        (change #f) ; compiled code calls what is compiled already
        (define (loop n sum) (if (= n 7) (set! loop other)) (if (= n 0) sum (loop (- n 1) (+ sum n))))
        (define (other n sum) (list 'other n sum))
        (define first-loop loop)
        (define (wrong n) (if (= n 0) 'end (wrong)))
        (define (try thunk)
          (call/cc (lambda (k) (with-exception-handler (lambda (e) (k 'raised)) thunk))))
        (list (twice '(1 . 2)) (loop 10 0) (first-loop 6 0) (loop 1 2)
              (try (lambda () (wrong 1))) (wrong 0))";
    let answer = "((1 . 2) (other 6 34) (other 5 6) (other 1 2) raised end)";
    for mode in [Mode::Off, Mode::Eager] {
        if let Some(interpreter) = interpreter(VmBackend::new(), mode) {
            assert_eq!(evaluate(&interpreter, program), answer);
        }
    }
}

/// Where an abort lands, the handlers are the prompt's again (#922), among them
/// the one it was made in, and they stay while compiled code runs there. The
/// one that this handler had installed is gone with it.
#[test]
fn the_handlers_where_an_abort_lands_outlast_compiled_calls() {
    let program = "
        (import (scheme base))
        (define tag (make-continuation-prompt-tag 'p))
        (define (returns v) v)
        (define (aborts e)
          (if (eq? e 'probe)
              'installed
              (with-exception-handler (lambda (e) 'gone)
                                      (lambda () (cons 1 (abort-current-continuation tag e))))))
        (define (prompts)
          (call-with-continuation-prompt
            (lambda ()
              (with-exception-handler (lambda (e) (raise 'again))
                                      (lambda () (raise 'first))))
            tag
            (lambda (v) (let ((w (returns v))) (cons w (raise-continuable 'probe))))))
        (list (returns 1)
              (with-exception-handler (lambda (e) 'outer)
                (lambda () (with-exception-handler aborts prompts))))";
    for mode in [Mode::Off, Mode::Eager] {
        if let Some(interpreter) = interpreter(VmBackend::new(), mode) {
            assert_eq!(evaluate(&interpreter, program), "(1 (again . installed))");
        }
    }
}

/// A body whose fragments would be too much code together has none.
#[test]
fn a_body_of_too_many_calls_is_the_interpreters() {
    let Some(mut state) = machine(Mode::Eager) else {
        return;
    };
    let one = Instruction::LoadImmediate {
        dst: 0,
        val: fixnum(1),
    };
    let ret = Instruction::Return { val: 0 };
    let (callee, _) = closure_of(&mut state, body(vec![one, ret.clone()], vec![], 0));
    // Of n calls that may each be left out the fragments have about n²
    // instructions: each has all that follows its own.
    for (calls, compiled) in [(28, true), (33, false)] {
        let mut instructions = vec![Instruction::LoadConst { dst: 1, idx: 0 }];
        for _ in 0..calls {
            let target = instructions.len() + 2;
            let call = Instruction::Call {
                dst: 0,
                func: 1,
                args: vec![],
            };
            instructions.extend([Instruction::JumpUnless { cond: 1, target }, call]);
        }
        instructions.push(ret.clone());
        let (closure, code) = closure_of(&mut state, body(instructions, vec![callee], 0));
        assert_eq!(call(&mut state, closure, &[]).unwrap(), fixnum(1));
        assert_eq!(code.tier.entry() != 0, compiled, "{calls}");
    }
}
