//! SRFI 124 and SRFI 254 ephemerons, across both backends.
//!
//! An ephemeron is not a weak pair: its datum is kept alive only while its
//! *key* is reachable by some other path, so a datum that refers back to its
//! own key does not keep the pair alive. That is the property worth pinning,
//! and it is the one a Scheme-level implementation cannot provide — the
//! behaviour is the collector's (`heap::gc`'s ephemeron fixpoint), and these
//! procedures are only its surface.
//!
//! There is no upstream suite to vendor: the SRFI ships implementations but no
//! tests, and chibi's `(srfi 124)` has none either. Larceny's `ephemeron`
//! suite is the only one, it is a lane rather than a cargo test, and it forces
//! collection by allocating 100 million pairs. These tests force collection
//! directly, including the register-lifetime regression from #423.
//!
//! They rely on `(gc)` collecting at its call, before the caller's next
//! instruction (#639). The tests at the end pin that: a key that dies just
//! before `(gc)` breaks its pair right after it, wherever the call is —
//! including `gc` itself handed to a control primitive as its thunk, and
//! code that `eval`, `load`, a parameter's converter or a re-entered
//! continuation runs — with every safe point's collection turned off as well;
//! where collection is deferred `(gc)` posts the collection and counts it
//! instead; and that a waiting frame of the VM keeps nothing it has finished
//! with (#1410).

mod common;
use common::*;

/// The whole point of the type: a datum may refer to its own key without
/// keeping it alive. A weak *pair* cannot do this — the datum is a strong
/// reference, so the cycle would be self-sustaining.
#[test]
fn a_datum_referring_to_its_key_does_not_retain_it() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define (make-one) (let ((k (list 'key))) (make-ephemeron k (vector k))))
         (define e (make-one))
         (gc)
         (list (ephemeron-broken? e) (ephemeron-key e) (ephemeron-datum e))",
        "(#t #f #f)",
    );
}

/// A key still reachable elsewhere keeps the pair whole, and its datum with it.
#[test]
fn a_live_key_keeps_the_pair_and_its_datum() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define k (list 'key))
         (define e (make-ephemeron k (vector 'datum)))
         (gc)
         (list (ephemeron-broken? e) (equal? (ephemeron-key e) '(key)) (ephemeron-datum e))",
        "(#f #t #(datum))",
    );
}

/// The suite's shape: half the keys dropped, and exactly those pairs break.
/// Collect in the same frame that computes the replacement: #423 left the
/// old list alive in the computation's temporary registers until that frame
/// returned. No helper may hide those registers from this collection.
#[test]
fn only_the_pairs_whose_keys_died_are_broken() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define keys (map (lambda (n) (list n)) '(0 1 2 3 4 5 6 7 8 9)))
         (define ephemera (map (lambda (k) (make-ephemeron k (vector 1))) keys))
         (define (drop-and-collect!)
           (set! keys (reverse (reverse (list-tail keys 5))))
           (gc)
           (map ephemeron-broken? ephemera))
         (drop-and-collect!)",
        "(#t #t #t #t #t #f #f #f #f #f)",
    );
}

#[test]
fn earlier_operands_stay_live_across_collection_in_a_later_operand() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define key (list 'key))
         (define e (make-ephemeron key 'datum))
         (list key (begin (set! key #f) (gc) (ephemeron-broken? e)))",
        "((key) #f)",
    );
}

#[test]
fn reference_barrier_keeps_its_argument_live_until_the_call() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define (check key)
           (define e (make-ephemeron key 'datum))
           (define broken #f)
           (gc)
           (set! broken (ephemeron-broken? e))
           (reference-barrier key)
           broken)
         (check (list 'key))",
        "#f",
    );
}

#[test]
fn a_tail_call_retires_the_previous_register_window() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define e #f)
         (define (finish) (gc) (ephemeron-broken? e))
         (define (start key)
           (set! e (make-ephemeron key 'datum))
           (finish))
         (define (run) (start (list 'key)))
         (run)",
        "#t",
    );
}

#[test]
fn a_self_tail_call_retires_its_argument_copies() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define e #f)
         (define (loop key first?)
           (if first?
               (loop (list 'key) #f)
               (begin
                 (set! e (make-ephemeron key 'datum))
                 (set! key #f)
                 (gc)
                 (ephemeron-broken? e))))
         (loop #f #t)",
        "#t",
    );
}

#[test]
fn a_continuation_does_not_resurrect_finished_temporaries() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define keys (list (list 'dead) (list 'live)))
         (define e (make-ephemeron (car keys) 'datum))
         (define saved #f)
         (define (drop-and-capture!)
           (set! keys (reverse (reverse (cdr keys))))
           (call/cc (lambda (k) (set! saved k) #f))
           (gc)
           (ephemeron-broken? e))
         (drop-and-capture!)",
        "#t",
    );
}

#[test]
fn a_continuation_keeps_an_earlier_operand_for_reentry() {
    assert_program_eval_to(
        "(import (scheme base) (patina debug))
         (define saved #f)
         (define pass 0)
         (define result
           (list (list 'alive)
                 (call/cc (lambda (k) (set! saved k) 'first))))
         (set! pass (+ pass 1))
         (if (= pass 1)
             (begin (set! result #f) (gc) (saved 'second))
             result)
         result",
        "((alive) second)",
    );
}

#[test]
fn a_delimited_snapshot_retires_dead_temps_and_keeps_pending_operands() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define keys (list (list 'dead) (list 'live)))
         (define e (make-ephemeron (car keys) 'datum))
         (define saved #f)
         (define tag (make-continuation-prompt-tag))
         ;; The handler takes the abort's value and its composable
         ;; continuation, which `abort/k` captures and carries as a second
         ;; abort value (#1029).
         (define (abort/k tag v)
           (call-with-composable-continuation
             (lambda (k) (abort-current-continuation tag v k))
             tag))
         (call-with-continuation-prompt
           (lambda ()
             (set! keys (reverse (reverse (cdr keys))))
             (list (list 'alive)
                   (abort/k tag 'first)))
           tag (lambda (value k) (set! saved k) value))
         (gc)
         (list (ephemeron-broken? e)
               (saved 'second)
               (begin (gc) (saved 'third)))",
        "(#t ((alive) second) ((alive) third))",
    );
}

/// A datum that is a *continuation* survives, which was the case where two
/// weak mechanisms met.
///
/// Until 4e.5 (#945) the VM kept a captured continuation's payload in a side
/// table under a weak id, traced only once its `VmContinuationRef` had been
/// marked. An ephemeron retained by the ephemeron fixpoint could be what
/// marked that ref — so if the two fixpoints ran in sequence rather than
/// nested, the id was discovered after the weak-id loop had stopped, its
/// payload was never traced, and `sweep_weak` kept a store entry pointing at
/// swept slots. The program below then died with "expected a procedure, got
/// object" on the VM while the tree-walker, which had no such side table,
/// printed the list. A continuation is a heap object of words now, which a
/// retained ephemeron's datum marks as an edge, and the test keeps holding
/// it to that.
#[test]
fn an_ephemeron_holding_a_continuation_keeps_its_payload() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define kk (list 'key))
         (define e #f)
         (define (capture)
           (let ((secret (list 'a 'b 'c)))
             (let ((v (call/cc (lambda (c) (set! e (make-ephemeron kk c)) 0))))
               (if (= v 0) 'captured secret))))
         (capture)
         (gc)
         ((ephemeron-datum e) 1)",
        "(a b c)",
    );
}

/// An immediate key has no cell that can die, so such a pair never breaks.
#[test]
fn a_pair_with_an_immediate_key_never_breaks() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define e (make-ephemeron 42 (vector 'datum)))
         (gc)
         (list (ephemeron-broken? e) (ephemeron-key e))",
        "(#f 42)",
    );
}

/// Nor does one keyed by a flonum with no box, or by one whose box is shared
/// (5f.5, #1058): the program can make the key again, the same by `eq?`, so
/// the pair must hold. A flonum out of the band is an object as any other,
/// and its pair breaks with it. Each key is worked out where nothing keeps
/// it, so no literal does.
#[test]
fn a_flonum_that_can_be_made_again_never_breaks_its_pair() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define (keyed a b) (make-ephemeron (* a b) (vector 'datum)))
         (define (held e a b)
           (list (ephemeron-broken? e) (eq? (ephemeron-key e) (* a b))))
         (define small (keyed 3.0 0.5))
         (define zero (keyed -1.0 0.0))
         (define large (keyed 1e150 1e150))
         (gc)
         (define first (list (held small 1.0 1.5) (held zero 0.0 -2.0)))
         (gc)
         (list first (held small 1.0 1.5) (ephemeron-broken? large))",
        "(((#f #t) (#f #t)) (#f #t) #t)",
    );
}

/// A record's type, read with `%record-type-of`, is the object the record
/// was made with, so an ephemeron keyed by it holds while the record lives
/// (4g.4, #1022). It allocated a new type object over the same descriptor on
/// every call, which only the ephemeron then held, and the pair broke at the
/// next collection. An `eq?` hash table keyed by it finds it after one too.
#[test]
fn a_record_types_ephemeron_holds_while_its_record_lives() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (srfi 69) (patina debug))
         (define-record-type point (make-point x y) point? (x px) (y py))
         (define p (make-point 1 2))
         (define e (make-ephemeron (%record-type-of p) 'datum))
         (define t (make-hash-table eq?))
         (hash-table-set! t (%record-type-of p) 'found)
         (gc)
         (list (ephemeron-broken? e)
               (eq? (ephemeron-key e) point)
               (hash-table-ref/default t (%record-type-of p) 'missing))",
        "(#f #t found)",
    );
}

/// The same where nothing but the record leads to its type (5c.12, #1055):
/// the definition is inside a procedure that has returned, so no variable
/// holds the type, and the ephemeron is all that names it as a value. A
/// program asks the record for its type again after each collection, and the
/// answer is the key. Once the record goes too, nothing can ask, and the
/// pair breaks.
#[test]
fn a_type_only_its_record_leads_to_is_the_key_still() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define (make-one)
           (define-record-type hidden (make-hidden x) hidden? (x hidden-x))
           (make-hidden 1))
         (define p (make-one))
         (define e (make-ephemeron (%record-type-of p) (vector 'datum)))
         (define (held)
           (gc)
           (list (ephemeron-broken? e)
                 (eq? (ephemeron-key e) (%record-type-of p))
                 (ephemeron-datum e)))
         (define first (held))
         (define second (held))
         (set! p #f)
         (gc)
         (list first second (ephemeron-broken? e))",
        "((#f #t #(datum)) (#f #t #(datum)) #t)",
    );
}

/// An interned symbol only an ephemeron holds is the one its name makes
/// again (5c.12, #1055; ruling 8 on #782): the symbol table is weak, so a
/// collection that let the key go would break the pair, and the program
/// would make another symbol of the name. Each name is built by the program,
/// so no literal of it is compiled; one is over the 8 KiB a symbol holds in
/// line. A datum that holds its key changes nothing.
#[test]
fn a_symbol_only_an_ephemeron_holds_is_made_again() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define (name n)
           (string-append (if (= n 2) (make-string 9000 #\\k) \"key-\")
                          (number->string n)))
         (define (make n) (string->symbol (name n)))
         (define (keyed n)
           (let ((key (make n))) (make-ephemeron key (if (= n 1) (list key) (list n)))))
         (define es (map keyed '(0 1 2)))
         (define (held e n)
           (list (ephemeron-broken? e) (eq? (ephemeron-key e) (make n))
                 (pair? (ephemeron-datum e))))
         (define (after) (gc) (map held es '(0 1 2)))
         (define first (after))
         (list first (equal? first (after)))",
        "(((#f #t #t) (#f #t #t) (#f #t #t)) #t)",
    );
}

/// `#f` is a legal key, and such a pair is not broken — which is why "broken"
/// is a state of its own rather than a pair of `#f`s.
#[test]
fn a_false_key_is_not_a_broken_pair() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define e (make-ephemeron #f #f))
         (gc)
         (list (ephemeron? e) (ephemeron-broken? e) (ephemeron-key e))",
        "(#t #f #f)",
    );
}

#[test]
fn the_predicate_and_the_barrier() {
    assert_program_eval_to(
        "(import (scheme base) (scheme ephemeron))
         (define k (list 'k))
         (list (ephemeron? (make-ephemeron k 1)) (ephemeron? 5) (ephemeron? '())
               (begin (reference-barrier k) (car k)))",
        "(#t #f #f k)",
    );
}

#[test]
fn the_accessors_reject_a_non_ephemeron() {
    for expr in [
        "(ephemeron-key 5)",
        "(ephemeron-datum 5)",
        "(ephemeron-broken? 5)",
    ] {
        assert_program_eval_error(&format!("(import (scheme base) (scheme ephemeron)) {expr}"));
    }
}

// ─── SRFI 254's names (#1028) ────────────────────────────────────────────────

/// SRFI 254's library of ephemerons, by its R7RS name, and `(gc)`.
const SRFI_254: &str = "(import (scheme base) (patina debug)
         (srfi 254 ephemerons-and-guardians ephemerons))";

/// The SRFI's own tests of ephemerons, of its `tests.sps`, and its text on
/// `ephemeron-ref`: the value where the key is the one, by `eq?`, and
/// otherwise the default, which is `#f` where none is given.
#[test]
fn srfi_254s_ref_answers_for_its_own_key_alone() {
    assert_program_eval_to(
        &format!(
            "{SRFI_254}
             (define k1 (vector #f))
             (define e1 (make-ephemeron k1 'foo))
             (list (ephemeron-ref e1 k1) (ephemeron-ref e1 k1 'bar)
                   (ephemeron-ref e1 (vector #f) 'bar) (ephemeron-ref e1 (vector #f))
                   (ephemeron-value e1) (eq? (ephemeron-key e1) k1) (ephemeron-broken? e1))"
        ),
        "(foo foo bar #f foo #t #f)",
    );
}

/// A broken ephemeron has `#f` for its value, and answers `ephemeron-ref`'s
/// default for every key, `#f` too, which is what its key field now reads. One
/// that was made with `#f` for a key is not broken, and answers for it.
#[test]
fn srfi_254s_broken_ephemeron_answers_the_default() {
    assert_program_eval_to(
        &format!(
            "{SRFI_254}
             (define e (let ((k (list 'key))) (make-ephemeron k (vector k))))
             (define f (make-ephemeron #f 'kept))
             (gc)
             (list (ephemeron? e) (ephemeron-broken? e) (ephemeron-key e) (ephemeron-value e)
                   (ephemeron-ref e #f 'gone) (ephemeron-ref e 'key 'gone) (ephemeron-ref e #f)
                   (ephemeron-broken? f) (ephemeron-ref f #f 'gone))"
        ),
        "(#t #t #f #f gone gone #f #f kept)",
    );
}

/// `ephemeron-ref` keeps its key alive, so a program that asks with the key
/// needs no `reference-barrier`: a collection before the call, or at any safe
/// point, leaves the ephemeron whole though the argument is the only other
/// path to the key. (That the library has a barrier of its own cannot be seen
/// here: on both backends no collection runs between its reads.)
#[test]
fn srfi_254s_ref_keeps_its_key_alive() {
    let program = format!(
        "{SRFI_254}
         (define (ask)
           (let* ((k (list 'key)) (e (make-ephemeron k (vector 'value))))
             (gc)
             (ephemeron-ref e k 'gone)))
         (list (ask) (ask))"
    );
    assert_program_eval_to(&program, "(#(value) #(value))");
    assert_eq!(eval_program_vm_zeal(&program), "(#(value) #(value))");
    assert_eq!(
        eval_program_tree_walker_zeal(&program),
        "(#(value) #(value))"
    );
}

/// The names that SRFI 124 has too are its bindings, so that a program can
/// import both, and an ephemeron of one is an ephemeron of the other.
#[test]
fn srfi_254_and_srfi_124_share_their_ephemerons() {
    assert_program_eval_to(
        "(import (scheme base) (srfi 124) (srfi 254 ephemerons-and-guardians ephemerons))
         (define k (list 'k))
         (define e (make-ephemeron k 'v))
         (reference-barrier k)
         (list (ephemeron? e) (ephemeron-datum e) (ephemeron-value e) (ephemeron-ref e k))",
        "(#t v v v)",
    );
}

#[test]
fn srfi_254s_accessors_reject_a_non_ephemeron() {
    assert_program_eval_to(
        &format!(
            "{SRFI_254}
             (define e (make-ephemeron 1 2))
             (define-syntax try
               (syntax-rules () ((_ call ...) (list (guard (x (#t 'refused)) call) ...))))
             (try (ephemeron-value e) (ephemeron-value 5) (ephemeron-ref 5 5)
                  (ephemeron-ref '(k . v) 'k 'default) (ephemeron-ref e) (ephemeron-ref e 1 2 3))"
        ),
        "(2 refused refused refused refused refused)",
    );
}

// ─── `(gc)` collects at its call (#639) ──────────────────────────────────────
//
// Each test drops the only other path to a key just before `(gc)` and asks
// whether the pair broke right after it, in the same frame. A `(gc)` that
// only posted a request would leave that to the next safe point: on the VM,
// since #700, the next frame entry or generic call's return, which need not
// come before the check; on the tree-walker, the next step. So each position
// runs twice, the second time with every safe point's collection turned off,
// where only a collection at the call can break it.

/// The globals every position test starts from: one key, and its pair.
const ONE_KEY: &str = "(import (scheme base) (scheme ephemeron) (patina debug))
     (define key (list 'key))
     (define e (make-ephemeron key 'datum))";

/// `program` answers `expected` on both backends, with safe points and
/// without.
fn assert_at_the_call(program: &str, expected: &str) {
    assert_program_eval_to(program, expected);
    assert_program_eval_to_without_safe_points(program, expected);
}

fn assert_after_one_key(body: &str, expected: &str) {
    assert_at_the_call(&format!("{ONE_KEY}\n{body}"), expected);
}

#[test]
fn gc_in_head_position_breaks_a_dead_key() {
    assert_after_one_key(
        "(define (run) (set! key #f) (gc) (ephemeron-broken? e))
         (run)",
        "#t",
    );
}

/// In tail position the call is the frame's last act: compiled as a call of
/// the primitive whose value the frame returns, and, through a procedure
/// value, a tail call the frame is replaced by.
#[test]
fn gc_in_tail_position_breaks_a_dead_key() {
    assert_after_one_key(
        "(define (collect-last) (set! key #f) (gc))
         (define (run) (collect-last) (ephemeron-broken? e))
         (run)",
        "#t",
    );
    assert_after_one_key(
        "(define (collect-last-with collect) (set! key #f) (collect))
         (define (run) (collect-last-with gc) (ephemeron-broken? e))
         (run)",
        "#t",
    );
}

/// As an argument, `(gc)`'s value goes to a register the caller reads next.
#[test]
fn gc_as_an_argument_breaks_a_dead_key() {
    assert_after_one_key(
        "(define (observe ignored) (ephemeron-broken? e))
         (define (run) (set! key #f) (observe (gc)))
         (run)",
        "#t",
    );
    assert_after_one_key(
        "(define (run) (set! key #f) (apply (lambda (ignored) (ephemeron-broken? e)) (list (gc))))
         (run)",
        "#t",
    );
}

/// In the before thunk, in tail position, and in the after thunk, in head
/// position, each breaking the pair whose key died just before it and no
/// other: the second key lives until the body drops it.
#[test]
fn gc_in_both_dynamic_wind_thunks_breaks_a_dead_key() {
    let program = |wind: &str| {
        format!(
            "(import (scheme base) (scheme ephemeron) (patina debug))
             (define k1 (list 'k1))
             (define k2 (list 'k2))
             (define e1 (make-ephemeron k1 'd1))
             (define e2 (make-ephemeron k2 'd2))
             (define seen '())
             (define (note!) (set! seen (cons (list (ephemeron-broken? e1)
                                                    (ephemeron-broken? e2))
                                              seen)))
             (define (before) (set! k1 #f) (gc))
             (define (body) (note!) (set! k2 #f))
             (define (after) (gc) (note!))
             {wind}
             (reverse seen)"
        )
    };
    // Thunks written in place, and passed as values.
    for wind in [
        "(dynamic-wind (lambda () (set! k1 #f) (gc))
                       (lambda () (note!) (set! k2 #f))
                       (lambda () (gc) (note!)))",
        "(dynamic-wind before body after)",
    ] {
        assert_at_the_call(&program(wind), "((#t #f) (#t #t))");
    }
}

/// In a `guard` clause, which runs in the `guard`'s continuation once the
/// raise has unwound, and in a handler a continuable raise returns from.
#[test]
fn gc_in_an_exception_handler_breaks_a_dead_key() {
    assert_after_one_key(
        "(define (run)
           (guard (c (#t (set! key #f) (gc) (ephemeron-broken? e)))
             (raise 'oops)))
         (run)",
        "#t",
    );
    assert_after_one_key(
        "(define (run)
           (with-exception-handler
             (lambda (c) (set! key #f) (gc) (ephemeron-broken? e))
             (lambda () (raise-continuable 'oops))))
         (run)",
        "#t",
    );
}

/// The collection happens at the call, not at a later safe point: with every
/// safe point's collection turned off, the collection count has risen when
/// the next primitive in the same frame reads it, and the pair has broken.
/// Before #639 `(gc)` posted a request that only a safe point ran, which here
/// would have answered `(0 #f)`.
#[test]
fn collects_at_its_call_with_safe_points_skipped() {
    assert_program_eval_to_without_safe_points(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define (collections) (cdr (assq 'collections (gc-stats))))
         (define key (list 'key))
         (define e (make-ephemeron key 'datum))
         (define (run)
           (let ((before (collections)))
             (set! key #f)
             (gc)
             (list (- (collections) before) (ephemeron-broken? e))))
         (run)",
        "(1 #t)",
    );
}

/// Where collection is deferred, `(gc)` posts the collection and counts it
/// in `deferred-collections`, as every `(gc)` posted before #639: inside a
/// comparator that `(test from-rust)`'s `member` calls from Rust, on a
/// nested loop, the pair stays whole; the outermost loop's next safe point
/// runs the collection, and then it is broken.
#[test]
fn gc_where_collection_is_deferred_posts_and_counts() {
    // Not with safe points skipped: a safe point is what runs what it posts.
    assert_program_eval_to(
        &format!(
            "{ONE_KEY}
         (import (only (test from-rust) member))
         (define (stat name) (cdr (assq name (gc-stats))))
         (define inside #f)
         (member 1 (list 1)
                 (lambda (x y)
                   (let ((c (stat 'collections)) (d (stat 'deferred-collections)))
                     (set! key #f)
                     (gc)
                     (set! inside (list (- (stat 'collections) c)
                                        (- (stat 'deferred-collections) d)
                                        (ephemeron-broken? e))))
                   (= x y)))
         (list inside (ephemeron-broken? e))"
        ),
        "((0 1 #f) #t)",
    );
}

/// A library body the backend loads at its top level, a `define-library`
/// form's, collects at its `(gc)` (#677). It was posted and counted there, as
/// it still is on a nested loop (above), while a body being loaded deferred
/// collection for as long as its unevaluated forms were held
/// (`ParsedLibrary`); the load's registry entry roots them now. At least one
/// collection, since under the stress lane allocation collects in the body
/// too.
#[test]
fn gc_in_a_library_body_collects_at_its_call() {
    assert_program_eval_to(
        "(define-library (gc in a body)
           (import (scheme base) (patina debug))
           (export observed)
           (begin
             (define (stat name) (cdr (assq name (gc-stats))))
             (define c (stat 'collections))
             (define d (stat 'deferred-collections))
             (gc)
             (define observed (list (< c (stat 'collections))
                                    (- (stat 'deferred-collections) d)))))
         (import (scheme base) (gc in a body))
         observed",
        "(#t 0)",
    );
}

// ─── What a procedure keeps while a call of its waits ────────────────────────
//
// Each program collects at a call where nothing reads the key again (#1410),
// and is run again with every safe point's collection turned off, as the tests
// above are. The tests whose names say so are the VM's only: a variable stays
// in the tree-walker's environment until its procedure returns. A value that
// has no name is dropped on both.

/// `body`, among what the tests of this section have in common.
fn watching(body: &str) -> String {
    format!(
        "(import (scheme base) (scheme lazy) (scheme ephemeron) (patina debug))
         (define e #f)
         (define (watch! k) (set! e (make-ephemeron k 'datum)))
         (define (id x) x)
         (define (collect) (gc) 'collected)
         (define (broken?) (ephemeron-broken? e))
         (define box (list #f))
         (define (put-key!) (set-car! box (list 'key)) (watch! (car box)))
         (define (take!) (let ((k (car box))) (set-car! box #f) k))
         {body}"
    )
}

fn assert_vm_eval_to(body: &str, expected: &str) {
    let program = watching(body);
    assert_eq!(eval_program_vm(&program), expected, "{body}");
    assert_eq!(
        eval_program_vm_without_safe_points(&program),
        expected,
        "without safe points: {body}"
    );
}

/// A variable that nothing reads again is no root, though its procedure has
/// not returned: a parameter, a rest list, a `let` variable, one that a
/// closure the procedure no longer needs has captured, and one that only the
/// branch not taken reads. Until #1410 a variable was a root until its
/// procedure returned.
#[test]
fn a_variable_is_no_root_after_its_last_use_on_the_vm() {
    for run in [
        "(define (run k) (watch! k) (gc) (broken?)) (run (list 'key))",
        "(define (run . ks) (watch! ks) (collect) (broken?)) (run 'a 'key)",
        "(define (run) (let ((k (list 'key))) (watch! k) (gc) (broken?))) (run)",
        "(define (run k) (let ((look! (lambda () (watch! k)))) (look!)) (gc) (broken?)) (run (list 'key))",
        "(define (run k again?) (watch! k) (collect) (if again? k (broken?)))
         (run (list 'key) #f)",
    ] {
        // The branch that reads `k` is in the code, so its frame keeps it.
        let expected = if run.contains("again?") { "#f" } else { "#t" };
        assert_vm_eval_to(run, expected);
    }
    // Decided before the collection, the branch is not in the way.
    assert_vm_eval_to(
        "(define (run k again?) (watch! k) (if again? k (begin (gc) (broken?))))
         (run (list 'key) #f)",
        "#t",
    );
}

/// A `reference-barrier` is a use, so what it names is kept until it.
#[test]
fn a_barrier_keeps_a_variable_on_the_vm() {
    assert_vm_eval_to(
        "(define (run k) (watch! k) (gc) (let ((b (broken?))) (reference-barrier k) b))
         (run (list 'key))",
        "#f",
    );
}

/// A register that waits for a call's value holds nothing left over from
/// before the call (#639, #1410). The map of the waiting frame names it,
/// since the code goes on to read the value, so what the register held would
/// otherwise live for as long as the callee runs: here the key, which
/// `(take!)` returned into the register the allocator gives the next value as
/// well (`patina --dump` shows both calls writing it), and which nothing reads
/// in between. No check build notices, since keeping a value longer frees
/// nothing early. On the tree-walker the key had a name in the environment that
/// the rest of the body runs in (#640).
///
/// Every way for a frame to wait: at a call of a primitive, of a closure
/// (whose own body collects), of a value, of a control primitive and of a
/// parameter's converter, at `apply` and at `call-with-values`' consumer; and
/// at an instruction that raised, while the handler runs.
#[test]
fn a_frame_that_waits_for_a_value_keeps_nothing_it_dropped() {
    for call in [
        "(gc)",
        "(collect)",
        "((id gc))",
        "((id collect))",
        "(apply collect '())",
        "(apply (id gc) '())",
        "(call-with-values (lambda () (values 1 2)) (lambda (a b) (gc)))",
        "(call-with-values values gc)",
        "(call/cc (lambda (k) (gc)))",
        "((id call/cc) (lambda (k) (k (gc))))",
        "(dynamic-wind (lambda () #f) gc (lambda () #f))",
        "(with-exception-handler (lambda (c) (gc)) (lambda () (id (raise-continuable 'c))))",
        "(make-parameter 1 (lambda (x) (gc) x))",
        "(force (make-promise (gc)))",
        "(force (delay (gc)))",
        "(guard (c (#t 'caught)) (with-exception-handler (lambda (c) (gc) (raise c))
                                   (lambda () (car 5))))",
    ] {
        assert_at_the_call(
            &watching(&format!(
                "(put-key!)
                 (define (run) (id (id (take!))) (id {call}) (broken?))
                 (run)"
            )),
            "#t",
        );
    }
    // The values a consumer is called with arrive in the register that then
    // waits for its value, so here the key is one of them.
    assert_at_the_call(
        &watching(
            "(define (make-key) (let ((k (list 'key))) (watch! k) k))
             (define (run) (id (call-with-values make-key (lambda (k) (gc)))) (broken?))
             (run)",
        ),
        "#t",
    );
    // A primitive's name, rebound since `run` was compiled.
    assert_at_the_call(
        &watching(
            "(put-key!)
             (define (run) (id (id (take!))) (id (vector-length #(1))) (broken?))
             (set! vector-length (lambda (v) (gc)))
             (run)",
        ),
        "#t",
    );
    // The failing instruction's own frame, under a handler that collects.
    for failing in [
        "(car 5)",
        "(vector-ref 5 0)",
        "(+ 'a 1)",
        "(5)",
        "(collect 1)",
        "unbound",
    ] {
        assert_at_the_call(
            &watching(&format!(
                "(put-key!)
                 (define (fail) (id (id (take!))) (id {failing}) 'not-reached)
                 (call/cc (lambda (k)
                   (with-exception-handler (lambda (c) (gc) (k (broken?))) fail)))"
            )),
            "#t",
        );
    }
}

/// The value of an expression that is not its body's last is dropped before
/// the rest runs, wherever the body is. On the tree-walker it stayed alive
/// until the procedure returned, and at top level until the form was done
/// (#640).
#[test]
fn a_discarded_value_is_dropped_before_the_rest_runs() {
    for body in [
        "(take!) (check)",
        "(id (id (take!))) (check)",
        "(take!) (id 2) (id 3) (check)",
        "(begin (take!) (check))",
        "(begin (id 1) (take!)) (check)",
        "(if (id 1) (take!) 2) (check)",
        "(let ((a 1)) (take!) (check))",
        "(define a (id 1)) (take!) (check)",
        "(id (begin (take!) (check)))",
        "(let ((k (car box))) (set-car! box #f) k) (check)",
        "(call-with-values (lambda () (values (take!) 1)) values) (check)",
        "(call/cc (lambda (k) (k (take!)))) (check)",
        "(call/cc (lambda (k) (take!) (check)))",
        "(dynamic-wind (lambda () 1) take! (lambda () 1)) (check)",
        "(dynamic-wind (lambda () 1) (lambda () (take!) (check)) (lambda () 1))",
        "(guard (c (#t (take!))) (raise 1)) (check)",
        "(guard (c (#t 1)) (take!) (check))",
        "(force (delay (take!))) (check)",
        "`(1 ,(take!)) (check)",
        "(if (begin (car box) #f) 1 2) (car box) (set-car! box #f) (check)",
    ] {
        // `check` collects where the procedure's frame, and its body's, wait.
        let check = "(define-syntax check
                       (syntax-rules () ((_) (id (begin (gc) (broken?))))))";
        for program in [
            format!("{check} (define (run) {body}) (put-key!) (run)"),
            format!("{check} (put-key!) (begin {body})"),
        ] {
            assert_at_the_call(&watching(&program), "#t");
        }
    }
}

/// A tail call has given its frame away, so a frame found just after one
/// keeps nothing, though another branch's code starts at that pc and reads
/// the key. The callee is no procedure, and the handler collects.
#[test]
fn a_frame_keeps_nothing_after_its_tail_call_on_the_vm() {
    assert_vm_eval_to(
        "(define (run k callee) (watch! k) (if callee (callee) (id k)))
         (call/cc (lambda (return)
           (with-exception-handler (lambda (c) (gc) (return (broken?)))
                                   (lambda () (run (list 'key) 5) 'not-reached))))",
        "#t",
    );
}

// ─── `gc` as a control primitive's thunk ─────────────────────────────────────
//
// `gc` is the first resumable primitive that takes no arguments, so it is the
// first a control primitive can be handed as a thunk. Its collecting stub
// then goes over a stub frame of the control primitive's own — on the VM the
// value forms' stubs and the frames of a jump's, an abort's and a composable
// re-entry's travel; on the tree-walker under the continuation the control
// primitive built — where no resumable primitive's frame went before #639.

/// Both `dynamic-wind` thunks are `gc`. The first key dies before the call
/// and the before thunk breaks it; the second dies in the body and the after
/// thunk breaks it, run by the extent's normal exit, by the travel of a
/// jump out of the body, or by an abort's. In head position, as a value, and
/// through `apply`.
#[test]
fn gc_as_both_dynamic_wind_thunks_breaks_a_dead_key() {
    let program = |call: &str| {
        format!(
            "(import (scheme base) (scheme ephemeron) (patina debug))
             (define (as-value procedure) procedure)
             (define k1 (list 'k1))
             (define k2 (list 'k2))
             (define e1 (make-ephemeron k1 'd1))
             (define e2 (make-ephemeron k2 'd2))
             (define seen '())
             (define (note!) (set! seen (cons (list (ephemeron-broken? e1)
                                                    (ephemeron-broken? e2))
                                              seen)))
             (define t (make-continuation-prompt-tag 'p))
             (set! k1 #f)
             {call}
             (note!)
             (reverse seen)"
        )
    };
    let returns = "(lambda () (note!) (set! k2 #f))";
    let jumps = "(lambda () (note!) (set! k2 #f) (k 'out))";
    let aborts = "(lambda () (note!) (set! k2 #f) (abort-current-continuation t 'out))";
    let mut calls = vec![format!("(apply dynamic-wind (list gc {returns} gc))")];
    for wind in ["dynamic-wind", "(as-value dynamic-wind)"] {
        calls.push(format!("({wind} gc {returns} gc)"));
        calls.push(format!("(call/cc (lambda (k) ({wind} gc {jumps} gc)))"));
        calls.push(format!(
            "(call-with-continuation-prompt (lambda () ({wind} gc {aborts} gc))
                                            t
                                            (lambda (v . _) v))"
        ));
    }
    for call in calls {
        assert_at_the_call(&program(&call), "((#t #f) (#t #t))");
    }
}

/// `gc` as `with-exception-handler`'s thunk, `call-with-continuation-
/// prompt`'s body and `call-with-values`' producer, each in head position
/// and reached as a value.
#[test]
fn gc_as_a_control_primitives_thunk_breaks_a_dead_key() {
    for (operator, call) in [
        ("with-exception-handler", "(lambda (c) c) gc"),
        (
            "call-with-continuation-prompt",
            "gc (make-continuation-prompt-tag 'p) (lambda (v k) v)",
        ),
    ] {
        for operator in [operator.to_string(), format!("(as-value {operator})")] {
            assert_after_one_key(
                &format!(
                    "(define (as-value procedure) procedure)
                     (define (run) (set! key #f) ({operator} {call}) (ephemeron-broken? e))
                     (run)"
                ),
                "#t",
            );
        }
    }
    for operator in ["call-with-values", "(as-value call-with-values)"] {
        assert_after_one_key(
            &format!(
                "(define (as-value procedure) procedure)
                 (define (run)
                   (set! key #f)
                   ({operator} gc (lambda ignored (ephemeron-broken? e))))
                 (run)"
            ),
            "#t",
        );
    }
}

/// `gc` as the before thunk that resuming an abort's composable continuation
/// runs again on its way back into the extent: the key dies between the
/// abort and the resume, and the body, going on from the abort, sees it
/// broken.
#[test]
fn gc_as_the_before_thunk_of_a_resumed_extent_breaks_a_dead_key() {
    for wind in ["dynamic-wind", "(as-value dynamic-wind)"] {
        assert_after_one_key(
            &format!(
                "(define (as-value procedure) procedure)
                 (define t (make-continuation-prompt-tag 'p))
                 ;; The handler takes the abort's value and its composable
                 ;; continuation, which `abort/k` captures and carries as a
                 ;; second abort value (#1029).
                 (define (abort/k tag v)
                   (call-with-composable-continuation
                     (lambda (k) (abort-current-continuation tag v k))
                     tag))
                 (define resume #f)
                 (define seen '())
                 (call-with-continuation-prompt
                   (lambda ()
                     ({wind} gc
                             (lambda ()
                               (abort/k t 'captured)
                               (set! seen (cons (ephemeron-broken? e) seen)))
                             (lambda () #f)))
                   t
                   (lambda (v k) (set! resume k)))
                 (set! key #f)
                 (resume 'again)
                 seen"
            ),
            "(#t)",
        );
    }
}

/// A continuation captured just before `(gc)` and re-entered twice: each
/// pass drops one more key, and its `(gc)` breaks that pair and no other.
#[test]
fn gc_in_a_reentered_continuation_breaks_each_newly_dead_key() {
    assert_at_the_call(
        "(import (scheme base) (scheme ephemeron) (patina debug))
         (define keys (list (list 'a) (list 'b) (list 'c)))
         (define es (map (lambda (k) (make-ephemeron k 'd)) keys))
         (define again #f)
         (define seen '())
         (define (run)
           (let ((i (call/cc (lambda (k) (set! again k) 0))))
             (set! keys (cdr keys))
             (gc)
             (set! seen (cons (map ephemeron-broken? es) seen))
             (when (< i 2) (again (+ i 1)))))
         (run)
         (reverse seen)",
        "((#t #f #f) (#t #t #f) (#t #t #t))",
    );
}

/// `(gc)` in code that `eval` and `load` run, which each machine runs in its
/// own loop rather than a nested one (#477), collects at its call there too.
#[test]
fn gc_in_evaluated_and_loaded_code_breaks_a_dead_key() {
    assert_after_one_key(
        "(import (scheme eval))
         (define (run)
           (set! key #f)
           (eval '(gc) (environment '(patina debug)))
           (ephemeron-broken? e))
         (run)",
        "#t",
    );
    let dir = tempfile::tempdir().expect("temporary directory");
    let path = scratch_path(&dir, "collect.scm");
    std::fs::write(
        &path,
        "(set! key #f) (gc) (set! inside (ephemeron-broken? e))",
    )
    .expect("write the file to load");
    assert_after_one_key(
        &format!(
            "(import (scheme load))
             (define inside #f)
             (load \"{path}\")
             inside"
        ),
        "#t",
    );
}

/// `(gc)` in a parameter's converter, which `make-parameter` and
/// `parameterize` call from a resumable primitive's stub (#478): one
/// suspended call under another.
#[test]
fn gc_in_a_parameter_converter_breaks_a_dead_key() {
    let convert = "(define (convert x)
                     (if (eq? x 'collect)
                         (begin (set! key #f) (gc) (ephemeron-broken? e))
                         x))";
    for program in [
        format!(
            "{convert}
             (define p (make-parameter 0 convert))
             (parameterize ((p 'collect)) (p))"
        ),
        format!(
            "{convert}
             (define p (make-parameter 'collect convert))
             (p)"
        ),
    ] {
        assert_after_one_key(&program, "#t");
    }
}

/// #609: one `(gc)` over a chain of 16,000 ephemerons, `e_i = (k_i →
/// k_(i+1))`, held from `k_0` and with the ephemerons listed in either
/// order, asks whether an ephemeron's key is marked once per ephemeron in
/// both orders, on both backends. The round-based fixpoint before 5a.12b
/// asked once per pending ephemeron per round, about n²/2 times in one of
/// them: work counted, not timed. Each backend collects only at `(gc)`.
#[test]
fn a_chain_of_ephemerons_is_resolved_in_linear_work_in_either_order() {
    use patina_interpreter::Backend;
    const N: u64 = 16_000;
    for forward in [true, false] {
        let program = format!(
            "(import (scheme base) (scheme ephemeron) (patina debug))
             (define n {N})
             (define keys
               (let loop ((i n) (acc '()))
                 (if (< i 0) acc (loop (- i 1) (cons (list i) acc)))))
             (define k0 (car keys))
             (define ephs
               (let loop ((ks keys) (acc '()))
                 (if (null? (cdr ks))
                     acc
                     (loop (cdr ks) (cons (make-ephemeron (car ks) (cadr ks)) acc)))))
             (define held {})
             (set! keys #f)
             (set! ephs #f)
             (gc)
             (ephemeron-broken? (car held))",
            if forward { "(reverse ephs)" } else { "ephs" }
        );
        let order = if forward { "forward" } else { "reverse" };
        let vm = vm_interpreter_gc_off();
        let tree_walker = tree_walker_interpreter_gc_off();
        let checks = [
            (
                "VM",
                vm.eval_program(&program)
                    .map(|v| vm.display_tagged(&v))
                    .map_err(|e| e.to_string()),
                vm.backend().heap().borrow().gc_last_ephemeron_checks(),
            ),
            (
                "tree-walker",
                tree_walker
                    .eval_program(&program)
                    .map(|v| tree_walker.display_tagged(&v))
                    .map_err(|e| e.to_string()),
                tree_walker
                    .backend()
                    .heap()
                    .borrow()
                    .gc_last_ephemeron_checks(),
            ),
        ];
        for (backend, answer, checks) in checks {
            let answer = answer.unwrap_or_else(|e| panic!("{backend}, {order}: {e}"));
            assert_eq!(answer, "#f", "{backend}, {order}: no link is broken");
            assert!(
                (N..=2 * N).contains(&checks),
                "{backend}, {order}: {checks} key checks for {N} ephemerons"
            );
        }
    }
}
