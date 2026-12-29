//! What a capture charges the collection trigger, to the byte (#941):
//! ruling 5 on #782 (2026-11-28) gates the capture probes' charged bytes per
//! operation as never above the basis and identical run to run, with this
//! test pinning the formula with no tolerance.
//!
//! Since 4e.5 (#945) a capture is one heap object (decision 18, ruled
//! 2026-11-28), and since 5d.6 (#1056) one in the collector's blocks, charged
//! its layout's bytes: a header, 8 bytes for each word of its payload — its
//! head's words (`FULL_HEAD_WORDS`, `DELIMITED_HEAD_WORDS`), a full one's
//! re-entry boundary ids, and the words of the stack it copied — rounded up to a
//! granule of 16. Until
//! 5d.6 it was charged the object arena's slot, 24 bytes by then, in place of
//! the header and the rounding, so no capture is charged more than it was.
//! Beside it is the charge of its extent objects, which is zero for the
//! shared empty extent. Each extent it keeps is a heap vector
//! (#944), charged as a vector is (`vector_bytes`: a header and 8 bytes a
//! word, to a granule, since 5d.2, #1056),
//! and so is each link of a delimited capture's handlers, which it makes again
//! (#922). A full one's handlers are the live chain itself, and are not
//! counted. Each count below is taken from the frames and records the
//! test made, not from the continuation, so a capture that copies more than
//! it holds, or holds slack, fails.
//!
//! Until 4e.5 a capture was a snapshot in an `Rc` in a side table, behind a
//! heap ref object charged its slot and the snapshot's `payload_bytes`
//! (#606): the `Rc`'s two counts, the snapshot's struct (104 bytes, either
//! kind), the stack's words and the re-entry boundaries' ids. The head's 64
//! bytes replace the counts and the struct: 56 bytes less a capture of
//! either kind, at the same words.

use super::{Boundary, VmState};
use crate::runtime::control::capture_delimited;
use crate::types::continuation::{DELIMITED_HEAD_WORDS, FULL_HEAD_WORDS};
use crate::types::{CallFrame, CodeRef, Depth, DynamicWindRecord, ExtentEntry, PromptFrame};
use patina_core::heap::{vector_bytes, vm_continuation_bytes};
use patina_core::tagged_value::TaggedValue;

/// The words in a frame's header (`frame_stack.rs`), restated so that a
/// change to it shows here.
const HEADER_WORDS: usize = 5;

/// A loaded code object of `num_regs` registers.
fn loaded(state: &mut VmState, num_regs: u16) -> CodeRef {
    let mut code = super::tests::code();
    code.num_regs = num_regs;
    super::tests::load_ref(state, code)
}

/// Push `frames` of `code`: the words they add to the stack.
fn push(state: &mut VmState, code: &CodeRef, frames: usize) -> usize {
    for _ in 0..frames {
        state
            .execution
            .push_frame(*code, CallFrame::NO_CLOSURE, 0)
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

/// Install a handler, as `with-exception-handler` does under its stub's frame.
fn install(state: &mut VmState) {
    let heap = state.heap.clone();
    (state.execution).install_handler(&heap.borrow(), TaggedValue::FALSE);
}

/// What `n` links of a handler chain are charged: four words each.
fn link_bytes(n: usize) -> usize {
    n * vector_bytes(4)
}

/// What an extent of `n` records of `T` is charged: its vector's header
/// and its words (#944).
fn extent_bytes<T: ExtentEntry>(n: usize) -> usize {
    vector_bytes(n * T::WORDS)
}

/// The heads of the two kinds of continuation, in words (`types::continuation`),
/// restated so that a change to one shows here.
const FULL_HEAD: usize = 8;
const DELIMITED_HEAD: usize = 5;

/// What a continuation of `words` words after a head of `head` is charged: §6's
/// `8 + 8n`, to a granule, restated so that a change to the layout shows
/// here.
fn continuation_bytes(head: usize, words: usize) -> usize {
    let bytes = (8 + 8 * (head + words)).next_multiple_of(16);
    assert_eq!(bytes, vm_continuation_bytes(head + words));
    bytes
}

/// A full capture of the live state, as `call/cc` makes one, inside the
/// re-entry boundaries `reentry`.
fn capture_full(state: &mut VmState, reentry: &[u64]) -> TaggedValue {
    state.reentry = (reentry.iter())
        .map(|&id| Boundary {
            id,
            outside: Depth::BASE,
        })
        .collect();
    state.capture_full(2)
}

/// A full capture at depth 101, frames of two codes, with no extent: the
/// header, the head, the words.
#[test]
fn a_full_capture_charges_its_header_its_head_and_its_words() {
    assert_eq!(FULL_HEAD_WORDS, FULL_HEAD);
    let mut state = VmState::on_a_fresh_heap();
    let deep = loaded(&mut state, 3);
    let top = loaded(&mut state, 4);
    let words = push(&mut state, &deep, 100) + push(&mut state, &top, 1);
    let bytes = charged(&mut state, |state| capture_full(state, &[]));
    assert_eq!(
        bytes,
        continuation_bytes(FULL_HEAD, words),
        "a full capture of {words} words, its empty extents no vectors"
    );
}

/// The same capture under a wind, a prompt and two handlers: each extent a
/// vector of its records' words, and the re-entry boundaries' ids, but not
/// the handlers, whose chain the snapshot shares.
#[test]
fn a_full_capture_under_extents_charges_each_record_it_copies() {
    let mut state = VmState::on_a_fresh_heap();
    let deep = loaded(&mut state, 3);
    let words = push(&mut state, &deep, 50);
    install(&mut state);
    let (handlers, no) = (state.execution.handlers(), TaggedValue::FALSE);
    (state.execution).push_wind(DynamicWindRecord::new(no, no, handlers, 0));
    state
        .execution
        .push_prompt(TaggedValue::FALSE, TaggedValue::FALSE, 0);
    install(&mut state);
    let bytes = charged(&mut state, |state| capture_full(state, &[7, 8, 9]));
    assert_eq!(
        bytes,
        continuation_bytes(FULL_HEAD, words + 3)
            + extent_bytes::<DynamicWindRecord>(1)
            + extent_bytes::<PromptFrame>(1),
        "a full capture of {words} words under one wind, one prompt and two handlers"
    );
}

/// A delimited capture holds only what is above its prompt: the 20 frames
/// pushed after it and the handler installed after it, not the
/// one before it nor the frames below.
#[test]
fn a_delimited_capture_charges_only_what_is_above_its_prompt() {
    assert_eq!(DELIMITED_HEAD_WORDS, DELIMITED_HEAD);
    let mut state = VmState::on_a_fresh_heap();
    let deep = loaded(&mut state, 3);
    push(&mut state, &deep, 30);
    install(&mut state);
    let prompt = state
        .execution
        .push_prompt(TaggedValue::FALSE, TaggedValue::FALSE, 0);
    let inner = loaded(&mut state, 2);
    let words = push(&mut state, &inner, 20);
    install(&mut state);
    let bytes = charged(&mut state, |state| capture_delimited(state, prompt, 1));
    assert_eq!(
        bytes,
        continuation_bytes(DELIMITED_HEAD, words) + link_bytes(1),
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
    let capture = |state: &mut VmState| capture_full(state, &[]);
    let first = charged(&mut state, capture);
    let second = charged(&mut state, capture);
    assert_eq!(first, second);
}

/// A handler is charged where it is installed, and by nothing that holds the
/// chain afterwards: a wind record, a prompt, a full capture.
#[test]
fn a_handler_is_charged_once() {
    let mut state = VmState::on_a_fresh_heap();
    let deep = loaded(&mut state, 3);
    let words = push(&mut state, &deep, 2);
    let bytes = charged(&mut state, |state| {
        install(state);
        install(state);
        TaggedValue::NULL
    });
    assert_eq!(bytes, link_bytes(2));
    let bytes = charged(&mut state, |state| capture_full(state, &[]));
    assert_eq!(bytes, continuation_bytes(FULL_HEAD, words));
}
