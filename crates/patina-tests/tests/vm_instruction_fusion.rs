//! Semantic tests for the P5 fused/immediate instruction forms
//! (`TestJumpUnless`, a test with a literal, `AddImm`/`SubImm`) and return
//! threading. These run against `VmBackend` explicitly — the fusions only
//! exist in the VM — and pin the R7RS redefinition semantics the deopt
//! paths must preserve.

mod common;
use common::eval_program_vm as eval;

#[test]
fn fused_not_branch_takes_both_arms() {
    assert_eq!(
        eval("(define (f a b) (if (not (< a b)) 'ge 'lt)) (list (f 2 1) (f 1 2))"),
        "(ge lt)"
    );
}

#[test]
fn fused_predicates_take_both_arms() {
    // Every fusable predicate, both outcomes, through a fused branch.
    assert_eq!(
        eval(
            "(define (t-null x) (if (null? x) 'y 'n)) \
             (define (t-pair x) (if (pair? x) 'y 'n)) \
             (define (t-vec x) (if (vector? x) 'y 'n)) \
             (define (t-eq a b) (if (eq? a b) 'y 'n)) \
             (define (t-lt a b) (if (< a b) 'y 'n)) \
             (define (t-numeq a b) (if (= a b) 'y 'n)) \
             (list (t-null '()) (t-null 1) \
                   (t-pair '(1)) (t-pair 1) \
                   (t-vec #(1)) (t-vec 1) \
                   (t-eq 'a 'a) (t-eq 'a 'b) \
                   (t-lt 1 2) (t-lt 2 1) \
                   (t-numeq 1 1) (t-numeq 1 2))"
        ),
        "(y n y n y n y n y n y n)"
    );
}

#[test]
fn fused_comparison_falls_back_for_non_fixnums() {
    // The fixnum fast path can't judge these, so the fused branch falls
    // through to the registry handler and the kept JumpUnless — the result
    // must match the unfused opcode exactly, across the numeric tower.
    assert_eq!(
        eval(
            "(define (t-lt a b) (if (< a b) 'y 'n)) \
             (define (t-numeq a b) (if (= a b) 'y 'n)) \
             (list (t-lt 1.5 2) (t-lt 2 1.5) (t-lt 1/2 3/4) \
                   (t-numeq 1.0 1) (t-numeq 1/2 1/2) (t-numeq 2.5 1))"
        ),
        "(y n y y y n)"
    );
}

/// Evaluate on the VM and return the error text (panics if it succeeds).
fn eval_err(code: &str) -> String {
    let interp = patina_interpreter::Interpreter::new(patina_vm::VmBackend::new());
    match interp.eval_program(code) {
        Ok(v) => panic!("expected an error, got: {v:?}\n{code}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn fused_and_unfused_agree_for_every_predicate() {
    // The fast paths of the fused and unfused forms are separate code, so
    // pin that they answer identically across the operand kinds each
    // predicate can meet — including the ones only one form fast-paths.
    let vals = [
        "'()", "'(1 2)", "#(1)", "1", "1.5", "1/2", "'sym", "\"s\"", "#t", "#f",
    ];
    for pred in ["null?", "pair?", "vector?", "symbol?", "not"] {
        for v in vals {
            let fused = eval(&format!("(define (f x) (if ({pred} x) 'y 'n)) (f {v})"));
            let unfused = eval(&format!("(define (g x) ({pred} x)) (if (g {v}) 'y 'n)"));
            assert_eq!(fused, unfused, "{pred} on {v}");
        }
    }
    for pred in ["eq?", "<", ">", "<=", ">=", "="] {
        for a in ["1", "1.5", "1/2", "2"] {
            for b in ["1", "1.5", "1/2", "2"] {
                let fused = eval(&format!(
                    "(define (f x y) (if ({pred} x y) 'y 'n)) (f {a} {b})"
                ));
                let unfused = eval(&format!(
                    "(define (g x y) ({pred} x y)) (if (g {a} {b}) 'y 'n)"
                ));
                assert_eq!(fused, unfused, "{pred} on {a} {b}");
            }
        }
    }
}

#[test]
fn fused_comparison_type_error_matches_unfused() {
    // The fused site's slow path calls the same registry handler as the
    // unfused opcode, so a type error must read identically. `(if (< a b) …)`
    // fuses; returning `(< a b)` does not.
    let fused = eval_err("(define (f a b) (if (< a b) 1 0)) (f 1 'x)");
    let unfused = eval_err("(define (g a b) (< a b)) (g 1 'x)");
    assert_eq!(fused, unfused, "fused site must report the same error");
}

#[test]
fn fused_predicate_deoptimizes_on_rebind() {
    // Rebinding a fused predicate must change what an already-compiled
    // branch site tests: null? becomes "is it the symbol none?".
    assert_eq!(
        eval(
            "(define (f x) (if (null? x) 'empty 'full)) \
             (define r1 (f '())) \
             (define null? (lambda (v) (eq? v 'none))) \
             (list r1 (f '()) (f 'none))"
        ),
        "(empty full empty)"
    );
}

#[test]
fn fused_site_deoptimizes_when_its_predicate_is_not_its_units_first_global() {
    // The predicate is the second global its unit names, after `h`, so the
    // fused site's link index is not 0: a deoptimization that read another
    // entry of the unit's link table than the site's own would call `h`,
    // which takes no arguments (#836).
    assert_eq!(
        eval(
            "(define (h) 0) (define (f x) (h) (if (null? x) 'empty 'full)) \
             (define null? (lambda (v) #f)) (f '())"
        ),
        "full"
    );
}

#[test]
fn deopt_through_fused_site_keeps_tail_loop_flat() {
    // A rebound predicate at a fused site deopts into a closure call every
    // iteration, inside a tail-recursive loop. The site's next instruction
    // is the kept `JumpUnless` (not a `Return`), so the deopt must NOT take
    // the tail-call path — and the loop's own tail call must still work.
    // Verified separately to run in flat memory (11 MB max RSS at 200k).
    assert_eq!(
        eval(
            "(define (count n acc) (if (null? n) acc (count (cdr n) (+ acc 1)))) \
             (define lst (let loop ((i 0) (a '())) \
                           (if (= i 50000) a (loop (+ i 1) (cons i a))))) \
             (define before (count lst 0)) \
             (define null? (lambda (v) (eq? v '()))) \
             (list before (count lst 0))"
        ),
        "(50000 50000)"
    );
}

#[test]
fn fused_not_branch_deoptimizes_on_rebind() {
    // After `not` is rebound to the identity function, the already-compiled
    // fused site must call the new binding (a closure — the deopt path
    // re-enters the VM) and branch on its result: (f #f) now tests #f
    // itself (falsy → else), (f 17) tests 17 (truthy → then).
    assert_eq!(
        eval(
            "(define (f x) (if (not x) 'a 'b)) \
             (define r1 (f #f)) \
             (define not (lambda (v) v)) \
             (list r1 (f #f) (f 17))"
        ),
        "(a b a)"
    );
}

/// A test of one operand names register 0 for the operand it does not have,
/// and its slow path must not read it: here it is `k`, which nothing reads
/// again, so that the collection has cleared it (#1410). A check build
/// refuses the read of a cleared register.
#[test]
fn a_rebound_test_of_one_operand_reads_no_second() {
    assert_eq!(
        common::eval_program_vm(
            "(import (scheme base) (patina debug))
             (define (f k x) (pair? k) (gc) (if (null? x) 'a 'b))
             (define before (f (list 1) '()))
             (set! null? (lambda (x) (eq? x 5)))
             (list before (f (list 1) '()) (f (list 1) 5))"
        ),
        "(a b a)"
    );
}

#[test]
fn imm_forms_compute_and_fall_back() {
    // Fixnum fast paths, plus the non-fixnum operand falling back to the
    // registry handler (float contagion preserved).
    assert_eq!(
        eval(
            "(define (dec x) (- x 1)) \
             (define (inc x) (+ x 1)) \
             (define (small? x) (< x 5)) \
             (define (zero-like? x) (= x 0)) \
             (list (dec 10) (inc 1.5) (small? 4) (small? 5) (zero-like? 0) (zero-like? 1))"
        ),
        "(9 2.5 #t #f #t #f)"
    );
}

#[test]
fn imm_overflow_promotes_to_bignum() {
    // Fixnum overflow on the imm fast path must promote exactly like the
    // register form: fall back to the registry handler.
    assert_eq!(
        eval("(define (inc x) (+ x 1)) (inc 4611686018427387903)"),
        "4611686018427387904"
    );
}

#[test]
fn imm_deopt_preserves_operand_order() {
    // The regression that shaped the design: after `set! - +` the deopt
    // callee is not commutative-compatible with any operand shuffling —
    // `(- x 1)` must reach the rebound procedure as (x, 1) exactly.
    assert_eq!(eval("(define (dec x) (- x 1)) (set! - +) (dec 10)"), "11");
    assert_eq!(eval("(define (g) (+ 40 2)) (set! + -) (g)"), "38");
}

#[test]
fn threaded_return_branches_produce_correct_values() {
    // Both arms of a tail `if` now return directly (Move+Jump threaded to
    // Return); deep recursion through the threaded base case stays correct.
    assert_eq!(
        eval(
            "(define (count n) (if (= n 0) 'done (count (- n 1)))) \
             (count 100000)"
        ),
        "done"
    );
}

/// A comparison with a literal, rebound: the procedure is given the operand
/// and the literal, in their order, and its answer is the comparison's, as a
/// value and in a branch (#1425).
#[test]
fn a_rebound_comparison_with_a_literal_is_given_both_operands() {
    for name in ["<", ">", "<=", ">=", "="] {
        assert_eq!(
            eval(&format!(
                "(define (value x) ({name} x -3))
                 (define (branch x) (if ({name} x -3) 'yes 'no))
                 (define before (list (value -3) (branch -3)))
                 (set! {name} (lambda (a b) (if (symbol? a) #f (list a b))))
                 (list before (value 7) (branch 7) (value 'a) (branch 'a))"
            )),
            match name {
                "<" | ">" => "((#f no) (7 -3) yes #f no)",
                _ => "((#t yes) (7 -3) yes #f no)",
            },
            "{name}"
        );
    }
}

/// Every composition of `car` and `cdr` takes the steps its name spells, and
/// refuses what has no pair on the way, as the steps themselves do.
#[test]
fn every_cxr_takes_its_names_steps() {
    let tree = "'((((a . b) . (c . d)) . ((e . f) . (g . h))) . (((i . j) . (k . l)) . ((m . n) . (o . p))))";
    for length in 2..=4 {
        for bits in 0..1 << length {
            let letters: Vec<char> = (0..length)
                .map(|i| if bits >> i & 1 == 1 { 'a' } else { 'd' })
                .collect();
            let name = format!("c{}r", letters.iter().collect::<String>());
            let steps = letters
                .iter()
                .rev()
                .fold("x".to_string(), |x, step| format!("(c{step}r {x})"));
            let ask = |call: &str, x: &str| {
                eval(&format!(
                    "(import (scheme base) (scheme cxr))
                     (define (f x) {call})
                     (guard (e (#t (error-object-message e))) (f {x}))"
                ))
            };
            let call = format!("({name} x)");
            for x in [tree, "'((a . b) . (c . d))", "'(a . b)", "5"] {
                assert_eq!(ask(&call, x), ask(&steps, x), "({name} {x})");
            }
        }
    }
}

/// A composition whose name the program rebinds is the program's procedure at
/// a site compiled before.
#[test]
fn a_rebound_cxr_is_called() {
    assert_eq!(
        eval(
            "(define (second x) (cadr x))
             (define before (second '(1 2)))
             (set! cadr (lambda (x) (list 'mine x)))
             (list before (second '(1 2)))"
        ),
        "(2 (mine (1 2)))"
    );
}

/// A call of a primitive with a count of arguments it does not take is an
/// error where it is made, and not where its code is loaded; and one with
/// more arguments than the machine stages is made as any other (#1425).
#[test]
fn a_primitives_count_of_arguments_is_settled_when_code_is_loaded() {
    assert_eq!(
        eval(
            "(define (wrong call?) (if call? (string-length \"a\" \"b\") 'not-called))
             (list (wrong #f)
                   (guard (e (#t 'refused)) (wrong #t))
                   (vector 1 2 3 4 5 6 7 8)
                   (vector 1 2 3 4 5 6 7 8 9))"
        ),
        "(not-called refused #(1 2 3 4 5 6 7 8) #(1 2 3 4 5 6 7 8 9))"
    );
}
