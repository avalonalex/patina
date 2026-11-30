//! What a capture charges the collection trigger, to the byte (#941):
//! ruling 5 on #782 (2026-11-28) gates the capture probes' charged bytes per
//! operation as never above the basis and identical run to run, with this
//! test pinning the formula with no tolerance.
//!
//! Today a capture is a snapshot in an `Rc` in a side table, behind a heap
//! ref object charged its slot and the snapshot's `payload_bytes` (#606):
//! the `Rc`'s counts, the snapshot's struct, the stack's words and one
//! `FrameCode` for each run of code, and each extent record it copied. A
//! wind record's handler slice is shared with the live stack and is not
//! counted. Each count below is taken from the frames and records the test
//! made, not from the snapshot, so a capture that copies more than it
//! holds, or holds slack, fails.
//!
//! 4e.5 replaces the snapshot with one heap object (decision 18, ruled
//! 2026-11-28), and these tests with the ruled formula: `OBJECT_SLOT_BYTES`
//! plus 8 bytes for each word copied, plus the charge of its extent objects,
//! which is zero for the shared empty extent.

use super::VmState;
use crate::runtime::control::capture_delimited;
use crate::types::{
    CallFrame, CodeObject, DynamicWindRecord, ExceptionHandler, FrameCode, PromptFrame,
    VmContinuation, VmDelimitedContinuation,
};
use patina_core::heap::OBJECT_SLOT_BYTES;
use patina_core::tagged_value::TaggedValue;
use std::mem::size_of;
use std::rc::Rc;

/// The words in a frame's header (`frame_stack.rs`), restated so that a
/// change to it shows here.
const HEADER_WORDS: usize = 5;

/// A loaded code object of `num_regs` registers.
fn loaded(state: &mut VmState, num_regs: u16) -> Rc<CodeObject> {
    let mut code = super::tests::code();
    code.num_regs = num_regs;
    let id = super::tests::load_in_globals(state, code, Vec::new()).id();
    state.code_object(id).unwrap()
}

/// Push `frames` of `code`: the words they add to the stack.
fn push(state: &mut VmState, code: &Rc<CodeObject>, frames: usize) -> usize {
    for _ in 0..frames {
        state
            .execution
            .push_frame(Rc::clone(code), CallFrame::NO_CLOSURE, 0)
            .unwrap();
    }
    frames * (HEADER_WORDS + code.num_regs as usize)
}

/// What allocating `capture`'s handle charged.
fn charged(state: &mut VmState, capture: impl FnOnce(&mut VmState) -> TaggedValue) -> usize {
    let before = state.heap.borrow().bytes_allocated();
    capture(state);
    (state.heap.borrow().bytes_allocated() - before) as usize
}

/// A wind record whose handler slice holds three handlers: shared with
/// the live stack, so no capture counts them.
fn wind() -> DynamicWindRecord {
    let handler = ExceptionHandler {
        handler: TaggedValue::FALSE,
        stack_depth: crate::types::Depth::BASE,
    };
    DynamicWindRecord {
        id: 0,
        before: TaggedValue::FALSE,
        after: TaggedValue::FALSE,
        handlers: Rc::from(vec![handler.clone(), handler.clone(), handler]),
    }
}

/// A full capture at depth 101, frames of two codes in two runs, with no
/// extent: the slot, the snapshot, the words, the two runs.
#[test]
fn a_full_capture_charges_its_slot_its_snapshot_its_words_and_its_runs() {
    let mut state = VmState::on_a_fresh_heap();
    let deep = loaded(&mut state, 3);
    let top = loaded(&mut state, 4);
    let words = push(&mut state, &deep, 100) + push(&mut state, &top, 1);
    let runs = 2;
    let bytes = charged(&mut state, |state| {
        let snapshot = state
            .execution
            .capture_full(2, Rc::from(Vec::new()), false);
        state.alloc_vm_continuation(snapshot)
    });
    assert_eq!(
        bytes,
        OBJECT_SLOT_BYTES
            + 2 * size_of::<Rc<()>>()
            + size_of::<VmContinuation>()
            + words * 8
            + runs * size_of::<FrameCode>(),
        "a full capture of {words} words in {runs} runs"
    );
}

/// The same capture under a wind, a prompt and two handlers: each record
/// copied once more, and the re-entry boundaries' ids, but not the wind's
/// handler slice, which the snapshot shares.
#[test]
fn a_full_capture_under_extents_charges_each_record_it_copies() {
    let mut state = VmState::on_a_fresh_heap();
    let deep = loaded(&mut state, 3);
    let words = push(&mut state, &deep, 50);
    state.execution.push_wind(wind());
    state
        .execution
        .push_prompt(TaggedValue::FALSE, TaggedValue::FALSE, 0);
    state.execution.push_handler(TaggedValue::FALSE);
    state.execution.push_handler(TaggedValue::FALSE);
    let reentry: Rc<[u64]> = Rc::from(vec![7, 8, 9]);
    let bytes = charged(&mut state, |state| {
        let snapshot = state
            .execution
            .capture_full(2, Rc::clone(&reentry), false);
        state.alloc_vm_continuation(snapshot)
    });
    assert_eq!(
        bytes,
        OBJECT_SLOT_BYTES
            + 2 * size_of::<Rc<()>>()
            + size_of::<VmContinuation>()
            + words * 8
            + size_of::<FrameCode>()
            + size_of::<DynamicWindRecord>()
            + size_of::<PromptFrame>()
            + 2 * size_of::<ExceptionHandler>()
            + 3 * size_of::<u64>(),
        "a full capture of {words} words under one wind, one prompt and two handlers"
    );
}

/// A delimited capture holds only what is above its prompt: the 20 frames
/// pushed after it, as one run, and the handler installed after it, not the
/// one before it nor the frames below.
#[test]
fn a_delimited_capture_charges_only_what_is_above_its_prompt() {
    let mut state = VmState::on_a_fresh_heap();
    let deep = loaded(&mut state, 3);
    push(&mut state, &deep, 30);
    state.execution.push_handler(TaggedValue::FALSE);
    let prompt = state
        .execution
        .push_prompt(TaggedValue::FALSE, TaggedValue::FALSE, 0);
    let inner = loaded(&mut state, 2);
    let words = push(&mut state, &inner, 20);
    state.execution.push_handler(TaggedValue::FALSE);
    let bytes = charged(&mut state, |state| {
        let captured = capture_delimited(state, prompt, 1);
        state.alloc_vm_delimited_continuation(captured)
    });
    assert_eq!(
        bytes,
        OBJECT_SLOT_BYTES
            + 2 * size_of::<Rc<()>>()
            + size_of::<VmDelimitedContinuation>()
            + words * 8
            + size_of::<FrameCode>()
            + size_of::<ExceptionHandler>(),
        "a delimited capture of the {words} words above its prompt and one handler"
    );
}

/// Two captures of one stack charge the same: nothing in the charge
/// depends on what was allocated before (ruling 5's "identical run to
/// run", at the unit's scale).
#[test]
fn two_captures_of_one_stack_charge_the_same() {
    let mut state = VmState::on_a_fresh_heap();
    let deep = loaded(&mut state, 3);
    push(&mut state, &deep, 64);
    let capture = |state: &mut VmState| {
        let snapshot = state
            .execution
            .capture_full(2, Rc::from(Vec::new()), false);
        state.alloc_vm_continuation(snapshot)
    };
    let first = charged(&mut state, capture);
    let second = charged(&mut state, capture);
    assert_eq!(first, second);
}
