//! How long machine code is there (#1441, §5.11): until its unit goes, up to a
//! limit, and not at all where the host says so. And what `(jit-stats)` counts.

use super::calls::{evaluate, interpreter};
use super::*;
use crate::VmBackend;
use patina_core::HeapConfig;
use patina_interpreter::Interpreter;

const BLOCK: usize = 64 << 10;

/// `(jit-stats)`'s counts of `names`. The form that reads them may be compiled
/// and is then among them.
fn counts<const N: usize>(interpreter: &Interpreter<VmBackend>, names: [&str; N]) -> [usize; N] {
    evaluate(interpreter, "(import (patina debug))");
    names.map(|name| {
        let count = evaluate(interpreter, &format!("(cdr (assq '{name} (jit-stats)))"));
        count.parse().unwrap_or_else(|_| panic!("{name}: {count}"))
    })
}

/// A form's code goes when the form is done. So does that of a closure once
/// nothing has it, whether it was evaluated, defined anew or kept in a list.
#[test]
fn machine_code_goes_with_its_unit() {
    let Some(interpreter) = interpreter(VmBackend::new(), Mode::Eager) else {
        return;
    };
    evaluate(&interpreter, "(import (scheme eval) (scheme repl))");
    let at_first = counts(&interpreter, ["bodies", "block-bytes"]);
    let large = "(+ x (car (cons x x)) (car (cons x x)) (car (cons x x)))";
    let mut forms = (0..).map(|n| (n, format!("(lambda (x) (- {large} {n}))")));
    let mut run = |wrap: &dyn Fn(&str) -> String| {
        for (n, form) in forms.by_ref().take(400) {
            assert_eq!(evaluate(&interpreter, &wrap(&form)), (4 - n).to_string());
        }
        evaluate(&interpreter, "(gc)");
        counts(&interpreter, ["bodies", "block-bytes"])
    };
    // Far more than a block each time, if it stayed.
    let applied = run(&|form| format!("({form} 1)"));
    let evaluated = run(&|form| format!("((eval '{form} (interaction-environment)) 1)"));
    let redefined = run(&|form| format!("(begin (define f {form}) (f 1))"));
    for [bodies, bytes] in [applied, evaluated, redefined] {
        assert!(
            bodies <= at_first[0] + 5,
            "{bodies} bodies from {at_first:?}"
        );
        assert!(bytes <= at_first[1] + BLOCK, "{bytes} from {at_first:?}");
    }
    evaluate(&interpreter, "(define kept '())");
    let kept = run(&|form| format!("(begin (set! kept (cons {form} kept)) ((car kept) 1))"));
    assert!(kept[0] >= at_first[0] + 400 && kept[1] >= at_first[1] + 2 * BLOCK);
    // They run after others have gone, and go then.
    let sum = "(let sum ((l kept) (s 0)) (if (null? l) s (sum (cdr l) (+ s ((car l) 1)))))";
    let answer = (1200..1600).map(|n| 4 - n).sum::<i64>().to_string();
    assert_eq!(evaluate(&interpreter, sum), answer);
    evaluate(&interpreter, "(set! kept '()) (gc)");
    let [bodies, bytes] = counts(&interpreter, ["bodies", "block-bytes"]);
    assert!(bodies <= at_first[0] + 6 && bytes <= at_first[1] + BLOCK);
}

/// A machine that may have no more code runs the rest interpreted, compiles
/// nothing for it, and compiles again once some has gone.
#[test]
fn a_full_machine_compiles_again_once_code_goes() {
    let Some(interpreter) = interpreter(VmBackend::new(), Mode::Eager) else {
        return;
    };
    let small = Jit::new(Mode::Eager, BLOCK);
    let machine = interpreter.backend().machine();
    machine.borrow_mut().replace_compiled_tier(small);
    let form = "(lambda (x) (+ x (car (cons x x)) (car (cons x x)) (car (cons x x))))";
    let keep = format!("(set! kept (cons {form} kept)) ((car kept) 2)");
    evaluate(&interpreter, "(define kept '())");
    for _ in 0..400 {
        assert_eq!(evaluate(&interpreter, &keep), "8");
    }
    let names = ["bodies-compiled", "bodies-refused", "block-bytes"];
    let [compiled, refused, bytes] = counts(&interpreter, names);
    assert!(compiled >= 50 && refused >= 200, "{compiled}, {refused}");
    assert_eq!(bytes, BLOCK);
    let translated = |interpreter: &_| counts(interpreter, ["instructions-compiled"]);
    let before = translated(&interpreter);
    assert_eq!(evaluate(&interpreter, &keep), "8");
    assert_eq!(
        translated(&interpreter),
        before,
        "nothing is translated in vain"
    );
    // The newest is not compiled while one that is keeps the block, and is once
    // there is room, after as many entries again.
    evaluate(
        &interpreter,
        "(define newest (car kept)) (define oldest (list-ref kept 399)) (set! kept '()) (gc)",
    );
    let compiled = || {
        let newest = interpreter.lookup("newest").unwrap();
        let machine = machine.borrow();
        let desc = (machine.heap().borrow()).get_vm_closure_code(interpreter.raw_value(&newest));
        machine.code_ref(desc.unwrap()).unwrap().tier.entry() != 0
    };
    let twice = || assert_eq!(evaluate(&interpreter, "(newest 2) (newest 2)"), "8");
    twice();
    assert_eq!(counts(&interpreter, ["bodies", "block-bytes"]), [1, BLOCK]);
    assert_eq!(translated(&interpreter), before);
    assert!(!compiled());
    evaluate(&interpreter, "(set! oldest #f) (gc)");
    for _ in 0..4 {
        twice();
    }
    assert!(compiled());
    assert_eq!(evaluate(&interpreter, "(newest 2)"), "8");
}

/// The code is a part of what the heap holds, and has a 16th of its limit at
/// most. A host can have less of it, or none.
#[test]
fn the_heap_counts_and_limits_machine_code() {
    let tier = |config: &HeapConfig| {
        let interpreter = Interpreter::new(VmBackend::with_config(config));
        evaluate(&interpreter, "(import (scheme base) (patina debug))");
        let tier = evaluate(&interpreter, "(cdr (assq 'tier (jit-stats)))");
        let limit =
            (tier == "on" || tier == "eager").then(|| counts(&interpreter, ["block-limit"]));
        (tier, limit.map(|[limit]| limit))
    };
    let (default, limit) = tier(&HeapConfig::new());
    assert_eq!(tier(HeapConfig::new().max_code(0)).1, None);
    if limit.is_some() {
        assert_eq!(limit, Some(8 << 20), "{default}");
        assert_eq!(tier(HeapConfig::new().max_code(0)).0, "off");
        assert_eq!(tier(HeapConfig::new().max_code(3 << 20)).1, Some(3 << 20));
        assert_eq!(tier(HeapConfig::new().max_heap(64 << 20)).1, Some(4 << 20));
    }
    let Some(interpreter) = interpreter(VmBackend::new(), Mode::Eager) else {
        return;
    };
    let code_bytes = "(cdr (assq 'code-bytes (gc-stats)))";
    let read = |form: &str| evaluate(&interpreter, form).parse::<usize>().unwrap();
    evaluate(&interpreter, "(define (f x) (car x))");
    counts(&interpreter, []);
    let before = read(code_bytes);
    let [blocks] = counts(&interpreter, ["block-bytes"]);
    assert!(
        blocks > 0 && before > blocks,
        "{before} bytes, {blocks} of blocks"
    );
}

/// Each time that compiled code leaves is counted once, by where it was.
#[test]
fn what_leaves_is_counted_by_its_kind() {
    let Some(interpreter) = interpreter(VmBackend::new(), Mode::Eager) else {
        return;
    };
    let machine = interpreter.backend().machine();
    let exits = |program: &str| {
        let kinds = ["call-exits", "return-exits", "other-exits", "failures"];
        let now = || {
            let (tier, stats) = Jit::stats(machine.borrow().jit.as_ref());
            assert_eq!(tier, "eager");
            kinds.map(|kind| stats.iter().find(|(name, _)| *name == kind).unwrap().1)
        };
        let before = now();
        let record = |left| machine.borrow().jit.as_ref().unwrap().left_at.replace(left);
        record(Some(Vec::new()));
        let answer = evaluate(&interpreter, program);
        let after = now();
        let left = record(None).unwrap();
        let counts = [0, 1, 2, 3].map(|kind| after[kind] - before[kind]);
        assert_eq!(counts.iter().sum::<u64>(), left.len() as u64, "{program}");
        (answer, counts)
    };
    evaluate(
        &interpreter,
        "(define p (make-parameter 7))
         (define (calls f) (+ 1 (f)))
         (define (makes) (string-append \"a\" (symbol->string 'b)))
         (define (stores x) (set! g x))
         (define g cdr)
         (define (fails x) (length x))
         (define (safely f x)
           (call/cc (lambda (k) (with-exception-handler (lambda (e) (k 0)) (lambda () (f x))))))
         (calls p) (makes) (stores 1) (fails '()) (safely fails '())",
    );
    // A form's own return is the last, and the interpreter's.
    assert_eq!(exits("(makes)"), ("\"ab\"".into(), [0, 1, 0, 0]));
    assert_eq!(exits("(calls p)"), ("8".into(), [1, 1, 0, 0]));
    evaluate(&interpreter, "(set! g car)");
    assert_eq!(exits("(stores 1)").1[2], 1);
    let [fine, failing] = ["'()", "5"].map(|x| exits(&format!("(safely fails {x})")));
    assert_eq!((fine.1[3], failing.1[3]), (0, 1));
    assert_eq!((&*fine.0, &*failing.0), ("0", "0"));
}
