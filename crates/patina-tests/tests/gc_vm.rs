//! Garbage collection through real evaluation — **VM** backend.
//!
//! The backend-independent cases live in `common::gc_shared_tests!` and are
//! invoked here against `eval_program_vm`, with `gc_tree_walker.rs` doing the
//! same for the tree-walker. The shared cases take a single-backend evaluator
//! because several assert on `(gc-stats)` counters, which legitimately differ
//! between the backends.
//!
//! This file keeps only the tests that target VM machinery a heap scan cannot
//! reach: continuation objects, `CallFrame::closure`, boxed upvalues,
//! and several values on their way to a consumer. See `docs/GC_DESIGN.md` §5.2.

#[macro_use]
mod common;
use common::*;

gc_shared_tests!(
    eval_program_vm,
    eval_program_vm_gc_off,
    eval_program_vm_zeal
);

#[test]
fn closure_free_vars_survive_collection() {
    // A collection inside the closure's body, which then reads and writes
    // its free variable through its frame's `closure`.
    assert_gc_eval_to(
        r#"
        (import (patina debug))
        (define (make-counter)
          (let ((n 0))
            (lambda () (gc) (set! n (+ n 1)) n)))
        (define c (make-counter))
        (c)
        (c)
        (c)
        "#,
        "3",
    );
}

#[test]
fn mutable_boxed_upvalue_survives_collection() {
    // `set!` on a captured variable boxes it as a MutableCell reached only
    // through the closure's free_vars.
    assert_gc_eval_to(
        r#"
        (import (patina debug))
        (define (make-acc)
          (let ((total '()))
            (lambda (x) (set! total (cons x total)) (gc) total)))
        (define a (make-acc))
        (a 1) (a 2)
        (a 3)
        "#,
        "(3 2 1)",
    );
}

#[test]
fn continuation_in_heap_data_survives_collections_and_invokes() {
    // A continuation is a heap object (#945; until then a weak side table's
    // entry, design §9.5): it must stay invocable as long as it is
    // reachable — here only through a heap vector, across two collections,
    // re-entering top level twice.
    assert_gc_eval_to(
        r#"
        (import (patina debug))
        (define saved (vector #f))
        (define count 0)
        (define result
          (+ 1 (call/cc (lambda (k) (vector-set! saved 0 k) 1))))
        (set! count (+ count 1))
        (gc)
        (if (< count 3) ((vector-ref saved 0) 41))
        result
        "#,
        "42",
    );
}

#[test]
fn dead_captures_are_collected() {
    // The §9.5 blowup: dropped `call/cc` captures once pinned their ref
    // objects and snapshots forever through a strong side table. 20 000
    // dead captures must leave no more than noise behind after a
    // collection; since #945 each is one heap object, which nothing roots.
    //
    // Read in bytes, which name no arena (5a.0.8, #1053): `bytes-allocated`
    // less `bytes-reclaimed` rises with every allocation and falls only at
    // a collection (and where an external charge is given back, which no
    // capture holds), so they also catch the collection
    // gone, where `live-bytes`, fixed between collections, would read the
    // last automatic one's figure. 2,172 B, against 8.0 MB with the last
    // `(gc)` removed and 6.9 MB with the captures kept (2026-12-06). The
    // collections must have run and reclaimed the captures, each a granule
    // or more. The
    // bound allows one block beside the noise: the `(gc-stats)` read after
    // the last `(gc)` conses, and a block pair's refill charges its whole
    // hole, up to a block, at once (5b.4, #1054).
    let granule = patina_gc::layout::GRANULE as i64;
    let block = patina_gc::space::blocks::BLOCK as i64;
    let code = r#"
        (import (patina debug))
        (define (stat key) (cdr (assq key (gc-stats))))
        BLOCKS
        (define (in-use) (- (stat 'bytes-allocated) (stat 'bytes-reclaimed) (blocks)))
        (define (churn n)
          (if (> n 0) (begin (call/cc (lambda (k) 1)) (churn (- n 1)))))
        (gc)
        (define collections (stat 'collections))
        (define reclaimed (stat 'bytes-reclaimed))
        (define before (in-use))
        (churn 20000)
        (gc)
        (list (- (stat 'collections) collections)
              (- (stat 'bytes-reclaimed) reclaimed)
              (- (in-use) before))
        "#
    .replace("BLOCKS", common::BLOCKS);
    let [ran, freed, grown] = integers(eval_program_vm, &code)[..] else {
        panic!("expected three counts from\n{code}")
    };
    assert!(ran >= 1, "no collection ran across the captures");
    assert!(
        freed >= 20_000 * granule,
        "the collections freed {freed} bytes, under 20,000 captures"
    );
    assert!(
        grown < 200 * granule + block,
        "allocated less reclaimed grew by {grown} across 20,000 dead captures and a collection"
    );
}

#[test]
fn multiple_values_survive_collection() {
    // Several values travel as one `#<values>` object, held by a register
    // alone until the consumer takes its elements.
    assert_gc_eval_to(
        r#"
        (import (patina debug))
        (call-with-values
          (lambda () (gc) (values 1 2 3))
          (lambda (a b c) (+ a b c)))
        "#,
        "6",
    );
}

// This pins VM register retirement, not a guarantee about exactly when the
// tree-walker releases discarded CPS results.
#[test]
fn discarded_results_and_both_branch_tests_release_the_key() {
    for condition in ["#t", "#f"] {
        assert_gc_eval_to(
            &format!(
                "(import (scheme base) (scheme ephemeron) (patina debug))
                 (define key (list 'key))
                 (define e (make-ephemeron key 'datum))
                 (define (drop!)
                   key
                   (if (begin key {condition}) key key)
                   (reference-barrier key)
                   (set! key #f)
                   (gc)
                   (ephemeron-broken? e))
                 (drop!)"
            ),
            "#t",
        );
    }
}

#[test]
fn replacing_a_captured_local_releases_its_previous_value() {
    assert_gc_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define (drop!)
           (define keys (list (list 'dead) (list 'live)))
           (define current (lambda () keys))
           (define e (make-ephemeron (car keys) 'datum))
           (set! keys (reverse (reverse (cdr keys))))
           (gc)
           (list (ephemeron-broken? e) (current)))
         (drop!)",
        "(#t ((live)))",
    );
}

#[test]
fn wide_pending_operands_survive_collection() {
    let operands = (0..80).map(|n| format!("(list {n}) ")).collect::<String>();
    assert_gc_eval_to(
        &format!(
            "(import (patina debug))
             (map car (list {operands} (begin (gc) (list 80))))"
        ),
        &format!(
            "({})",
            (0..81).map(|n| n.to_string()).collect::<Vec<_>>().join(" ")
        ),
    );
}

#[test]
fn rebound_control_operator_keeps_operands_after_a_larger_expression() {
    assert_gc_eval_to(
        "(import (patina debug))
         (define (run)
           (list (list 1 2 3 4 5) (list 6 7 8 9 10))
           (call-with-values (lambda () (list 'alive)) (lambda (x) x)))
         (set! call-with-values (lambda (producer consumer)
                                  (gc) (consumer (producer))))
         (run)",
        "(alive)",
    );
}

#[test]
fn code_units_do_not_grow_across_forms_a_collection_lets_go() {
    // `code-units` (#836) counts the units the VM has loaded and not let go.
    // Fifty `eval`s of fresh forms that make no closure each let their unit
    // go as the form returns, so the count reads as it did before them.
    // Fifty that make a closure, which dies with the form, are each kept by
    // the closure's count until a collection frees it, and two `(gc)`s let
    // them all go: the count after them reads as the count before. A unit
    // nothing can run that a collection did not let go would leave the
    // count above where it started. Collecting only where `(gc)` asks, the
    // second batch is counted until then, fifty more; at every outermost
    // safe point each goes at the one after it, and the call that reads the
    // count is one; in the environment's mode, anywhere between.
    //
    // The last reading follows fifty more of them and a single `(gc)`,
    // which frees their closures and lets their units go before it returns,
    // so the count reads as it did before them in every mode: a write of
    // the count before the collection's release, which a second `(gc)`
    // would correct, leaves it fifty above where collection waits for
    // `(gc)`. One collection is enough here because no form's code quotes a
    // closure: a closure only a released unit's constants reach is marked
    // by the collection that releases that unit, and goes at the next.
    //
    // Each reading is taken in the form that did the work before it, with
    // no form loaded between: a load writes the count afresh, and would
    // hide a release that did not. Every reading form counts its own unit,
    // the same one each time. Both batches run once first, so that whatever
    // their first run keeps for good is kept before the first reading. The
    // count is positive, if only for the units the program's own procedures
    // keep; its value is held to the VM's table of units by
    // `the_heaps_count_of_code_units_is_the_tables_size` in `vm_state.rs`,
    // since these readings, compared with each other, would pass a count
    // off by a constant.
    let code = r#"
        (import (scheme base) (scheme eval) (patina debug))
        (define (units) (cdr (assq 'code-units (gc-stats))))
        (define (settled) (gc) (gc) (units))
        (define env (environment '(scheme base)))
        (define (plain i) (list '+ i 1))
        (define (closing i) `(car (map (lambda (x) (+ x ,i)) (list 1 2 3))))
        (define (run-forms make-form)
          (let loop ((i 0))
            (if (< i 50) (begin (eval (make-form i) env) (loop (+ i 1))))))
        (define u0 #f) (define u1 #f) (define u2 #f) (define u3 #f) (define u4 #f)
        (run-forms plain)
        (run-forms closing)
        (set! u0 (settled))
        (set! u1 (begin (run-forms plain) (units)))
        (set! u2 (begin (run-forms closing) (units)))
        (set! u3 (settled))
        (set! u4 (begin (run-forms closing) (gc) (units)))
        (list (> u0 0) (- u1 u0) (- u2 u0) (- u3 u0) (- u4 u0))
        "#;
    assert_eq!(eval_program_vm_gc_off(code), "(#t 0 50 0 0)");
    assert_eq!(eval_program_vm_zeal(code), "(#t 0 0 0 0)");
    let plain = eval_program_vm(code);
    let readings: Vec<&str> = plain
        .trim_matches(|c| c == '(' || c == ')')
        .split_whitespace()
        .collect();
    let [positive, after_plain, closing, after_gc, after_one_gc] = readings[..] else {
        panic!("expected five readings: {plain}")
    };
    assert_eq!(
        (positive, after_plain, after_gc, after_one_gc),
        ("#t", "0", "0", "0"),
        "readings {plain}"
    );
    assert!(
        closing.parse::<i64>().is_ok_and(|n| (0..=50).contains(&n)),
        "the forms that made closures read {closing} units above the start: {plain}"
    );
}

#[test]
fn code_units_count_a_unit_a_live_closure_keeps() {
    // A procedure `eval` compiled keeps its unit for as long as it lives:
    // `keep` holds it, and the count is one above the reading before it, as
    // it is after two `(gc)`s, which leave the unit loaded because the
    // closure is live. Once `keep` lets the closure go, one `(gc)` frees it
    // and lets the unit go before it returns, and the count reads as it did
    // before. Each reading is taken in the form that did the work before
    // it, as in `code_units_do_not_grow_across_forms_a_collection_lets_go`.
    // `eval` is warmed up first, its closure dropped and collected before
    // the first reading. Under zeal too, with a collection at every
    // outermost safe point. Each `(gc)` is written where it runs, once a
    // call, so that the zeal half's check that zeal collected beyond the
    // program's `(gc)`s counts every one of them.
    assert_gc_and_zeal_eval_to(
        r#"
        (import (scheme base) (scheme eval) (patina debug))
        (define (units) (cdr (assq 'code-units (gc-stats))))
        (define env (environment '(scheme base)))
        (define keep (eval '(lambda (x) (* x 3)) env))
        (define answer #f)
        (define u0 #f) (define u1 #f) (define u2 #f) (define u3 #f)
        (set! keep #f)
        (set! u0 (begin (gc) (gc) (units)))
        (set! u1 (begin (set! keep (eval '(lambda (x) (* x 3)) env)) (units)))
        (set! u2 (begin (gc) (gc) (units)))
        (set! answer (keep 14))
        (set! u3 (begin (set! keep #f) (gc) (units)))
        (list answer (> u0 0) (- u1 u0) (- u2 u0) (- u3 u0))
        "#,
        "(42 #t 1 1 0)",
    );
}

#[test]
fn a_paced_collection_leaves_the_namespaces_its_code_release_drops_out_of_l() {
    // A unit's link table holds the namespace it was linked in (#836), so a
    // namespace `environment` made, with a procedure compiled in it, lives
    // until the collection that frees the procedure releases its unit, and
    // that is after the sweep has read the external bytes. The sweep's L
    // counted every such namespace made since the last collection, about
    // 32 KB each, and the threshold, max(8 MiB, 2·L), followed them: each
    // collection of this loop came about 1.76 times further off than the
    // one before, and its garbage grew without bound (345 MiB resident at
    // 32,000 cycles, where the settled L holds 21). The collection's finish
    // settles L once the units are released
    // (`GcController::finish_collection`).
    //
    // One form runs a thousand cycles, each a fresh namespace, a procedure
    // compiled in it, called and dropped: about 35 MB, four collections 8
    // MiB apart. After each cycle the loop reads `(gc-stats)`, and where the
    // count of collections has moved, the L and the threshold the collection
    // left. Each L is within 1 MiB of the L two `(gc)`s left before the
    // loop (about 40 KB above it: the cycle's own namespace and the
    // readings), where the sweep's L was 7 MiB above it at the first; each
    // threshold is the 8 MiB floor, where it was 14 MiB after the first;
    // and there are at least three such collections, where the growing
    // interval allowed two.
    //
    // Sized on a cycle of about 39 KB, nearly all of it the namespace: four
    // collections in the thousand cycles, at cycles 214, 428, 642 and 856.
    // A cycle under 25 KB makes fewer than three, and wants more cycles.
    //
    // The interpreter collects at the adaptive threshold whatever the
    // lane's variable says, so the stress lane asserts the same as a plain
    // run: stress and zeal collect every few allocations, each collection
    // finding at most the last cycle's namespace dead, and replace the
    // threshold this reads.
    let code = r#"
        (import (scheme base) (scheme eval) (patina debug))
        (define (stat key) (cdr (assq key (gc-stats))))
        (define (cycle)
          ((eval '(lambda (x) (* x 2)) (environment '(scheme base))) 21))
        (define (run n)
          (let loop ((i 0) (seen (stat 'collections)) (readings '()))
            (if (= i n)
                (reverse readings)
                (begin
                  (cycle)
                  (let* ((stats (gc-stats))
                         (now (cdr (assq 'collections stats))))
                    (loop (+ i 1)
                          now
                          (if (= now seen)
                              readings
                              (cons (list (cdr (assq 'live-bytes stats))
                                          (cdr (assq 'bytes-trigger stats)))
                                    readings))))))))
        (cycle)
        (gc)
        (gc)
        (define base (stat 'live-bytes))
        (define floor-bytes (stat 'bytes-trigger))
        (list base floor-bytes (run 1000))
        "#;
    let answer = eval_program_vm_adaptive(code);
    let numbers: Vec<u64> = answer
        .split(|c: char| !c.is_ascii_digit())
        .filter(|field| !field.is_empty())
        .map(|field| field.parse().expect("a number"))
        .collect();
    let [base, floor, readings @ ..] = &numbers[..] else {
        panic!("expected the base L, the floor and the readings: {answer}")
    };
    assert_eq!(*floor, 8 << 20, "the adaptive floor: {answer}");
    for reading in readings.chunks(2) {
        let [live, threshold] = reading else {
            panic!("a reading is an L and a threshold: {answer}")
        };
        assert!(
            *live < base + (1 << 20),
            "a paced collection's L, {live}, counts the namespaces its code release dropped \
             (the L before the loop was {base}): {answer}"
        );
        assert_eq!(
            threshold, floor,
            "the threshold followed the garbage: {answer}"
        );
    }
    assert!(
        readings.len() >= 2 * 3,
        "fewer than three paced collections in 35 MB: {answer}"
    );
}

#[test]
fn a_collection_at_a_call_leaves_the_namespaces_its_code_release_drops_out_of_l() {
    // The same settle at `(gc)`'s collection, which runs at its call
    // (`collect_at_call`) and not at a poll. Fifty procedures, each compiled
    // in a namespace of its own, are held in a vector: the L a `(gc)` leaves
    // counts their namespaces, 1.6 MB of external bytes. Once the vector
    // lets them go, one `(gc)` frees the procedures and releases their
    // units, whose tables were the namespaces' last holders, before it
    // returns: `external-bytes` is down by the fifty namespaces, and the L
    // that `(gc)` left is what a second `(gc)` leaves, to the byte. The
    // sweep's L, read before the release, was the fifty namespaces above
    // it. Each reading is taken in a form of the same shape, since the form
    // being evaluated keeps its datum (#839): `l2`'s fill changes nothing,
    // the vector being all `#f` already.
    //
    // Collecting only where `(gc)` asks, that `(gc)` is the collection
    // that finds them dead, as it is at the adaptive threshold, which 1.6
    // MB does not reach. In the environment's mode too, and under the
    // stress lane's variable as well: nothing allocates between the
    // `vector-fill!` and the `(gc)`, so no interval puts a collection
    // there, and all three runs fail without the settle. Only zeal, which
    // collects at every outermost safe point, finds the procedures dead
    // before the `(gc)` does, and there the readings hold with or without
    // it.
    //
    // Sized on a namespace of about 32 KB: the first answer is `#f` once
    // fifty of them weigh under 1 MB, and wants more procedures.
    let code = r#"
        (import (scheme base) (scheme eval) (patina debug))
        (define (stat key) (cdr (assq key (gc-stats))))
        (define held (make-vector 50 #f))
        (define (fill!)
          (let loop ((i 0))
            (when (< i 50)
              (vector-set! held i
                           (eval '(lambda (x) (* x 2)) (environment '(scheme base))))
              (loop (+ i 1)))))
        (define l0 #f) (define e0 #f) (define l1 #f) (define e1 #f) (define l2 #f)
        (fill!)
        (vector-fill! held #f)
        (gc)
        (gc)
        (set! l0 (begin (fill!) (gc) (stat 'live-bytes)))
        (set! e0 (stat 'external-bytes))
        (set! l1 (begin (vector-fill! held #f) (gc) (stat 'live-bytes)))
        (set! e1 (stat 'external-bytes))
        (set! l2 (begin (vector-fill! held #f) (gc) (stat 'live-bytes)))
        (list (> (- e0 e1) 1000000) (>= (- l0 l2) (- e0 e1)) (- l1 l2))
        "#;
    assert_eq!(eval_program_vm_gc_off(code), "(#t #t 0)");
    assert_eq!(eval_program_vm_adaptive(code), "(#t #t 0)");
    assert_eq!(eval_program_vm(code), "(#t #t 0)");
}

#[test]
fn a_collection_where_a_load_ends_leaves_a_replaced_library_s_namespace_out_of_l() {
    // The same settle for the other shape, a redefined library's namespace,
    // and at the third place the VM collects: where a library's load ends
    // at the top level (`collect_if_pending`, point B), neither a poll nor
    // a call.
    //
    // A library that exports a procedure is redefined and imported again
    // fifty times. Each redefinition leaves the last one's procedure dead,
    // its unit loaded until a collection frees it, and that unit's link
    // table the last holder of the replaced library's namespace: 1.6 MB of
    // external bytes by the end, with no collection yet (2 MB allocated
    // since the two `(gc)`s, under the 8 MiB floor). Then a run of
    // `define-library` forms with no body, which run no code, so no poll:
    // each charges a namespace and lets the one it replaces go at once, and
    // the first collection they bring runs where one of them ends. That
    // collection frees the fifty procedures and its code release drops
    // their namespaces: `external-bytes` is down by over 1 MB across it,
    // and the L it left is the L a `(gc)` leaves next, within a quarter of
    // a megabyte (the two differ by the forms' own data), where the
    // sweep's L was the fifty namespaces above it.
    //
    // Read from Rust between the forms, since a `(gc-stats)` form would
    // poll. The interpreter collects at the adaptive threshold whatever the
    // lane's variable says, as the paced test's does.
    //
    // Sized on a `(scheme base)` namespace of about 32 KB: one under 20 KB
    // fails the first assertion, and wants more redefinitions.
    let interp = vm_interpreter_adaptive();
    let eval = |code: &str| {
        if let Err(e) = interp.eval_program(code) {
            panic!("{code}: {e}");
        }
    };
    let live = || {
        use patina_interpreter::Backend;
        interp.backend().heap().borrow().live_bytes()
    };
    let stats = || interp.gc_stats();
    let redefine = "(define-library (settled steady) (export f) (import (scheme base))
                      (begin (define (f x) (+ x 1))))
                    (import (settled steady))
                    (f 1)";
    eval("(import (scheme base) (patina debug))");
    eval(redefine);
    eval("(gc) (gc)");
    let before = stats();
    for _ in 0..50 {
        eval(redefine);
    }
    assert_eq!(
        stats().collections,
        before.collections,
        "no collection while the fifty were made"
    );
    let held = stats().external_bytes;

    let mut forms = 0;
    while stats().collections == before.collections {
        assert!(
            forms < 2000,
            "no collection in {forms} define-library forms"
        );
        eval("(define-library (settled idle) (import (scheme base)))");
        forms += 1;
    }
    let (at_load_end, after) = (live(), stats());
    assert_eq!(after.collections, before.collections + 1);
    let given_back = held.saturating_sub(after.external_bytes);
    assert!(
        given_back > 1_000_000,
        "the collection's code release gave back {given_back} external bytes: the fifty \
         replaced namespaces were not what it dropped"
    );
    eval("(gc)");
    let at_call = live();
    assert!(
        at_load_end < at_call + (1 << 18),
        "the L a collection at a load's end left, {at_load_end}, counts the namespaces its \
         code release dropped: a (gc) next left {at_call}, and the release gave back \
         {given_back}"
    );
}

#[test]
fn a_specifier_namespace_a_unit_also_holds_is_given_back_once_whichever_lets_go_last() {
    // Ruling 6 (iv) on #782 (#992): a namespace a dead specifier and a
    // unit's link table both hold gives its charge back once, whichever
    // lets it go last. Three orders, each a fresh `(environment ...)`:
    // (a) the specifier and a procedure compiled in its namespace die in
    // one collection, so the table still holds the namespace at
    // classification, and code release, after the drain, drops it; (b) the
    // unit was released before (an `eval` that made no closure), so the
    // specifier's entry is the last holder and classification gives the
    // charge up, and the drain nothing more; (c) the unit was released by
    // an earlier collection while the specifier lived, then as (b); (d)
    // the specifier dies while the procedure lives, whose unit's table
    // keeps the namespace and its charge (the "only when": a classification
    // that gave it up there reads one namespace fewer), and the procedure
    // dies after, as (a). Each
    // reading two `(gc)`s after, in a form of the same shape (#839): the
    // namespace count back where it started, and the external bytes less
    // the slab's within 4 KB of it (the macros' bodies in them, #1026, the
    // same at every reading: the program defines no macro after its
    // import), where a namespace weighs about 32 KB, so
    // that a charge kept reads about +32 KB and one given back twice -32
    // KB (or a check build's panic). Under zeal too, which collects at
    // every entry, in other orders.
    assert_gc_and_zeal_eval_to(
        r#"
        (import (scheme base) (scheme eval) (patina debug))
        (define (stat key) (cdr (assq key (gc-stats))))
        (define (reading) (list (stat 'namespaces)
                                (- (stat 'external-bytes) (stat 'host-payload-bytes)
                                   (stat 'host-frame-bytes))))
        (define spec #f) (define proc #f)
        (define r0 #f) (define ra #f) (define rb #f) (define rc #f)
        (define rd #f) (define re #f)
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
        (gc)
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
        (define (near r) (< (abs (- (cadr r) (cadr r0))) 4096))
        (list (- (car ra) (car r0)) (- (car rb) (car r0)) (- (car rc) (car r0))
              (near ra) (near rb) (near rc)
              (- (car rd) (car r0)) (> (- (cadr rd) (cadr r0)) 16384)
              (- (car re) (car r0)) (near re))
        "#,
        "(0 0 0 #t #t #t 1 #t 0 #t)",
    );
}

#[test]
fn a_library_body_s_code_quoting_its_own_procedure_lets_it_go() {
    // R-D (#838's audit; #866): `(tmp steady)`'s body keeps `g`, a closure
    // of a unit `eval` compiled whose constant is the library's own `f`;
    // `f` reports its own unit, whose link table holds the library's
    // namespace, which holds `g`. Since #942 a unit's constants are its
    // descriptors', traced only when a frame, a closure, the running code
    // or a stub's slot reaches a descriptor, so once the library is
    // redefined nothing outside that cycle reaches it, and it closes
    // through no root: the old namespace and its specifier's go, and with
    // them the namespace the first `environment` made for nothing else.
    // The VM answers the tree-walker's `(3 -1 -1)`. Until #942 the code
    // store traced every loaded unit's constants, which rooted the cycle
    // and kept both namespaces for good: `(3 1 1)`. Under zeal too.
    assert_gc_and_zeal_eval_to(&library_body_quoting_its_own_procedure(), "(3 -1 -1)");
}

#[test]
fn a_bound_placeholder_is_never_dropped() {
    // The procedure `keep` holds reads `later` and `later2`, which nothing
    // binds when `eval` compiles it, so its unit links a placeholder for
    // each when it loads (#836): two binding records. While `keep` holds
    // the procedure, the program defines `later` and imports `later2`,
    // which adopt the two placeholders into the global namespace's slots,
    // keeping their words, so that the count does not move: a definition or
    // an import that made a record of its own would leave the placeholder
    // counted beside it, and one that left the entry in the namespace's
    // store a check build refuses after the sweep. Then `keep` lets the
    // procedure go: nothing links the two records any more, and a bound
    // record is the namespace's, so the collections keep both and the count
    // still does not move. The procedure is held across both bindings,
    // collections included, so under zeal the adoption is exercised with a
    // collection at every outermost safe point. Every variable but `later`
    // is defined before the first reading; `later`'s definition is the
    // adoption counted.
    assert_gc_and_zeal_eval_to(
        r#"
        (import (scheme base) (scheme eval) (scheme repl) (patina debug))
        (define-library (p4b9 lib)
          (export later2)
          (import (scheme base))
          (begin (define later2 'imported)))
        (define env (interaction-environment))
        (define (records) (cdr (assq 'binding-records (gc-stats))))
        (define keep #f) (define base #f) (define r0 #f) (define r1 #f) (define r2 #f)
        (gc) (gc)
        (set! base (records))
        (set! keep (eval '(lambda () (list later later2)) env))
        (set! r0 (records))
        (define later 1)
        (import (p4b9 lib))
        (gc) (gc)
        (set! r1 (records))
        (set! keep #f)
        (gc) (gc)
        (set! r2 (records))
        (list (- r0 base) (- r1 r0) (- r2 r1) later later2)
        "#,
        "(2 0 0 1 imported)",
    );
}

/// The control of the placeholders a unit's link table keeps (#836): a
/// collection keeps every placeholder a kept unit's table links, since it
/// traces that table from the unit's descriptors (#943), and the pass at
/// the sweep's start drops only the placeholders nothing marked. `g`'s unit
/// links `unbound-836-control`, a name nothing binds, to a placeholder,
/// which only `g`'s table marks. patina-vm's test-only switch
/// (`test_support::SkipLinkEntries`) has a collection pass over every
/// unit's table, so that `(gc)` drops the placeholder `g`'s live unit links
/// and the sweep frees its pairs. `(g)` then reads through
/// the freed record, which a check build refuses as a stale reference: the
/// record is a pair, whose granule moved a generation when the collection
/// freed it (5b.1 PR 3; 5b.5, #1054). Without the switch `(g)` raises an unbound-variable
/// error. The program defines `g` before the switch goes on, so that `g`'s
/// unit is linked first, and runs `(begin (gc) (g))` under it. Run in every
/// check build: every debug `cargo test`, and a release one with this
/// crate's `gc-check` feature, which CI's release GC lane runs with
/// `--include-ignored`. A build without the check reports it ignored. No
/// test in this file but the check builds' controls may have
/// `a_check_build_refuses` in its name, which CI's line filters on.
#[test]
#[cfg_attr(
    not(any(debug_assertions, feature = "gc-check")),
    ignore = "needs a check build"
)]
fn a_check_build_refuses_a_placeholder_the_pass_dropped_while_linked() {
    let interp = vm_interpreter();
    interp
        .eval_program("(import (scheme base) (patina debug)) (define (g) unbound-836-control)")
        .expect("import and define");
    let unbound = interp
        .eval_str("(g)")
        .expect_err("`unbound-836-control` is unbound");
    assert!(
        format!("{unbound}").contains("unbound-836-control"),
        "{unbound}"
    );
    let _skip = patina_vm::test_support::SkipLinkEntries::new();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = interp.eval_str("(begin (gc) (g))");
    }));
    let payload = caught.expect_err("a read through a placeholder the sweep freed");
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|m| m.to_string()))
        .unwrap_or_default();
    assert!(
        message.starts_with("a stale reference")
            && message.contains("so the object it was made for has been freed"),
        "{message}"
    );
}

/// The libraries of the control below and its twin: #947's displaced load
/// (`a_load_whose_frame_a_continuation_displaces_keeps_today_s_answer` in
/// `escape_from_primitive.rs`), with a `(gc)` after the capture in
/// `(control948 a)`'s body form, which runs again when the continuation is
/// re-entered from `(control948 b)`'s body, inside the second call's lent
/// load, whose stub frame the restored frames have displaced.
fn displaced_load_with_a_collection() -> (tempfile::TempDir, String) {
    let root = tempfile::TempDir::new().expect("temp dir");
    let dir = root.path().join("control948");
    std::fs::create_dir_all(&dir).expect("library dir");
    std::fs::write(
        dir.join("box.sld"),
        "(define-library (control948 box) (import (scheme base)) (export kbox bump!)
           (begin (define kbox (vector #f)) (define n 0)
                  (define (bump!) (set! n (+ n 1)) n)))",
    )
    .expect("library file");
    std::fs::write(
        dir.join("a.sld"),
        "(define-library (control948 a)
           (import (scheme base) (patina debug) (control948 box)) (export av)
           (begin (define av (let ((v (call/cc (lambda (c) (vector-set! kbox 0 c) 'a0))))
                               (gc)
                               v))))",
    )
    .expect("library file");
    std::fs::write(
        dir.join("b.sld"),
        "(define-library (control948 b) (import (scheme base) (control948 box)) (export bv)
           (begin (define bv 'b0)
                  (if (< (bump!) 2) ((vector-ref kbox 0) 'from-b))))",
    )
    .expect("library file");
    let program = "(import (scheme base) (scheme eval) (patina debug))
        (define e (environment '(control948 a) '(scheme base)))
        (define e2 (environment '(scheme base) '(control948 b)))
        (list (guard (c (#t 'no-bv)) (eval 'bv e))
              (guard (c (#t 'no-e2)) (eval 'e2 (interaction-environment))))"
        .to_string();
    (root, program)
}

/// The twin of the control below: with the copy held by its handle, the
/// collection in the lent load keeps the displaced call's state, and the
/// program answers what #947's does.
#[test]
fn a_displaced_load_keeps_its_state_across_a_collecting_load() {
    let (root, program) = displaced_load_with_a_collection();
    let interp = vm_interpreter();
    interp
        .backend()
        .prepend_library_search_path(root.path().to_path_buf());
    let value = interp.eval_program(&program).expect("the program");
    assert_eq!(interp.display_tagged(&value), "(b0 no-e2)");
}

/// A holder under a collecting nested loop panics in a check build (#948).
/// A load stub's `LoadLibraryAtCall` copies the primitive's state before
/// its load, which since 4e.8b runs with the driver it lends, and may
/// collect; the copy is held by a handle. The switch
/// (`test_support::UnrootedLoadCopy`) keeps it raw instead, a word in a Rust
/// local no root sees. The program re-enters a continuation that restores
/// frames over the second call's stub frame, so the copy is the state's only
/// place, and runs a `(gc)` inside the second call's lent load
/// ([`displaced_load_with_a_collection`]): the collection frees the state,
/// and the call's finish reads it, which a check build refuses as a use
/// after free or, once the slot is reused, a stale reference. Without the
/// switch the program answers as its twin does. Run in every check build,
/// as the controls above.
#[test]
#[cfg_attr(
    not(any(debug_assertions, feature = "gc-check")),
    ignore = "needs a check build"
)]
fn a_check_build_refuses_an_unrooted_load_copy_across_a_collecting_load() {
    let (root, program) = displaced_load_with_a_collection();
    let interp = vm_interpreter();
    interp
        .backend()
        .prepend_library_search_path(root.path().to_path_buf());
    let _unrooted = patina_vm::test_support::UnrootedLoadCopy::new();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = interp.eval_program(&program);
    }));
    let payload = caught.expect_err("a read of a state the lent load's collection freed");
    let message = payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|m| m.to_string()))
        .unwrap_or_default();
    assert!(
        message.starts_with("use-after-free")
            || message.starts_with("stale")
            || message.starts_with("a stale reference"),
        "{message}"
    );
}

#[test]
fn metadata_bytes_counts_the_blocks_the_pairs_claimed() {
    // `metadata-bytes` (5a.5, #1053) is the metadata and block table of the
    // blocks the spaces have claimed, 2,064 B a block. The pairs are in
    // them since 5b.5 (#1054): the startup's pairs claim some, 20,000 more
    // pairs (320 KB, ten blocks) claim at least four blocks more, and a
    // collection leaves them claimed, free or not. The startup may leave a
    // few claimed blocks empty for them to use first: its closures die in
    // blocks of their own since 5c.4 (#1055), two under GC stress. `gc_tree_walker.rs`
    // has the same test for the tree-walker.
    // The collection may leave one block more: `gc-stats` answers a flonum,
    // which is in the blocks since 5c.10 and claims its lane's first there.
    let answer = eval_program_vm(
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

#[test]
fn the_polls_finish_a_collection_s_sweep_before_the_next() {
    // A collection leaves the sweep of its blocks to the polls after it
    // (5e.5, #1057): the 400,000 dropped pairs fill 196 blocks, whose
    // metadata takes four slices, and the loop between the collections
    // polls a thousand times. So the second one reads no block entry of the
    // first's sweep in its pause, which grew with a dropped peak (#616), and
    // the poll word is back at the stack limit, or the loop's every call
    // would take the slow path.
    use patina_interpreter::Backend;
    let interp = vm_interpreter_gc_off();
    let answer = interp
        .eval_program(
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
fn a_collection_a_recursion_s_ascent_posts_waits_no_longer_than_the_bound() {
    // A return is no poll site, so while a deep recursion returns nothing
    // polls, and what it allocates on the way, here a vector of 8 KB at each
    // of 24,000 levels, 188 MiB, waited for the recursion's end (#1205). A
    // return runs the collection once it has waited `WAIT_BOUND`, 64 MiB.
    // The margin is the room of the buffers and the vector that crosses.
    //
    // The same with a `let` around the recursive call, whose body was a
    // closure and so a poll until `let` was compiled in place (#1410).
    for step in [
        "(+ (f (- n 1)) (vector-length (make-vector 1000 0)))",
        "(let ((below (f (- n 1)))) (+ below (vector-length (make-vector 1000 0))))",
    ] {
        let code = format!(
            "(import (scheme base) (patina debug))
             (define (stat key) (cdr (assq key (gc-stats))))
             (define (f n) (if (= n 0) 0 {step}))
             (gc)
             (define collections (stat 'collections))
             (define sum (f 24000))
             (list sum (- (stat 'collections) collections) (stat 'wait-max-bytes))"
        );
        let [sum, ran, wait] = integers(eval_program_vm_adaptive, &code)[..] else {
            panic!("expected three counts from\n{code}")
        };
        let bound = patina_core::heap::telemetry::WAIT_BOUND as i64;
        assert_eq!(sum, 24_000_000);
        assert!(ran >= 2, "{ran} collections in the ascent of {step}");
        assert!(
            (bound - (1 << 20)..bound + (1 << 20)).contains(&wait),
            "waited {wait} B: {step}"
        );
    }
}

#[test]
fn a_collection_at_every_return_finds_what_the_program_holds() {
    // The detector of a return that collects (#1205): with every return in
    // the outermost loop collecting, a value the return left where no root
    // sees it, or a register the caller's map calls dead and the caller
    // reads, is refused by a check build, or an answer goes wrong. The
    // programs return through each kind of frame: a closure's, with other
    // operands pending, and the stubs of winds, handlers, `call/cc`,
    // `call-with-values`, `parameterize`, `force`, `eval` and a resumable
    // primitive. With each, the fewest collections its returns make: a tail
    // call makes none.
    let programs = [
        (
            "(define (build n) (if (= n 0) '() (cons (list n) (build (- n 1)))))
             (define (add t) (if (pair? t) (+ (add (car t)) (add (cdr t))) (if (null? t) 0 t)))
             (add (build 60))",
            "1830",
            300,
        ),
        (
            "(define log '())
             (define (note x) (set! log (cons (list x) log)) (vector x))
             (define (pick a b c) (list a b c))
             (define r (dynamic-wind (lambda () (note 'in))
                                     (lambda () (pick (note 1) (string-append \"a\" \"b\") (note 2)))
                                     (lambda () (note 'out))))
             (list r log)",
            "((#(1) \"ab\" #(2)) ((out) (2) (1) (in)))",
            5,
        ),
        (
            "(define (id x) (list x))
             (define (run)
               (let* ((k #f) (n 0) (r (cons (id 'a) (call/cc (lambda (c) (set! k c) (id 0))))))
                 (set! n (+ n 1))
                 (if (< n 4) (k (id n)))
                 (list r n)))
             (list (run) (run))",
            "((((a) 3) 4) (((a) 3) 4))",
            12,
        ),
        (
            "(define (two x) (values (list x) (vector x)))
             (define (three) (call-with-values (lambda () (two 1.5)) (lambda (a b) (list a b (car a)))))
             (let-values (((a b) (two 2)) ((c) (three))) (list a b c))",
            "((2) #(2) ((1.5) #(1.5) 1.5))",
            2,
        ),
        (
            "(define (boom x) (raise (list 'boom x)))
             (define (safe x) (guard (e ((pair? e) (cons 'caught e))) (list (boom (vector x)))))
             (define (cont x) (with-exception-handler (lambda (c) (list c 'resumed))
                                (lambda () (cons x (raise-continuable (list x))))))
             (list (safe 1) (cont 2))",
            "((caught boom #(1)) (2 (2) resumed))",
            4,
        ),
        (
            "(define p (make-parameter (list 1) (lambda (x) (vector x))))
             (define (get) (list (p)))
             (define s (delay (get)))
             (list (parameterize ((p (list 2))) (list (get) (get))) (force s) (get))",
            "(((#((2))) (#((2)))) (#((1))) (#((1))))",
            20,
        ),
        (
            "(define env (environment '(scheme base)))
             (define (sq x) (list x x))
             (define o (open-output-string))
             (call-with-port o (lambda (port) (write (map sq '(1 2)) port)))
             (list (eval '(let ((f (lambda (x) (cons x (list x))))) (f (f 1))) env)
                   (map sq '(a b)) (assoc 2.0 '((1 one) (2 two)) (lambda (a b) (car (list (= a b))))))",
            "(((1 1) (1 1)) ((a a) (b b)) (2 two))",
            19,
        ),
    ];
    let prelude = "(import (scheme base) (scheme eval) (scheme lazy) (scheme write) (patina debug))
        (define collections (cdr (assq 'collections (gc-stats))))\n";
    for (code, expected, returns) in programs {
        let code = format!("{prelude}{code}");
        assert_eq!(eval_program_vm(&code), expected, "{code}");
        let _switch = patina_vm::test_support::CollectAtReturns::new();
        assert_eq!(eval_program_vm(&code), expected, "at every return: {code}");
        let count = format!("{code}\n(- (cdr (assq 'collections (gc-stats))) collections)");
        let ran: i64 = eval_program_vm(&count).parse().expect("a count");
        assert!(ran >= returns, "{ran} collections at returns: {code}");
    }
}

/// A unit's bodies share its link table and its register maps, which stay
/// charged while one of them is kept (#1354): here a small procedure made
/// inside one that names 200 globals.
#[test]
fn what_a_units_code_shares_is_charged_while_any_of_it_lives() {
    let held = |names: usize| {
        let readings = integers(
            eval_program_vm,
            &format!(
                r#"(import (scheme base) (scheme eval) (patina debug))
                   (define env (environment '(scheme base)))
                   (define (names i)
                     (if (= i 0)
                         '()
                         (cons (string->symbol (string-append "a-global-" (number->string i)))
                               (names (- i 1)))))
                   (define (code) (gc) (cdr (assq 'code-bytes (gc-stats))))
                   (define before 0)
                   (define kept
                     ((eval (list 'lambda '(x)
                                  (list 'if 'x (cons 'list (names {names})) '(lambda (y) y)))
                            env)
                      #f))
                   (set! before (code))
                   (set! kept #f)
                   (list (- before (code)))"#
            ),
        );
        readings[0]
    };
    let (few, many) = (held(1), held(200));
    assert!(few > 0, "{few}");
    // A slot and a name's two words each, at least.
    assert!(many - few > 200 * 24, "{few} {many}");
}
