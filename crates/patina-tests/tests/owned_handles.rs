//! A host keeps a value through a handle, on both backends (#605).
//!
//! Every `eval_*` method answered a bare `TaggedValue`, which names a slot and
//! roots nothing: a value a host kept across a later evaluation that collected
//! read whatever came to occupy its slot, a use after free in a debug build
//! and another object in a release one. The `eval_*_owned` methods answer an
//! `Owned` handle, which the heap roots until the handle is dropped, and the
//! loop behind every program entry holds the last form's value the same way,
//! so a program that carries on past errors still has the last value it got.

mod common;
use common::{tree_walker_interpreter, vm_interpreter};
use patina_interpreter::{Backend, Interpreter};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Defines `churn`, which allocates enough to collect on its own.
const PRELUDE: &str = "(import (scheme base) (patina debug))
    (define (churn n) (if (> n 0) (begin (cons n n) (churn (- n 1)))))";

/// Collects, by allocation and then by `(gc)`, and allocates into the slots
/// that frees, so that a freed value reads as another.
const CHURN: &str = "(churn 200000) (gc) (define keep (list 'a 'b 'c 'd))";

fn collections<B: Backend>(interp: &Interpreter<B>) -> u64 {
    interp.gc_stats().collections
}

fn handles<B: Backend>(interp: &Interpreter<B>) -> usize {
    interp.gc_stats().handles
}

/// The message of the panic `f` raises.
fn panic_message(f: impl FnOnce()) -> String {
    let payload = catch_unwind(AssertUnwindSafe(f)).expect_err("a panic");
    match payload.downcast::<String>() {
        Ok(message) => *message,
        Err(payload) => payload
            .downcast_ref::<&str>()
            .map(|message| message.to_string())
            .unwrap_or_default(),
    }
}

/// #605's first program: a value kept across a program that collects.
fn kept_across_a_collection<B: Backend>(interp: Interpreter<B>) -> String {
    interp.eval_program(PRELUDE).unwrap();
    let held = interp.eval_str("(list 'held (vector 1 2 3))").unwrap();
    let before = collections(&interp);
    interp.eval_program(CHURN).unwrap();
    assert!(collections(&interp) > before, "the program did not collect");
    interp.display_tagged(&held)
}

#[test]
fn a_kept_value_survives_a_later_program_that_collects() {
    assert_eq!(
        kept_across_a_collection(vm_interpreter()),
        "(held #(1 2 3))"
    );
    assert_eq!(
        kept_across_a_collection(tree_walker_interpreter()),
        "(held #(1 2 3))"
    );
}

/// #605's second program: the last value of a program that carries on past
/// an error, where the failing form collects.
fn last_value_after_a_failing_form<B: Backend>(interp: Interpreter<B>) -> [String; 2] {
    interp.eval_program(PRELUDE).unwrap();
    let program = "(list 'first 1 2) (begin (churn 200000) (gc) (car 5))";
    let before = collections(&interp);
    let owned = interp.eval_program_resilient(program);
    assert!(collections(&interp) > before, "the program did not collect");
    let owned = interp.display_tagged(&owned);
    // Read bare, once its handle has dropped: until the next evaluation.
    let bare = interp.raw_value(&interp.eval_program_resilient(program));
    [owned, interp.display_tagged(bare)]
}

#[test]
fn a_program_that_carries_on_keeps_its_last_value() {
    let expected = ["(first 1 2)", "(first 1 2)"];
    assert_eq!(last_value_after_a_failing_form(vm_interpreter()), expected);
    assert_eq!(
        last_value_after_a_failing_form(tree_walker_interpreter()),
        expected
    );
}

/// A global read through `lookup`, kept after the program rebinds it.
fn global_kept_after_rebinding<B: Backend>(interp: Interpreter<B>) -> String {
    interp
        .eval_program(&format!(
            "{PRELUDE} (define global (list 'global (vector 4 5 6)))"
        ))
        .unwrap();
    assert!(interp.lookup("no-such-global").is_none());
    let held = interp.lookup("global").expect("`global` is bound");
    interp
        .eval_program(&format!("(set! global #f) {CHURN}"))
        .unwrap();
    interp.display_tagged(&held)
}

#[test]
fn a_global_read_by_lookup_survives_its_rebinding() {
    let expected = "(global #(4 5 6))";
    assert_eq!(global_kept_after_rebinding(vm_interpreter()), expected);
    assert_eq!(
        global_kept_after_rebinding(tree_walker_interpreter()),
        expected
    );
}

/// A clone is a handle of its own: it keeps the value after the original is
/// dropped.
fn kept_by_a_clone<B: Backend>(interp: Interpreter<B>) -> String {
    interp.eval_program(PRELUDE).unwrap();
    let held = interp.eval_str("(list 'cloned \"text\")").unwrap();
    let copy = held.clone();
    drop(held);
    interp.eval_program(CHURN).unwrap();
    interp.display_tagged(&copy)
}

#[test]
fn a_clone_keeps_the_value_after_the_original_is_dropped() {
    let expected = "(cloned \"text\")";
    assert_eq!(kept_by_a_clone(vm_interpreter()), expected);
    assert_eq!(kept_by_a_clone(tree_walker_interpreter()), expected);
}

/// The only handles alive are the ones the host holds: each entry point lets
/// go of the one it held its running value in, whether the program finished,
/// failed or carried on.
fn handles_left_behind<B: Backend>(interp: Interpreter<B>) {
    interp.eval_program("(import (scheme base))").unwrap();
    assert_eq!(handles(&interp), 0);
    let held = interp.eval_program("1 2 3").unwrap();
    assert_eq!(handles(&interp), 1);
    drop(interp.eval_program_resilient("1 (car 5) 2"));
    let (result, _) = interp.eval_program_with_source_name("1 (car 5)", "stops.scm");
    assert!(result.is_err());
    assert!(interp.eval_program("1 (").is_err());
    assert!(interp.eval_str("(car 5)").is_err());
    let bare = interp.raw_value(&interp.eval_program("4 5").unwrap());
    assert_eq!(bare.as_fixnum(), Some(5));
    assert_eq!(handles(&interp), 1);
    assert_eq!(interp.raw_value(&held).as_fixnum(), Some(3));
    drop(held);
    assert_eq!(handles(&interp), 0);
}

#[test]
fn evaluation_leaves_no_handle_behind() {
    handles_left_behind(vm_interpreter());
    handles_left_behind(tree_walker_interpreter());
}

/// The values of `(gc-stats)`'s `collections`, `external-bytes`,
/// `deferred-collections` and `ports` in `alist`, one written out, the
/// second less `code-bytes`: on the VM the form that reads them has code of
/// its own, which is let go as it returns (#1354). The form
/// that reads them is `(gc-stats)` alone, which defines and captures
/// nothing, so that what it reads is what the heap holds once it returns:
/// on the tree-walker a `let` or a `lambda` evaluated after the reading
/// would hold a frame, external bytes since GC stage 5c.11 (#1055).
fn gc_stats_keys(alist: &str) -> [u64; 4] {
    let read = |key: &str| -> u64 {
        let entry = format!("({key} . ");
        let (_, rest) = alist.split_once(&entry).expect(key);
        let (value, _) = rest.split_once(')').expect(key);
        value.parse().expect(key)
    };
    [
        read("collections"),
        read("external-bytes") - read("code-bytes"),
        read("deferred-collections"),
        read("ports"),
    ]
}

/// A `(gc)` where collection is deferred, which posts the collection and
/// counts it in `deferred-collections`: in a comparator that `(patina
/// internal lists)`'s `member` calls from Rust, on a nested loop. Then a
/// string port, and a `(gc)` at the top level, which collects.
const DEFERS_OPENS_AND_COLLECTS: &str = "(import (only (patina internal lists) member))
    (member 1 (list 1) (lambda (x y) (gc) (= x y)))
    (define port (open-input-string \"held\"))
    (gc)";

/// What `gc_stats()` reads, against what `(gc-stats)` reported just before.
/// Safe points are off, so the alist `(gc-stats)` allocates posts no
/// collection that runs before the host reads, and the deferred `(gc)`'s
/// collection stays posted until the top-level `(gc)` runs one at its
/// call.
fn read_as_gc_stats_does<B: Backend>(interp: Interpreter<B>) {
    interp.backend().heap().borrow().set_skip_safe_points(true);
    interp.eval_program(PRELUDE).unwrap();
    let before = interp.gc_stats();
    interp.eval_program(DEFERS_OPENS_AND_COLLECTS).unwrap();
    let mut charge = interp.external_bytes();
    charge.increase(1 << 20);
    let keys = interp.eval_str("(gc-stats)").unwrap();
    let stats = interp.gc_stats();
    let code = interp.backend().heap().borrow().code_bytes();
    assert_eq!(
        gc_stats_keys(&interp.display_tagged(&keys)),
        [
            stats.collections,
            (stats.external_bytes - code) as u64,
            stats.deferred_collections,
            stats.ports as u64
        ],
        "collections, external-bytes less code, deferred-collections, ports"
    );
    assert!(
        stats.collections > before.collections,
        "the program did not collect"
    );
    assert!(
        stats.deferred_collections > before.deferred_collections,
        "the deferred `(gc)` was not counted"
    );
    assert!(
        stats.external_bytes >= 1 << 20,
        "the host's charge is counted"
    );
    assert!(stats.ports > before.ports, "the string port has an entry");

    let held = stats.handles;
    let first = interp.eval_str("1").unwrap();
    let second = interp.eval_str("2").unwrap();
    assert_eq!(interp.gc_stats().handles, held + 2);
    drop((first, second, keys));
    assert_eq!(interp.gc_stats().handles, held - 1);
    drop(charge);
    assert_eq!(
        interp.gc_stats().external_bytes,
        stats.external_bytes - (1 << 20)
    );
}

#[test]
fn gc_stats_reads_as_gc_stats_does() {
    read_as_gc_stats_does(vm_interpreter());
    read_as_gc_stats_does(tree_walker_interpreter());
}

#[test]
fn a_handle_used_with_another_interpreter_is_refused() {
    let vm = vm_interpreter();
    let tree_walker = tree_walker_interpreter();
    let held = vm.eval_str("(list 1 2)").unwrap();
    let message = panic_message(|| {
        tree_walker.display_tagged(&held);
    });
    assert!(message.contains("used with heap"), "{message}");
    let other_vm = vm_interpreter();
    let message = panic_message(|| {
        other_vm.raw_value(&held);
    });
    assert!(message.contains("used with heap"), "{message}");
    // Refused, not spoiled: the interpreter that made it still reads it.
    assert_eq!(vm.display_tagged(&held), "(1 2)");
}

/// A handle kept past its interpreter keeps nothing alive, and dropping it,
/// or a clone of it, does nothing.
fn kept_past_its_interpreter<B: Backend>(interp: Interpreter<B>) {
    let held = interp.eval_str("(list 'held 1 2)").unwrap();
    let copy = held.clone();
    let heap = interp.heap_probe();
    assert!(
        !heap.is_gone(),
        "the heap is alive while its interpreter is"
    );
    drop(interp);
    assert!(heap.is_gone(), "a handle kept the heap alive");
    drop(held);
    let again = copy.clone();
    drop(copy);
    drop(again);
}

#[test]
fn a_handle_kept_past_its_interpreter_holds_nothing() {
    kept_past_its_interpreter(vm_interpreter());
    kept_past_its_interpreter(tree_walker_interpreter());
}

/// The first program's last value, a fresh list, held by nothing but an
/// ephemeron keyed on it, read back after a second program collects in its
/// first form.
fn dropped_and_collected<B: Backend>(interp: Interpreter<B>) -> String {
    interp
        .eval_program(
            "(import (scheme base) (scheme ephemeron) (patina debug))
             (define e #f)
             (let ((k (list 'key))) (set! e (make-ephemeron k 'datum)) k)",
        )
        .unwrap();
    let broken = interp.eval_program("(gc) (ephemeron-broken? e)").unwrap();
    interp.display_tagged(&broken)
}

/// A value the host did not keep is freed by the next evaluation's
/// collection, its first form's included (#680). The tree-walker kept the
/// last value of an evaluation bound in the global environment, under the name
/// its CPS transform made for the continuation that received it, until a
/// later form bound the name again.
#[test]
fn a_value_the_host_dropped_is_freed_by_the_next_evaluation() {
    assert_eq!(dropped_and_collected(vm_interpreter()), "#t");
    assert_eq!(dropped_and_collected(tree_walker_interpreter()), "#t");
}
