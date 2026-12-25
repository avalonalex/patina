//! Garbage collection through real evaluation — **tree-walker** backend.
//!
//! The backend-independent cases live in `common::gc_shared_tests!` and are
//! invoked here against `eval_program_tree_walker`, with `gc_vm.rs` doing the
//! same for the VM. That split is deliberate: several cases assert on
//! `(gc-stats)` counters, which legitimately differ between the backends, so
//! the both-backends helpers cannot serve them. Everything in this file is
//! therefore tree-walker-only — use `eval_program_tree_walker`, not
//! `assert_program_eval_to`, or the timing guard below silently measures the
//! VM too. See `docs/GC_DESIGN.md` §5.1.

// The bare-value `eval_*` forms (#605), deprecated until stage 5e removes them.
#![allow(deprecated)]

#[macro_use]
mod common;
use common::*;
use patina_interpreter::Backend;

gc_shared_tests!(
    eval_program_tree_walker,
    eval_program_tree_walker_gc_off,
    eval_program_tree_walker_zeal
);

#[test]
fn closure_environment_survives_collection() {
    // The counter's captured environment is reachable only through the
    // closure on the heap — if the closure's env edge were untraced, the
    // captured binding would be swept.
    let code = r#"
        (import (patina debug))
        (define (make-counter)
          (let ((n 0))
            (lambda () (set! n (+ n 1)) n)))
        (define c (make-counter))
        (c)
        (gc)
        (c)
        (c)
    "#;
    assert_eq!(eval_program_tree_walker(code), "3");
}

#[test]
fn the_polls_finish_a_collection_s_sweep_before_the_next() {
    // A collection leaves the sweep of its blocks to the polls after it
    // (5e.5, #1057): the 400,000 dropped pairs fill 196 blocks, whose
    // metadata takes four slices, and the loop between the collections
    // polls a thousand times. So the second one reads no block entry of the
    // first's sweep in its pause, which grew with a dropped peak (#616), and
    // the poll word is back at the stack limit, or the loop's every call
    // would take the slow path.
    let interp = tree_walker_interpreter_gc_off();
    let answer = interp
        .eval_program_owned(
            "(import (scheme base) (patina debug))
             (define (spin n) (if (= n 0) 'done (spin (- n 1))))
             (define peak (make-list 400000 0))
             (set! peak #f)
             (gc)
             (spin 1000)
             (gc)
             (spin 1000)",
        )
        .map(|v| interp.display_tagged(&v));
    assert_eq!(answer.expect("the program"), "done");
    let heap = interp.backend().heap().borrow();
    assert_eq!(heap.gc_last_blocks_left(), 0);
    assert!(
        !heap.mutator().sweep_posted(),
        "a slice left after 1,000 polls"
    );
}

#[test]
fn collection_inside_higher_order_primitive_on_the_detached_context() {
    // `gc_shared_tests!`'s `collection_inside_a_comparator_the_internal_member_calls`
    // walk, called from Rust through the evaluator's own `ApplyContext`
    // rather than from a program (#622). No loop runs above
    // it, so nothing deferred the comparator's trampoline: it was outermost,
    // collected the list that only `member`'s Rust frame held, and the walk's
    // next step read a freed pair. The detached context now defers its runs
    // as a holder (`GcDeferGuard::holding`), as a machine's nested loop does.
    use patina_core::TaggedValue;
    use patina_primitives::ApplyContext;
    let interp = tree_walker_interpreter();
    interp
        .eval_program(
            "(import (patina debug) (only (patina internal lists) member))
             (define compare (lambda (x y) (gc) (= x y)))",
        )
        .expect("setup");
    let member = interp.eval_str("member").expect("member");
    let compare = interp.eval_str("compare").expect("compare");
    // Made in Rust, which cannot collect, so it is reachable from nothing
    // but the call's arguments: not a global, and not the value of the last
    // evaluation either.
    let list = interp
        .backend()
        .heap()
        .borrow()
        .list_from_iter((1..=4).map(TaggedValue::fixnum).collect::<Vec<_>>());
    let found = interp
        .evaluator()
        .apply_proc(member, vec![TaggedValue::fixnum(3), list, compare])
        .expect("member");
    assert_eq!(interp.display_tagged(found), "(3 4)");
}

#[test]
fn collection_at_deep_call_depth_preserves_suspended_values() {
    // Larceny family 6: Local -> ContEnv -> Local was still traced
    // recursively despite the evaluator's trampoline. A collection while
    // thousands of non-tail calls were suspended overflowed the Rust stack.
    // Each frame retains a different heap pair used only after its recursive
    // call returns, so skipping the deep roots cannot make this test pass.
    let code = r#"
        (import (patina debug))
        (define before (cdr (assq 'collections (gc-stats))))
        (define (nest n)
          (if (= n 0)
              (begin (gc) 0)
              (let ((saved (cons n '())))
                (let ((result (nest (- n 1))))
                  (+ result (car saved))))))
        (define result (nest 50000))
        (list result (> (cdr (assq 'collections (gc-stats))) before))
    "#;
    assert_eq!(eval_program_tree_walker(code), "(1250025000 #t)");
}

#[test]
fn deeply_nested_continuations_collect_promptly() {
    // Regression guard: continuation environments are a persistent Rc list
    // whose nodes each capture the chain below them, so tracing without
    // dedup is exponential — this shape measured 6.8 s for a single
    // collection at depth 26 before the continuation environments' dedup
    // (now `walks::cont_env`) was introduced.
    // Nothing here should take a perceptible amount of time.
    let code = r#"
        (import (patina debug))
        (define (nest n)
          (if (= n 0)
              (begin (gc) 0)
              (+ 1 (nest (- n 1)))))
        (nest 30)
    "#;
    let start = std::time::Instant::now();
    assert_eq!(eval_program_tree_walker(code), "30");
    let elapsed = start.elapsed();
    assert!(
        elapsed.as_secs() < 10,
        "collection at continuation depth 30 took {elapsed:?} — tracing is likely exponential again"
    );
}

#[test]
fn code_units_read_zero_on_the_tree_walker() {
    // `code-units` (#836) counts the VM's loaded code units. The
    // tree-walker loads no code, so it reads 0 on every reading, never `#f`:
    // before and after `eval`s of forms that make closures, while a
    // procedure `eval` compiled is kept, and after collections. `gc_vm.rs`
    // has the VM's readings of the same shapes, with fifty forms where this
    // runs ten: the count is 0 however many run, and under zeal, which
    // collects at each of the tree-walker's outermost safe points, the test
    // made 12,780 collections with fifty and makes 3,084 with ten
    // (2026-11-08), against 3,358 for the rest of this target. Under zeal
    // too. Each `(gc)` is written where it runs, once a call, so that the
    // zeal half's check that zeal collected beyond the program's `(gc)`s
    // counts every one of them.
    assert_gc_and_zeal_eval_to(
        r#"
        (import (scheme base) (scheme eval) (patina debug))
        (define (units) (cdr (assq 'code-units (gc-stats))))
        (define env (environment '(scheme base)))
        (define (closing i) `(car (map (lambda (x) (+ x ,i)) (list 1 2 3))))
        (define (run-forms make-form)
          (let loop ((i 0))
            (if (< i 10) (begin (eval (make-form i) env) (loop (+ i 1))))))
        (define keep #f)
        (define u0 #f) (define u1 #f) (define u2 #f) (define u3 #f)
        (set! u0 (begin (gc) (gc) (units)))
        (set! u1 (begin (run-forms closing) (units)))
        (set! u2 (begin (set! keep (eval '(lambda (x) (* x 3)) env)) (units)))
        (set! u3 (begin (gc) (gc) (units)))
        (list (keep 14) u0 u1 u2 u3)
        "#,
        "(42 0 0 0 0)",
    );
}

#[test]
fn a_library_body_s_code_quoting_its_own_procedure_is_released() {
    // R-D's program (#838's audit), which the VM answers the same way
    // since #942 (`gc_vm.rs`'s
    // `a_library_body_s_code_quoting_its_own_procedure_lets_it_go`; until
    // then `(3 1 1)`, #866). Here `g`, which the library's namespace holds, is a closure
    // of the namespace the `environment` made, and its body quotes `f`;
    // nothing outside the old namespace holds either, so after the
    // redefinition the old namespace goes, and with it the one the first
    // `environment` made: one namespace under `base` at `held` and at
    // `dropped`. Under zeal too.
    assert_gc_and_zeal_eval_to(&library_body_quoting_its_own_procedure(), "(3 -1 -1)");
}

#[test]
fn a_specifier_namespace_is_given_back_once_whatever_else_holds_it() {
    // The tree-walker's twin of `gc_vm.rs`'s
    // `a_specifier_namespace_a_unit_also_holds_is_given_back_once_whichever_lets_go_last`
    // (ruling 6 (iv) on #782, #992). Here a namespace's other holders are
    // host payload entries: a closure an `eval` made in it holds it as its
    // frame, and a capture made in it through its `CpsContinuation`. Each
    // case a fresh `(environment ...)`: (a) the specifier and a closure die
    // in one collection, both entries queued, and classification gives the
    // charge up; (b) the specifier dies alone; (c) the closure died in an
    // earlier collection while the specifier lived, then as (b); (d) the
    // specifier dies while the closure lives, which keeps the namespace and
    // its charge (one namespace more), and the closure dies after, the
    // namespace's last holder, given back in the drain (no specifier's
    // entry is queued then); (e) the specifier dies with a capture made in
    // its namespace, a holder the count does not see, given back in the
    // drain. Each reading two `(gc)`s after: the namespace count back where
    // it started, and the external bytes less the slab's within 4 KB of it
    // (the macros' bodies in them, #1026, the same at every reading: the
    // program defines no macro after its import), where a namespace weighs
    // about 32 KB, so that a charge kept reads
    // about +32 KB and one given back twice -32 KB (or a debug build's
    // panic). Under zeal too.
    assert_gc_and_zeal_eval_to(
        r#"
        (import (scheme base) (scheme eval) (patina debug))
        (define (stat key) (cdr (assq key (gc-stats))))
        (define (reading) (list (stat 'namespaces)
                                (- (stat 'external-bytes) (stat 'host-payload-bytes)
                                   (stat 'host-frame-bytes))))
        (define spec #f) (define proc #f) (define k #f)
        (define r0 #f) (define ra #f) (define rb #f) (define rc #f)
        (define rd #f) (define re #f) (define rf #f)
        (set! spec (environment '(scheme base)))
        (eval '(+ 1 2) spec)
        (set! spec #f)
        (set! r0 (begin (gc) (gc) (reading)))
        (set! spec (environment '(scheme base)))
        (set! proc (eval '(lambda (x) (* x 2)) spec))
        (set! spec #f)
        (set! proc #f)
        (set! ra (begin (gc) (gc) (reading)))
        (set! spec (environment '(scheme base)))
        (eval '(+ 1 2) spec)
        (set! spec #f)
        (set! rb (begin (gc) (gc) (reading)))
        (set! spec (environment '(scheme base)))
        (set! proc (eval '(lambda (x) x) spec))
        (set! proc #f)
        (gc)
        (set! spec #f)
        (set! rc (begin (gc) (gc) (reading)))
        (set! spec (environment '(scheme base)))
        (set! proc (eval '(lambda (x) (* x 3)) spec))
        (set! spec #f)
        (set! rd (begin (gc) (gc) (reading)))
        (set! proc #f)
        (set! re (begin (gc) (gc) (reading)))
        (set! spec (environment '(scheme base)))
        (set! k (eval '(call-with-current-continuation (lambda (k) k)) spec))
        (set! spec #f)
        (set! k #f)
        (set! rf (begin (gc) (gc) (reading)))
        (define (near r) (< (abs (- (cadr r) (cadr r0))) 4096))
        (list (- (car ra) (car r0)) (- (car rb) (car r0)) (- (car rc) (car r0))
              (near ra) (near rb) (near rc)
              (- (car rd) (car r0)) (> (- (cadr rd) (cadr r0)) 16384)
              (- (car re) (car r0)) (near re)
              (- (car rf) (car r0)) (near rf))
        "#,
        "(0 0 0 #t #t #t 1 #t 0 #t 0 #t)",
    );
}

#[test]
fn metadata_bytes_counts_the_blocks_the_pairs_claimed() {
    // `metadata-bytes` (5a.5, #1053) is the metadata and block table of the
    // blocks the spaces have claimed, 2,064 B a block. The pairs are in
    // them since 5b.5 (#1054): the startup's pairs claim some, 20,000 more
    // pairs (320 KB, ten blocks) claim at least four blocks more, and a
    // collection leaves them claimed, free or not. The startup may leave
    // claimed blocks empty for them to use first, since its closures die in
    // blocks of their own (5c.5, #1055). `gc_vm.rs` has the same test for
    // the VM.
    // The collection may leave one block more: `gc-stats` answers a flonum,
    // which is in the blocks since 5c.10 and claims its lane's first there.
    let answer = eval_program_tree_walker(
        r#"
        (import (scheme base) (patina debug))
        (define (metadata) (cdr (assq 'metadata-bytes (gc-stats))))
        (define m0 (metadata))
        (define junk (let loop ((i 0) (acc '())) (if (< i 20000) (loop (+ i 1) (cons (make-vector 4 i) acc)) acc)))
        (define m1 (metadata))
        (define m2 (begin (set! junk #f) (gc) (metadata)))
        (list (> m0 0) (= 0 (modulo m0 2064)) (= 0 (modulo m1 2064))
              (>= (- m1 m0) (* 4 2064)) (<= m1 m2 (+ m1 2064)))
        "#,
    );
    assert_eq!(answer, "(#t #t #t #t #t)");
}
