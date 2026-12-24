//! Continuations as heap objects (GC stage 4e.5, #945).
//!
//! A full or delimited continuation is one heap object whose payload is
//! words (`types::continuation`): the marker traces it from whatever holds
//! it, as it traces a vector, and the sweep frees it, and with it whatever
//! only its words held, in the collection that finds it unreachable. So a
//! continuation reachable only from another's words lives, a dead chain
//! of them goes in one collection, and capture churn leaves nothing
//! behind.
//!
//! Until 4e.5 the payloads lived in two weak side tables on `VmState`, and
//! these tests were the tables' (`weak_continuation_tests.rs`): that an
//! entry whose handle died was pruned, that the fixpoint crossed from one
//! table to the other, and that the tables stayed bounded. They hold the
//! object to the same behaviour, with no table to look in.
//!
//! These tests drive the collector directly against a hand-built `VmState`,
//! through `patina-core`'s test-only entry (`collect_for_tests`; the
//! collector itself is crate-private, #624), so they can count exactly
//! what a collection found live (`HeapStats::gc_live_objects`) against a
//! collection of the same state before the test's allocations — the
//! Scheme-level behavior is covered in `patina-tests/tests/gc_vm.rs`. Until
//! 5a.0.8b (#1053) they read the arenas' free lists, which a heap without
//! them cannot.

use super::{CaptureFrames, VmState};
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
/// the heap.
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

/// The head of a full continuation with no extent.
fn full_head() -> VmContinuation {
    VmContinuation {
        dynamic_winds: Extent::EMPTY,
        prompt_stack: Extent::EMPTY,
        exception_handlers: Extent::EMPTY,
        // No hole in the window: a capture clears the register its
        // `deliver_reg` names (#906), and this one holds the payload.
        deliver_reg: CallFrame::NO_RETURN,
        exit_status: None,
        abort_landing: false,
        stack_reserve_open: false,
    }
}

/// The head of a delimited continuation with no extent.
fn delimited_head() -> VmDelimitedContinuation {
    VmDelimitedContinuation {
        dynamic_winds: Extent::EMPTY,
        deliver_reg: None,
        depth_at_capture: Depth::BASE,
        wind_depth_at_capture: 0,
        handler_depth_at_capture: 0,
        prompt_stack: Extent::EMPTY,
        exception_handlers: Extent::EMPTY,
    }
}

/// A full continuation whose copy of the stack holds `payload`.
fn continuation_pinning(state: &mut VmState, payload: TaggedValue) -> TaggedValue {
    let stack = stack_pinning(payload);
    state.alloc_vm_continuation(full_head(), CaptureFrames::Copy(&stack))
}

/// A delimited continuation whose copy of the stack holds `payload`.
fn delimited_continuation_pinning(state: &mut VmState, payload: TaggedValue) -> TaggedValue {
    let stack = stack_pinning(payload);
    state.alloc_vm_delimited_continuation(delimited_head(), CaptureFrames::Copy(&stack))
}

fn collect(state: &VmState) {
    let mut heap = state.heap.borrow_mut();
    collect_for_tests(&mut heap, &[state]);
}

/// Collect, and answer the objects the collection found live, of every
/// kind.
fn live_after_collecting(state: &VmState) -> usize {
    collect(state);
    state.heap.borrow().stats().gc_live_objects
}

/// The objects live in `state` before a test allocates: its one frame
/// pushed (the frame's code is a descriptor object, loaded once), so that
/// what the test pins later changes a register and allocates nothing.
fn baseline(state: &mut VmState) -> usize {
    pin_in_register(state, TaggedValue::NULL);
    let before = live_after_collecting(state);
    assert_eq!(
        live_after_collecting(state),
        before,
        "a second collection of the same state finds what the first did"
    );
    before
}

/// The dynamic environment a delimited continuation carries is traced, not
/// just its registers.
///
/// A prompt tag, a prompt handler and an exception handler reachable from
/// **nothing else** but the continuation's extents, so the object's trace
/// is all that keeps them alive, and the failure mode of losing one is a
/// use-after-free.
///
/// The registers are deliberately empty. Pinning the same value through the
/// registers *and* the extents — the obvious way to write this — passes
/// with the extents' trace deleted, because the registers reach it anyway.
#[test]
fn a_carried_prompt_and_handler_are_traced() {
    let mut state = bare_state();
    let before = baseline(&mut state);
    let (tag, prompt_handler, exception_handler, prompt_stack, exception_handlers) = {
        let mut heap = state.heap.borrow_mut();
        let tag = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let prompt_handler = heap.alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);
        let exception_handler = heap.alloc_pair(TaggedValue::fixnum(3), TaggedValue::NULL);
        // The extents are heap vectors (#944), reached only through the
        // continuation's words as the values in them are.
        let prompt_stack = Extent::capture(
            &mut heap,
            &[PromptFrame {
                tag,
                stack_depth: Depth::BASE,
                handler: prompt_handler,
                dst: 0,
                dynamic_wind_depth: 0,
                exception_handler_depth: 0,
                handlers_below: 0,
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
    let head = VmDelimitedContinuation {
        prompt_stack,
        exception_handlers,
        ..delimited_head()
    };
    let cont_ref =
        state.alloc_vm_delimited_continuation(head, CaptureFrames::Copy(&FrameStack::default()));
    pin_in_register(&mut state, cont_ref);

    // The continuation, its two extents' vectors and the three pairs.
    assert_eq!(
        live_after_collecting(&state),
        before + 6,
        "nothing the continuation holds is freed"
    );
    let heap = state.heap.borrow();
    assert_eq!(heap.car(tag), TaggedValue::fixnum(1));
    assert_eq!(heap.car(prompt_handler), TaggedValue::fixnum(2));
    assert_eq!(heap.car(exception_handler), TaggedValue::fixnum(3));
}

/// An unreachable continuation is freed, and so is what only its words
/// held; a rooted one lives, and so does what it holds.
#[test]
fn a_dead_continuation_is_freed_and_a_live_one_kept() {
    let mut state = bare_state();
    let before = baseline(&mut state);

    let live_pin = state
        .heap
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
    let dead_pin = state
        .heap
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);

    let live_ref = continuation_pinning(&mut state, live_pin);
    let _dead_ref = continuation_pinning(&mut state, dead_pin);
    // Only the live one is rooted (register file); the dead one is dropped.
    pin_in_register(&mut state, live_ref);

    // The dead object is freed, and the pair only its words held: the live
    // continuation and its pair are all that is left.
    assert_eq!(live_after_collecting(&state), before + 2);
    assert!(state.full_continuation(live_ref).is_some());
    let heap = state.heap.borrow();
    assert_eq!(heap.car(live_pin), TaggedValue::fixnum(1));
}

/// A continuation reachable only through another's words lives: the
/// marker reaches it as it reaches a vector's element, in the same drain,
/// with no round of its own (the weak tables needed one per link).
#[test]
fn a_continuation_reachable_only_through_another_lives() {
    let mut state = bare_state();
    let before = baseline(&mut state);

    let inner_pin = state
        .heap
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(7), TaggedValue::NULL);
    let inner_ref = continuation_pinning(&mut state, inner_pin);
    let outer_ref = continuation_pinning(&mut state, inner_ref);
    pin_in_register(&mut state, outer_ref);

    // Both continuations and the pair.
    assert_eq!(live_after_collecting(&state), before + 3);
    assert!(state.full_continuation(inner_ref).is_some());
    let heap = state.heap.borrow();
    assert_eq!(heap.car(inner_pin), TaggedValue::fixnum(7));
}

/// A chain of captures where each holds the one before — the ctak shape.
/// With the head dropped, the whole chain goes in ONE collection, not one
/// link per collection.
#[test]
fn a_dead_chain_is_freed_in_one_collection() {
    let mut state = bare_state();
    let before = baseline(&mut state);

    let mut prev = TaggedValue::NULL;
    for _ in 0..10 {
        prev = continuation_pinning(&mut state, prev);
    }
    // Rooted, the chain is counted whole; so its going is no vacuous pass.
    pin_in_register(&mut state, prev);
    assert_eq!(live_after_collecting(&state), before + 10);

    pin_in_register(&mut state, TaggedValue::NULL);
    assert_eq!(live_after_collecting(&state), before);
}

/// The same for delimited continuations.
#[test]
fn a_dead_delimited_continuation_is_freed_too() {
    let mut state = bare_state();
    let before = baseline(&mut state);

    let live_pin = state
        .heap
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(3), TaggedValue::NULL);
    let dead_pin = state
        .heap
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(4), TaggedValue::NULL);

    let live_ref = delimited_continuation_pinning(&mut state, live_pin);
    let _dead_ref = delimited_continuation_pinning(&mut state, dead_pin);
    pin_in_register(&mut state, live_ref);

    assert_eq!(live_after_collecting(&state), before + 2);
    assert!(state.delimited_continuation(live_ref).is_some());
    let heap = state.heap.borrow();
    assert_eq!(heap.car(live_pin), TaggedValue::fixnum(3));
}

/// A rooted full continuation whose words hold a delimited one, which
/// holds a pair: both kinds are reached as edges, in either direction.
#[test]
fn full_and_delimited_continuations_reach_each_other() {
    let mut state = bare_state();
    let before = baseline(&mut state);

    let pin = state
        .heap
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(9), TaggedValue::NULL);
    let delim_ref = delimited_continuation_pinning(&mut state, pin);
    let full_ref = continuation_pinning(&mut state, delim_ref);
    let outer_ref = delimited_continuation_pinning(&mut state, full_ref);
    pin_in_register(&mut state, outer_ref);

    // The three continuations and the pair.
    assert_eq!(live_after_collecting(&state), before + 4);
    assert!(state.full_continuation(full_ref).is_some());
    assert!(state.delimited_continuation(delim_ref).is_some());
    let heap = state.heap.borrow();
    assert_eq!(heap.car(pin), TaggedValue::fixnum(9));
}

/// The §9.5 blowup in miniature: repeated capture-and-drop cycles with
/// periodic collections leave nothing live, and commit no more after the
/// tenth round than after the fourth, by when a check build's quarantine,
/// which keeps what a major freed for two more, holds all it will (the
/// continuations are in the collector's blocks since 5d.6, #1056).
#[test]
fn capture_churn_stays_bounded() {
    let mut state = bare_state();
    let before = baseline(&mut state);

    let mut settled = None;
    for round in 1..=10 {
        for i in 0..100 {
            let pin = state
                .heap
                .borrow_mut()
                .alloc_pair(TaggedValue::fixnum(i), TaggedValue::NULL);
            let _ = continuation_pinning(&mut state, pin);
        }
        // Every round's continuations and their pins were reclaimed.
        assert_eq!(live_after_collecting(&state), before, "round {round}");
        let committed = state.heap.borrow().committed_bytes();
        if round < 4 {
            continue;
        }
        let settled = *settled.get_or_insert(committed);
        assert!(
            committed <= settled,
            "round {round} committed {committed} bytes, the fourth {settled}"
        );
    }
}

/// A continuation's words are charged as heap bytes where it is made, and
/// counted live with it by the marker (D6 on #782): L holds a rooted one's
/// words and not a dead one's, which the sweep reclaims.
#[test]
fn a_continuations_words_count_in_l_while_it_lives() {
    let mut state = bare_state();
    // A stack of 2,000 registers, all holding fixnums.
    let mut code = super::tests::code();
    code.num_regs = 2_000;
    let code = Rc::new(code);
    let stack = FrameStack::holding(
        crate::types::CodeRef::hand_built(TaggedValue::fixnum(0), &code),
        CallFrame::NO_CLOSURE,
        &[TaggedValue::fixnum(1); 2_000],
    );
    let words = |state: &VmState, cont| {
        let heap = state.heap.borrow();
        heap.vm_continuation_words(cont).unwrap().len() * 8
    };
    collect(&state);
    let base = state.heap.borrow().live_bytes();
    let live = state.alloc_vm_continuation(full_head(), CaptureFrames::Copy(&stack));
    let dead = state.alloc_vm_continuation(full_head(), CaptureFrames::Copy(&stack));
    let bytes = words(&state, live);
    assert!(bytes > 2_000 * 8);
    assert_eq!(words(&state, dead), bytes);
    pin_in_register(&mut state, live);
    let reclaimed = state.heap.borrow().bytes_reclaimed();

    collect(&state);

    let heap = state.heap.borrow();
    let held = heap.live_bytes() - base;
    assert!(
        (bytes..2 * bytes).contains(&held),
        "L holds the live one's {bytes} bytes and not the dead one's: {held}"
    );
    assert!(heap.bytes_reclaimed() - reclaimed >= bytes as u64);
}
