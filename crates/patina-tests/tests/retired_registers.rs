//! A liveness map that calls a live register dead panics where the register
//! is read, in a check build (#625).
//!
//! At a collection, as it traces the frames, and at a continuation capture,
//! in the copy, the VM retires every register its per-pc liveness map calls
//! dead (#423, #906). Retirement wrote
//! `UNSPECIFIED`, a legal value, so a wrong map turned a live value into a
//! plausible one: the program failed later, at an unrelated instruction, or
//! not at all. In a check build retirement writes `DEAD_SLOT` instead, and
//! the VM panics where one is read: in the dispatch loop's `Running::get`, which
//! an instruction's operands go through, a call's arguments among them, or
//! `VmState::reg_at` outside the loop, and where the arguments of a rest list
//! are read (`rest_list`).
//!
//! The controls make the maps wrong on purpose, with patina-vm's test-only
//! switch (`test_support::DropHighestLive`): while it is alive, retirement
//! drops the highest live register from every map. Each control asks for a
//! collection with `(gc)` at a point chosen so that the first read of a
//! dropped register is at the site it names, and expects that site's panic.
//! The same programs answer correctly without the switch
//! (`the_programs_answer_without_the_switch`).
//!
//! `(gc)` collects at its call in every mode (#639), with its caller
//! suspended at the call's return pc, so the controls do not depend on the
//! collector's mode as long as it is the default; under `PATINA_GC_STRESS`
//! or `PATINA_GC_ZEAL`, a collection at an earlier pc may drop a register
//! that is read first somewhere else. The register `(gc)`'s value goes to is
//! written after the collection, when the primitive is done, so a control
//! drops another: the argument controls put `(gc)` inside the last argument,
//! whose value is a constant loaded after it, and the switch drops the
//! argument before it.
//!
//! Five more controls, of the same check from the other side: a push fills
//! every register of its window that no argument or operand writes with
//! `DEAD_SLOT` in a check build (#714, `PRD/GC_PRD.md` §11.1, invariant 1),
//! the reused windows of a tail call, a self tail call and a stub's next
//! round included, so a register the activation never wrote panics where it
//! is read rather than answering what the window's earlier occupant left.
//! Correct code reads no such register, so patina-vm runs hand-assembled
//! code that does, on a machine of its own
//! (`test_support::read_an_unwritten_register`), and no switch is involved.
//! A plain release build fills a stub's next round and not the window of a
//! call or a tail call (the owner's rulings: #714's Q-4d3-1, 2026-11-26, and
//! D5 (c) of `PRD/JIT_PRD.md`, 2026-12-27), which
//! [`a_plain_release_build_fills_a_stub_s_window_and_not_a_call_s`]
//! pins; CI runs this file in that build too, beside `ephemerons.rs`,
//! whose tail-call tests hold what such a window keeps across a collection.
//!
//! One more control, of another check: a frame at a pc its code has no map
//! for panics where a collection's walk of the frames meets it (#905,
//! [`a_check_build_refuses_a_frame_at_an_unmapped_pc`]).
//!
//! They run in every check build: every debug `cargo test`, and a release one
//! with this crate's `gc-check` feature, which the release GC lane enables.
//! A build without the checks reports them ignored. In such a build the
//! switch still drops the register, which then reads as `UNSPECIFIED`: the
//! operand control's `car` raises a type error, and the argument controls
//! quietly answer with an unspecified value in the list.

mod common;

use common::vm_interpreter;
use patina_core::TaggedValue;
use patina_interpreter::Interpreter;
use patina_vm::VmBackend;
use patina_vm::test_support::{DropHighestLive, Reuse, read_an_unwritten_register};

/// The first argument of `car`, retired by the collection `(gc)` asks for:
/// at the safe point after the call, the map holds only `x`, which the switch
/// drops, and `car` reads it next.
const OPERAND: &str = "(define (first-of x) (gc) (car x)) (first-of (cons 1 2))";

/// A variadic call's rest argument. The arguments are evaluated into fresh
/// registers in order, and `(gc)`'s own value is dropped as soon as it
/// returns, so the copy of `a` before it is the highest live register when
/// the collection runs, at the call's return pc: the copy that conses the
/// rest list reads it.
const VARIADIC_REST: &str = "(define (gather . xs) xs) \
     (define (call-it a) (gather a (begin (gc) 2)) a) \
     (call-it 1)";

/// A variadic call's fixed argument: the same, with the copy of `a` as the
/// one fixed parameter's value.
const VARIADIC_FIXED: &str = "(define (gather first . rest) first) \
     (define (call-it a) (gather a (begin (gc) 2)) a) \
     (call-it 1)";

/// A fixed-arity call's argument.
const FIXED: &str = "(define (pair-up a b) (cons a b)) \
     (define (call-it a) (pair-up a (begin (gc) 2)) a) \
     (call-it 1)";

fn interpreter() -> Interpreter<VmBackend> {
    let interp = vm_interpreter();
    interp
        .eval_program("(import (scheme base) (patina debug))")
        .expect("import");
    interp
}

/// Run `program` with every liveness map one register short.
fn run_with_wrong_maps(program: &str) {
    let interp = interpreter();
    let _wrong = DropHighestLive::new();
    let _ = interp.eval_program(program);
}

/// A control: a test that must panic with `$expected` in a check build.
macro_rules! control {
    ($name:ident, $expected:literal, $program:expr) => {
        #[test]
        #[cfg_attr(
            not(any(debug_assertions, feature = "gc-check")),
            ignore = "needs a check build"
        )]
        #[should_panic(expected = $expected)]
        fn $name() {
            run_with_wrong_maps($program);
        }
    };
}

control!(
    a_retired_operand_panics_at_reg_at,
    "read of a retired register as an instruction's operand",
    OPERAND
);
control!(
    a_retired_rest_argument_panics_at_the_argument_copy,
    "read of a retired register as a call's argument",
    VARIADIC_REST
);
control!(
    a_retired_fixed_argument_of_a_variadic_call_panics_at_the_argument_copy,
    "read of a retired register as an instruction's operand: r4 at pc 4",
    VARIADIC_FIXED
);
control!(
    a_retired_argument_of_a_fixed_arity_call_panics_at_the_argument_copy,
    "read of a retired register as an instruction's operand: r4 at pc 4",
    FIXED
);

/// A control of the fill: a test that must panic, in a check build, with
/// `$expected`, at the read of the register `$expected` names, which the
/// activation that `$reuse`'s push gave a window never wrote (#714).
macro_rules! unwritten_control {
    ($name:ident, $reuse:expr, $expected:literal) => {
        #[test]
        #[cfg_attr(
            not(any(debug_assertions, feature = "gc-check")),
            ignore = "needs a check build"
        )]
        #[should_panic(expected = $expected)]
        fn $name() {
            read_an_unwritten_register($reuse);
        }
    };
}

unwritten_control!(
    an_unwritten_register_after_a_call_panics_at_reg_at,
    Reuse::Call,
    "read of a retired register as an instruction's operand: r2"
);
unwritten_control!(
    an_unwritten_register_after_a_collection_and_a_call_panics_at_reg_at,
    Reuse::CallAfterACollection,
    "read of a retired register as an instruction's operand: r2"
);
unwritten_control!(
    an_unwritten_register_after_a_tail_call_panics_at_reg_at,
    Reuse::TailCall,
    "read of a retired register as an instruction's operand: r2"
);
unwritten_control!(
    an_unwritten_register_after_a_self_tail_call_panics_at_reg_at,
    Reuse::SelfTailCall,
    "read of a retired register as an instruction's operand: r2"
);
unwritten_control!(
    an_unwritten_register_after_a_stub_restart_panics_at_reg_at,
    Reuse::StubRestart,
    "read of a retired register as an instruction's operand: r1"
);

/// What a plain release build reads in each of those registers (the owner's
/// rulings: #714's Q-4d3-1, option (b), and D5 (c) of `PRD/JIT_PRD.md`). A
/// stub's next round is filled in every build, so it reads the fill, `NULL`.
/// The windows of a call, a tail call and a self tail call are filled in a
/// check build only, so they read the 99 the window's earlier occupant wrote:
/// correct code reads no register it has not written, which the five controls
/// above hold every check build to, and the next collection or capture clears
/// the register (`ephemerons.rs`'s `a_tail_call_retires_the_previous_
/// register_window` and `a_self_tail_call_retires_its_argument_copies`). After
/// a collection a call finds zero there: each one clears the stack past its
/// top, and without that the word could name an object it freed. A change to
/// any answer is a change to those rulings.
///
/// Compiled out of a check build, where the reads panic, rather than
/// ignored, so that `--include-ignored` in CI's controls step runs only
/// controls.
#[test]
#[cfg(not(any(debug_assertions, feature = "gc-check")))]
fn a_plain_release_build_fills_a_stub_s_window_and_not_a_call_s() {
    let stale = TaggedValue::fixnum(99);
    for (reuse, expected) in [
        (Reuse::Call, stale),
        (Reuse::CallAfterACollection, TaggedValue::fixnum(0)),
        (Reuse::TailCall, stale),
        (Reuse::SelfTailCall, stale),
        (Reuse::StubRestart, TaggedValue::NULL),
    ] {
        assert_eq!(read_an_unwritten_register(reuse), expected, "{reuse:?}");
    }
}

/// A frame at a pc its code has no register map for (#905): its map index
/// marks every pc no frame of the code can be suspended at `0xFFFF`, so a
/// frame found at one means the compiler missed a suspension point, and a
/// check build refuses it where a collection traces its registers, rather
/// than guessing which are live. patina-vm builds such a frame by hand on a
/// machine of its own and collects (`test_support::
/// collect_with_a_frame_at_an_unmapped_pc`), so no switch is involved.
#[test]
#[cfg_attr(
    not(any(debug_assertions, feature = "gc-check")),
    ignore = "needs a check build"
)]
#[should_panic(expected = "which has no register map")]
fn a_check_build_refuses_a_frame_at_an_unmapped_pc() {
    patina_vm::test_support::collect_with_a_frame_at_an_unmapped_pc();
}

/// A plain release build keeps every register of that frame, although the
/// code's one map calls them all dead. Compiled out of a check build, where
/// the frame panics, rather than ignored, so that `--include-ignored` in
/// CI's controls step runs only controls.
#[test]
#[cfg(not(any(debug_assertions, feature = "gc-check")))]
fn a_plain_release_build_keeps_every_register_of_a_frame_at_an_unmapped_pc() {
    assert!(patina_vm::test_support::collect_with_a_frame_at_an_unmapped_pc());
}

/// What the controls see is the switch, not the programs: without it each
/// one collects where its control does and answers correctly.
#[test]
fn the_programs_answer_without_the_switch() {
    let interp = interpreter();
    let car = interp.eval_program(OPERAND).expect("operand program");
    assert_eq!(interp.raw_value(&car), TaggedValue::fixnum(1));
    for program in [VARIADIC_REST, VARIADIC_FIXED, FIXED] {
        let value = interp.eval_program(program).expect(program);
        assert_eq!(
            interp.raw_value(&value),
            TaggedValue::fixnum(1),
            "{program}"
        );
    }
}
