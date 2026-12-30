//! `&heap-exhausted` (5e.9, #1057; `PRD/GC_PRD.md` §17.3), row by row, on
//! both backends: what a program is raised where its heap's limit has no
//! room even after a collection.
//!
//! It is raised in two places. A call that asks for a large object raises
//! before it has changed anything. And the safe point whose collection
//! finds the heap full raises, whatever the program was doing there. The
//! handler then runs in what is left of the memory kept in reserve, with
//! everything the program holds still held.
//!
//! No reference implementation raises a condition here, so the answers have
//! no oracle: they are the ruling on #1057, pinned. chibi collects on and on
//! at its limit, and Gauche ends the process (PRD §17.3).
//!
//! What the process does where no program handles the condition, and where
//! there is no safe point to raise from, is `heap_max_cli.rs`'s, in
//! `patina-repl`.

mod common;
use patina_interpreter::{Backend, HeapConfig, Interpreter};

/// The limit the rows run under. A 16th of it, 2 MiB, is the reserve.
const LIMIT: u64 = 32 << 20;

/// How an error that nothing handled is rendered: its first line, after this.
const ERROR: &str = "<error>";

const PRELUDE: &str = "\
(import (scheme base) (patina limits) (patina debug))
(define mib 1048576)
(define kept '())
;; Keeps objects of `n` elements for good, one after another.
(define (keep n) (set! kept (cons (make-vector n 0) kept)) (keep n))
(define limit (cdr (assq 'heap-limit (gc-stats))))
;; What is held may be over the limit, by what is charged outside the heap.
(define (what e)
  (let ((says (error-object-irritants e)))
    (list (heap-exhausted? e) (stack-exhausted? e) (error-object? e)
          (error-object-message e) (length says) (car says)
          (< 0 (cadr says) (* 2 limit)))))
;; What the condition of a program that repeats `step` says grew most.
(define (grew step)
  (guard (e ((heap-exhausted? e) (set! kept '()) (list-ref (error-object-irritants e) 2)))
    (let loop () (step) (loop))))
";

const CONDITION: &str = "(#t #f #t \"heap exhausted\" 3 33554432 #t)";

struct Row {
    name: &'static str,
    program: &'static str,
    answer: &'static str,
}

const ROWS: &[Row] = &[
    Row {
        name: "a call that asks for more than the limit",
        program: "(guard (e (#t (what e))) (make-vector 100000000 0))",
        answer: CONDITION,
    },
    Row {
        name: "a call that asks for more than what is held leaves",
        program: "(define table (make-vector (* 2 mib) 0))
(guard (e (#t (what e))) (make-vector (* 2 mib) 0))",
        answer: CONDITION,
    },
    Row {
        name: "a safe point, for a program that keeps small objects",
        program: "(guard (e (#t (what e))) (keep 1))",
        answer: CONDITION,
    },
    Row {
        name: "every kind of large object is refused",
        program: "(define (refused? thunk) (guard (e (#t (heap-exhausted? e))) (thunk) #f))
(define text (make-string mib #\\a))
(define table (make-vector (* 5 (quotient mib 2)) 0))
(map refused?
  (list (lambda () (make-vector (* 2 mib) 0))
        (lambda () (make-string (* 4 mib) #\\a))
        (lambda () (make-bytevector (* 16 mib) 0))
        (lambda () (make-list mib 0))
        (lambda () (string-append text text))
        (lambda () (vector->list table))
        (lambda () (vector-copy (vector 1 2)))
        (lambda () (utf8->string (make-bytevector (* 3 mib) 97)))))",
        answer: "(#t #t #t #t #t #t #f #t)",
    },
    Row {
        name: "a refused call has changed nothing, and a smaller one answers",
        program: "(define v (make-vector 10 1))
(define n (guard (e (#t (vector-length v))) (set! v (make-vector 100000000 0)) 'made))
(list n (vector-length (make-vector mib 0)))",
        answer: "(10 1048576)",
    },
    // The names are `(gc-stats)`'s (5g.3, #1059).
    Row {
        name: "the condition says what the program's own data grew by",
        program: "(list (grew (lambda () (set! kept (cons 1 kept))))
      (grew (lambda () (set! kept (cons (make-vector 100 0) kept)))))",
        answer: "(live-bytes live-bytes)",
    },
    Row {
        name: "the condition names text outside the heap",
        program: "(define port (open-output-string))
(grew (lambda () (write-string \"0123456789012345678901234567890123456789\" port)))",
        answer: "external-bytes",
    },
    Row {
        name: "the condition names a count, as of ports",
        program: "(grew (lambda () (set! kept (cons (open-input-string \"text\") kept))))",
        answer: "ports",
    },
    Row {
        name: "the condition names compiled code",
        program: "(import (scheme eval))
(define here (environment '(scheme base)))
(grew (lambda () (set! kept (cons (eval '(lambda (x) (list x (vector x x) x)) here) kept))))",
        answer: "code-bytes",
    },
    Row {
        name: "the condition of a request that is too large names nothing",
        program: "(define table (make-vector (* 3 (quotient mib 2)) 0))
(define (grew-at-call n)
  (guard (e (#t (list-ref (error-object-irritants e) 2))) (make-vector n (vector-ref table 0))))
(list (grew-at-call 100000000) (grew-at-call (* 5 (quotient mib 2))))",
        answer: "(#f #f)",
    },
    Row {
        name: "a program that lets go of what it held carries on",
        program: "(define (round)
  (guard (e ((heap-exhausted? e) (set! kept '()) (vector-length (make-vector (* 3 mib) 0))))
    (keep 100)))
(list (round) (round) (round))",
        answer: "(3145728 3145728 3145728)",
    },
    Row {
        name: "a handler has room with everything still held",
        program: "(call/cc (lambda (k)
  (with-exception-handler
    (lambda (e)
      (k (list (heap-exhausted? e) (> (length kept) 1000)
               (length (map (lambda (x) (list x x)) (vector->list (make-vector 1000 1)))))))
    (lambda () (keep 100)))))",
        answer: "(#t #t 1000)",
    },
    Row {
        name: "a handler that keeps more is raised another",
        program: "(guard (outer (#t (list 'outer (heap-exhausted? outer))))
  (guard (inner ((heap-exhausted? inner) (keep 100)))
    (keep 100)))",
        answer: "(outer #t)",
    },
    Row {
        name: "a guard that declines raises the same condition again",
        program: "(define first #f)
(guard (outer (#t (eq? outer first)))
  (guard (inner ((begin (set! first inner) #f) 'never))
    (keep 100)))",
        answer: "#t",
    },
    Row {
        name: "after thunks run on the way to a guard",
        program: "(define trace '())
(define (note x) (set! trace (cons x trace)))
(guard (e (#t (note 'caught) trace))
  (dynamic-wind (lambda () (note 'in)) (lambda () (keep 100)) (lambda () (note 'out))))",
        answer: "(caught out in)",
    },
    Row {
        name: "a loop in tail position with nothing but the loop to raise from",
        program: "(guard (e (#t (heap-exhausted? e)))
  (let loop ((l '())) (loop (cons 1 l))))",
        answer: "#t",
    },
    // On the VM the returns of a recursion are no polls, and collect and
    // raise only near the limit (#1205).
    Row {
        name: "a recursion that keeps an object at each return",
        program: "(define (keep-back n)
  (if (= n 0) '() (cons (keep-back (- n 1)) (make-vector 100 0))))
(call/cc (lambda (k)
  (with-exception-handler
    (lambda (e) (k (heap-exhausted? e)))
    (lambda () (keep-back 100000) 'made))))",
        answer: "#t",
    },
    Row {
        name: "text kept in a port, outside the heap",
        program: "(define port (open-output-string))
(guard (e (#t (heap-exhausted? e)))
  (let loop () (write-string \"0123456789012345678901234567890123456789\" port) (loop)))",
        answer: "#t",
    },
    Row {
        name: "in a procedure that Rust calls, where nothing collects",
        program: "(import (prefix (only (test from-rust) member) in-rust:))
(define (inside thunk) (in-rust:member 1 '(1) (lambda (a b) (thunk))))
(define (large) (make-vector 100000000 0))
(list (guard (e (#t (heap-exhausted? e))) (inside large))
      (inside (lambda () (guard (e (#t (heap-exhausted? e))) (large) #f))))",
        answer: "(#t (1))",
    },
    Row {
        name: "nothing else is the condition",
        program: "(map heap-exhausted?
  (list (guard (e (#t e)) (error \"heap exhausted\" 33554432))
        (guard (e (#t e)) (raise 'heap-exhausted))
        (guard (e (#t e)) (vector-ref (vector) 1))
        \"heap exhausted\" 33554432 #f))",
        answer: "(#f #f #f #f #f #f)",
    },
    // Objects over 256 B take empty blocks, so what the first half leaves
    // between those it keeps is no room for the second (#1345). A collection
    // for each block of the reserve would be 64.
    Row {
        name: "a heap whose room is in pieces, after a few collections",
        program: "(define (collections) (cdr (assq 'collections (gc-stats))))
(define (half n)
  (if (> n 0)
      (begin (make-vector 100 0) (set! kept (cons (make-vector 100 0) kept)) (half (- n 1)))))
(half 12000)
(define before (collections))
(guard (e (#t (list (heap-exhausted? e) (< (- (collections) before) 20))))
  (keep 100))",
        answer: "(#t #t)",
    },
];

/// `program` after the prelude: its value, or its error's first line.
fn answer<B: Backend>(interp: &Interpreter<B>, program: &str) -> String {
    match interp.eval_program(program) {
        Ok(value) => interp.display_tagged(&value),
        Err(e) => {
            let text = e.to_string();
            format!("{ERROR} {}", text.lines().next().unwrap_or(""))
        }
    }
}

fn config() -> HeapConfig {
    let mut config = HeapConfig::new();
    config.max_heap(LIMIT);
    config
}

fn on_both(program: &str) -> [(&'static str, String); 2] {
    let vm = common::with_calls_from_rust(Interpreter::new_vm_with_config(&config()));
    let vm = answer(&vm, program);
    let tree_walker =
        common::with_calls_from_rust(Interpreter::new_tree_walker_with_config(&config()));
    [("vm", vm), ("tree-walker", answer(&tree_walker, program))]
}

#[test]
fn a_full_heap_raises_a_condition() {
    let mut wrong = String::new();
    for row in ROWS {
        for (backend, answer) in on_both(&format!("{PRELUDE}{}", row.program)) {
            if answer != row.answer {
                let (name, expected) = (row.name, row.answer);
                wrong += &format!("{backend}: {name}\n  {answer}\n  expected {expected}\n");
            }
        }
    }
    assert!(wrong.is_empty(), "\n{wrong}");
}

/// A library's load runs long with nothing collected, on the VM the
/// expansion of each form and on the tree-walker the whole of one that a call
/// asks for, and could take the heap past its limit with no way to raise. So
/// it has a collection first where the limit may have no room for that (5g.6,
/// #1059): once, since the library is small, and not where there is room.
#[test]
fn a_load_has_a_collection_first_where_there_may_be_no_room() {
    fn collections<B: Backend>(interp: Interpreter<B>, live: usize, load: &str) -> String {
        // Garbage enough to be worth it, and under what brings a collection
        // by itself, a third of it in a check build.
        let fill = format!(
            "{PRELUDE}(import (scheme eval))
(define (collections) (cdr (assq 'collections (gc-stats))))
(define table (make-vector (* {live} (quotient mib 8)) 0))
(gc)
(define before (begin (make-vector (* 3 (quotient mib 8)) 0) (collections)))"
        );
        assert!(!answer(&interp, &fill).starts_with(ERROR));
        assert!(!answer(&interp, load).starts_with(ERROR));
        answer(&interp, "(- (collections) before)")
    }
    let mut config = HeapConfig::new();
    config.max_heap(64 << 20);
    for load in ["(environment '(srfi 8))", "(import (srfi 8))"] {
        let vm = |live| collections(Interpreter::new_vm_with_config(&config), live, load);
        assert_eq!((vm(36), vm(44)), ("0".into(), "1".into()), "vm: {load}");
        let tree_walker = |live| {
            let interp = Interpreter::new_tree_walker_with_config(&config);
            collections(interp, live, load)
        };
        let room = if load.starts_with("(import") { 36 } else { 20 };
        assert_eq!(
            (tree_walker(room), tree_walker(room + 10)),
            ("0".into(), "1".into()),
            "tree-walker: {load}"
        );
    }
}

/// Uncaught, it is an error of the form that raised it: the interpreter
/// evaluates the next one, whose heap has the room back.
#[test]
fn an_interpreter_outlives_a_form_that_filled_its_heap() {
    fn outlives<B: Backend>(interp: &Interpreter<B>) {
        let error = answer(
            interp,
            &format!("{PRELUDE}(let loop ((l '())) (loop (cons 1 l)))"),
        );
        assert!(error.starts_with(ERROR), "{error}");
        assert!(error.contains("heap exhausted: "), "{error}");
        assert!(
            error.contains("33554432") && error.contains("--heap-max"),
            "{error}"
        );
        assert!(error.contains("what grew most is `live-bytes`"), "{error}");
        let next = answer(interp, "(vector-length (make-vector (* 3 mib) 0))");
        assert_eq!(next, "3145728");
    }
    outlives(&Interpreter::new_vm_with_config(&config()));
    outlives(&Interpreter::new_tree_walker_with_config(&config()));
}

/// A handler that needs more than the reserve has left is raised another
/// condition, and with no handler for that one the form is abandoned, as
/// where nothing handles an error: the interpreter goes on with the next
/// form. Its after thunks run first (#776), with room for what they allocate.
#[test]
fn a_form_whose_handler_has_no_room_is_abandoned() {
    fn abandoned<B: Backend>(interp: &Interpreter<B>) {
        let form = "
(define trace '())
(define (note x) (set! trace (cons x trace)))
(define level (make-parameter 0))
(parameterize ((level 1))
  (dynamic-wind
    (lambda () (note 'in))
    (lambda ()
      (with-exception-handler
        (lambda (e) (note 'handler) (keep 100))
        (lambda () (keep 100))))
    (lambda () (note 'out))))";
        let error = answer(interp, &format!("{PRELUDE}{form}"));
        assert!(error.starts_with(ERROR), "{error}");
        assert!(error.contains("heap exhausted: "), "{error}");
        let next = answer(
            interp,
            "(set! kept '()) (list trace (level) (vector-length (make-vector (* 3 mib) 0)))",
        );
        assert_eq!(next, "((out handler in) 0 3145728)");
    }
    abandoned(&Interpreter::new_vm_with_config(&config()));
    abandoned(&Interpreter::new_tree_walker_with_config(&config()));
}

/// A `guard` catches from a recursion so deep that the heap has no room to
/// capture it (#1346), on the VM the copy of the stack and on the tree-walker
/// the frames that it charges. One whose clauses all decline raises the
/// condition again from the guard, so that no before-thunk runs again.
#[test]
fn a_guard_catches_where_its_capture_has_no_room() {
    let deep = "
(define (keep-in n) (if (= n 0) '() (cons (make-vector 10 0) (keep-in (- n 1)))))
(define trace '())
(define (note x) (set! trace (cons x trace)))
(define (noted thunk)
  (dynamic-wind (lambda () (note 'in)) thunk (lambda () (note 'out))))";
    for (guarded, expected) in [
        ("(guard (e (else (what e))) (keep-in 1000000))", CONDITION),
        ("(guard (e (#t (what e))) (keep-in 1000000))", CONDITION),
        (
            "(guard (e ((heap-exhausted? e) (what e))) (keep-in 1000000))",
            CONDITION,
        ),
        (
            "(guard (e ((heap-exhausted? e) => list)) (keep-in 1000000))",
            "(#t)",
        ),
        (
            "(guard (outer ((heap-exhausted? outer) (reverse trace)))
  (guard (inner ((string? inner) 'never))
    (noted (lambda () (keep-in 1000000)))))",
            "(in out)",
        ),
        // There is nothing for a handler to return to.
        (
            "(guard (outer ((heap-exhausted? outer) 'same) (#t 'secondary))
  (with-exception-handler
    (lambda (condition) 'returned)
    (lambda () (guard (inner ((string? inner) 'never)) (keep-in 1000000)))))",
            "secondary",
        ),
    ] {
        for (backend, answer) in on_both(&format!("{PRELUDE}{deep}{guarded}")) {
            assert_eq!(answer, expected, "{backend}: {guarded}");
        }
    }
}

/// So it does for a condition of another kind, whose raise finds no room for
/// the capture: the stack's own, where the cap is more than the heap may
/// hold, as it is by default on a machine of more than 16 GiB, and an error.
#[test]
fn a_guard_catches_another_condition_where_its_capture_has_no_room() {
    let mut config = config();
    config.max_stack(64 << 20);
    for (program, expected) in [
        (
            "(define (deep n) (+ 1 (deep (+ n 1))))
(guard (e ((stack-exhausted? e) 'caught)) (deep 0))",
            "caught",
        ),
        (
            "(define (deep n) (+ 1 (deep (+ n 1))))
(guard (e ((stack-exhausted? e) 'outer)) (guard (e ((string? e) 'inner)) (deep 0)))",
            "outer",
        ),
        (
            "(define table (make-vector (* 3 mib) 0))
(define (deep n) (if (= n 0) (error \"deep\" n) (+ 1 (deep (- n 1)))))
(guard (e ((heap-exhausted? e) 'full) ((error-object? e) (error-object-message e)))
  (deep 200000))",
            "\"deep\"",
        ),
    ] {
        let vm = Interpreter::new_vm_with_config(&config);
        assert_eq!(answer(&vm, &format!("{PRELUDE}{program}")), expected);
    }
}

/// A `guard` whose last clause is `else` or tests `#t` has no use for the
/// raise's continuation, and does not capture it: on the VM, what a raise
/// allocates then does not grow with the depth of the stack.
#[test]
fn a_guard_that_never_declines_captures_nothing() {
    let vm = Interpreter::new_vm_with_config(&config());
    let program = |last: &str| {
        format!(
            "{PRELUDE}
(define (allocated) (cdr (assq 'bytes-allocated (gc-stats))))
(define (deep n) (if (= n 0) (raise 'x) (+ 1 (deep (- n 1)))))
(define (spent n)
  (let ((before (allocated)))
    (guard (e {last}) (deep n))
    (- (allocated) before)))
(spent 10)
(> (- (spent 10000) (spent 10)) 100000)"
        )
    };
    assert_eq!(answer(&vm, &program("(else e)")), "#f");
    assert_eq!(answer(&vm, &program("(#t e)")), "#f");
    assert_eq!(answer(&vm, &program("((symbol? e) e)")), "#t");
}

/// The VM's captures copy the stack into the heap, and are refused as any
/// large object is, full or delimited.
#[test]
fn a_capture_that_does_not_fit_is_refused() {
    let vm = Interpreter::new_vm_with_config(&config());
    let program = format!(
        "{PRELUDE}
(define table (make-vector (* 2 mib) 0))
(define (deep n thunk) (if (= n 0) (thunk) (+ 1 (deep (- n 1) thunk))))
(define (refused? capture)
  (call/cc (lambda (escape)
    (with-exception-handler
      (lambda (e) (escape (heap-exhausted? e)))
      (lambda ()
        (call-with-continuation-prompt (lambda ()
          (deep 150000 (lambda () (capture (lambda (k) 0)))))))))))
(list (refused? call/cc) (refused? call-with-composable-continuation)
      (refused? (lambda (receiver) (receiver #f))))"
    );
    assert_eq!(answer(&vm, &program), "(#t #t 150000)");
}
