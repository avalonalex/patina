//! Weak continuation side tables (`docs/GC_DESIGN.md` §9.5).
//!
//! The stores on `VmState` must behave like weak tables keyed by their
//! `VmContinuationRef` / `VmDelimitedContinuationRef` heap objects: an entry
//! whose ref object survives marking keeps its payload (and everything the
//! payload's snapshot pins) alive; an entry whose ref died is pruned, and the
//! heap values only its snapshot pinned become reclaimable in the same
//! collection.
//!
//! These tests drive the collector directly against a hand-built `VmState`,
//! through `patina-core`'s test-only entry (`collect_for_tests`; the
//! collector itself is crate-private, #624), so they can assert on store
//! contents and arena free lists — the Scheme-level behavior is covered in
//! `patina-tests/tests/gc_vm.rs`.

use super::VmState;
use crate::types::{
    CallFrame, Depth, ExceptionHandler, Extent, FrameStack, PromptFrame, VmContinuation,
    VmDelimitedContinuation,
};
use patina_core::heap::gc::collect_for_tests;
use patina_core::tagged_value::TaggedValue;
use std::rc::Rc;

// Root the fixture in an owned frame/window instead of exposing a raw
// register Vec in the public runtime API.
fn pin_in_register(state: &mut VmState, value: TaggedValue) {
    if state.execution.is_empty() {
        let code = super::tests::load_ref(state, super::tests::code());
        state
            .execution
            .push_frame(code, CallFrame::NO_CLOSURE, 0)
            .unwrap();
    }
    let base = state.execution.top_frame().unwrap().register_base;
    state.execution.set_top(base, 0, value);
}

/// A `VmState` with no primitives installed — unlike `integration.rs`'s
/// `fresh_state`, these tests drive the collector directly and need only
/// the heap and the side tables.
fn bare_state() -> VmState {
    VmState::on_a_fresh_heap()
}

/// A register stack of one frame of hand-built code, which has no maps and
/// keeps every register, whose one register holds `payload`.
fn stack_pinning(payload: TaggedValue) -> FrameStack {
    // Hand-built code, named by a fixnum where a descriptor would be: the
    // walk keeps every register of code with no maps.
    let code = Rc::new(super::tests::code());
    FrameStack::holding(
        crate::types::CodeRef::hand_built(TaggedValue::fixnum(0), &code),
        CallFrame::NO_CLOSURE,
        &[payload],
    )
}

/// A full continuation whose register snapshot pins `payload`.
fn continuation_pinning(payload: TaggedValue) -> VmContinuation {
    VmContinuation {
        stack: stack_pinning(payload),
        dynamic_winds: Extent::EMPTY,
        prompt_stack: Extent::EMPTY,
        exception_handlers: Extent::EMPTY,
        // No hole in the window: a capture clears the register its
        // `deliver_reg` names (#906), and this one holds the payload.
        deliver_reg: CallFrame::NO_RETURN,
        exit_status: None,
        abort_landing: false,
        reentry: std::rc::Rc::from(Vec::new()),
        stack_reserve_open: false,
    }
}

fn delimited_continuation_pinning(payload: TaggedValue) -> VmDelimitedContinuation {
    VmDelimitedContinuation {
        stack: stack_pinning(payload),
        dynamic_winds: Extent::EMPTY,
        deliver_reg: None,
        depth_at_capture: Depth::BASE,
        wind_depth_at_capture: 0,
        handler_depth_at_capture: 0,
        prompt_stack: Extent::EMPTY,
        exception_handlers: Extent::EMPTY,
    }
}

/// The dynamic environment a delimited continuation carries is traced, not
/// just its registers.
///
/// A prompt tag, a prompt handler and an exception handler reachable from
/// **nothing else**: the delimited store is weak, so
/// `trace_delimited_continuation`'s visits are all that keep them alive, and
/// the failure mode of losing one is a use-after-free.
///
/// The registers are deliberately empty. Pinning the same value through the
/// registers *and* the new fields — the obvious way to write this — passes
/// with the new tracing deleted, because the registers reach it anyway.
#[test]
fn a_carried_prompt_and_handler_are_traced() {
    let mut state = bare_state();
    let (tag, prompt_handler, exception_handler, prompt_stack, exception_handlers) = {
        let mut heap = state.heap.borrow_mut();
        let tag = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let prompt_handler = heap.alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);
        let exception_handler = heap.alloc_pair(TaggedValue::fixnum(3), TaggedValue::NULL);
        // The extents are heap vectors (#944), reached only through the
        // snapshot as the values in them are.
        let prompt_stack = Extent::capture(
            &mut heap,
            &[PromptFrame {
                tag,
                stack_depth: Depth::BASE,
                handler: prompt_handler,
                dst: 0,
                dynamic_wind_depth: 0,
                exception_handler_depth: 0,
            }],
        );
        let exception_handlers = Extent::capture(
            &mut heap,
            &[ExceptionHandler {
                handler: exception_handler,
                stack_depth: Depth::BASE,
            }],
        );
        (
            tag,
            prompt_handler,
            exception_handler,
            prompt_stack,
            exception_handlers,
        )
    };
    let cont = VmDelimitedContinuation {
        stack: FrameStack::default(),
        dynamic_winds: Extent::EMPTY,
        deliver_reg: None,
        depth_at_capture: Depth::BASE,
        wind_depth_at_capture: 0,
        handler_depth_at_capture: 0,
        prompt_stack,
        exception_handlers,
    };
    let cont_ref = state.alloc_vm_delimited_continuation(cont);
    pin_in_register(&mut state, cont_ref);

    collect(&state);

    let heap = state.heap.borrow();
    assert_eq!(
        heap.stats().free_pairs,
        0,
        "nothing the snapshot pins is free"
    );
    assert_eq!(heap.car(tag), TaggedValue::fixnum(1));
    assert_eq!(heap.car(prompt_handler), TaggedValue::fixnum(2));
    assert_eq!(heap.car(exception_handler), TaggedValue::fixnum(3));
    assert_eq!(heap.stats().free_vectors, 0, "nor either extent's vector");
}

fn collect(state: &VmState) {
    let mut heap = state.heap.borrow_mut();
    collect_for_tests(&mut heap, &[state]);
}

#[test]
fn dead_entry_pruned_live_entry_survives() {
    let mut state = bare_state();

    let live_pin = state
        .heap
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
    let dead_pin = state
        .heap
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);

    let live_ref = state.alloc_vm_continuation(continuation_pinning(live_pin));
    let _dead_ref = state.alloc_vm_continuation(continuation_pinning(dead_pin));
    // Only the live ref is rooted (register file); the dead ref is dropped.
    pin_in_register(&mut state, live_ref);
    assert_eq!(state.continuation_store.borrow().len(), 2);

    collect(&state);

    // Dead entry pruned; the pair only its snapshot pinned is reclaimed
    // (the sole free pair — the live snapshot's pin survived).
    assert_eq!(state.continuation_store.borrow().len(), 1);
    assert!(state.get_vm_continuation(live_ref).is_some());
    let heap = state.heap.borrow();
    assert_eq!(heap.stats().free_pairs, 1);
    assert_eq!(heap.car(live_pin), TaggedValue::fixnum(1));
}

#[test]
fn continuation_reachable_only_through_live_payload_survives() {
    // k_inner's ref exists only inside k_outer's register snapshot: the weak
    // fixpoint must trace k_outer's payload (its ref is rooted) and thereby
    // prove k_inner live — one round of discovery per chain link.
    let mut state = bare_state();

    let inner_pin = state
        .heap
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(7), TaggedValue::NULL);
    let inner_ref = state.alloc_vm_continuation(continuation_pinning(inner_pin));
    let outer_ref = state.alloc_vm_continuation(continuation_pinning(inner_ref));
    pin_in_register(&mut state, outer_ref);

    collect(&state);

    assert_eq!(state.continuation_store.borrow().len(), 2);
    assert!(state.get_vm_continuation(inner_ref).is_some());
    let heap = state.heap.borrow();
    assert_eq!(heap.stats().free_pairs, 0);
    assert_eq!(heap.car(inner_pin), TaggedValue::fixnum(7));
}

#[test]
fn dead_chain_fully_pruned_in_one_collection() {
    // A chain of captures where each snapshot pins the previous ref — the
    // ctak shape. Once the head ref is dropped, no entry may keep another
    // alive through the side table: the whole chain must go in ONE
    // collection, not one link per collection.
    let mut state = bare_state();

    let mut prev = TaggedValue::NULL;
    for _ in 0..10 {
        prev = state.alloc_vm_continuation(continuation_pinning(prev));
    }
    assert_eq!(state.continuation_store.borrow().len(), 10);

    collect(&state);

    assert_eq!(state.continuation_store.borrow().len(), 0);
}

#[test]
fn delimited_entries_weak_too() {
    let mut state = bare_state();

    let live_pin = state
        .heap
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(3), TaggedValue::NULL);
    let dead_pin = state
        .heap
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(4), TaggedValue::NULL);

    let live_ref = state.alloc_vm_delimited_continuation(delimited_continuation_pinning(live_pin));
    let _dead_ref = state.alloc_vm_delimited_continuation(delimited_continuation_pinning(dead_pin));
    pin_in_register(&mut state, live_ref);

    collect(&state);

    assert_eq!(state.delimited_continuation_store.borrow().len(), 1);
    assert!(state.get_vm_delimited_continuation(live_ref).is_some());
    let heap = state.heap.borrow();
    assert_eq!(heap.stats().free_pairs, 1);
    assert_eq!(heap.car(live_pin), TaggedValue::fixnum(3));
}

#[test]
fn full_and_delimited_refs_cross_reference() {
    // A rooted full continuation whose snapshot pins a delimited ref: the
    // fixpoint must cross store boundaries in both directions.
    let mut state = bare_state();

    let pin = state
        .heap
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(9), TaggedValue::NULL);
    let delim_ref = state.alloc_vm_delimited_continuation(delimited_continuation_pinning(pin));
    let full_ref = state.alloc_vm_continuation(continuation_pinning(delim_ref));
    pin_in_register(&mut state, full_ref);

    collect(&state);

    assert_eq!(state.continuation_store.borrow().len(), 1);
    assert_eq!(state.delimited_continuation_store.borrow().len(), 1);
    let heap = state.heap.borrow();
    assert_eq!(heap.car(pin), TaggedValue::fixnum(9));
}

#[test]
fn store_stays_bounded_under_capture_churn() {
    // The §9.5 blowup in miniature: repeated capture-and-drop cycles with
    // periodic collections must not grow the store or the pair arena.
    let mut state = bare_state();

    for round in 0..10 {
        for i in 0..100 {
            let pin = state
                .heap
                .borrow_mut()
                .alloc_pair(TaggedValue::fixnum(i), TaggedValue::NULL);
            let _ = state.alloc_vm_continuation(continuation_pinning(pin));
        }
        collect(&state);
        assert_eq!(
            state.continuation_store.borrow().len(),
            0,
            "store leaked entries after round {round}"
        );
    }
    // Every round's snapshot pins were reclaimed: the arena never grows past
    // one round's worth of pairs.
    assert!(state.heap.borrow().stats().pairs <= 100);
}
