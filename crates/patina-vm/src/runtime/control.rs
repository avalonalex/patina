//! VM procedure calls and control transfers.
//!
//! This is the runtime boundary for a tier using [`VmState`]'s explicit Scheme
//! frames and registers. It is a Rust interface inside the VM crate, not a
//! native calling convention. The bytecode dispatcher and its driver stay in
//! [`super::vm_state`]; callers enter here rather than maintaining another
//! callable-type probe set or another wind/handler traversal. The compiler
//! reads only [`VM_INTERCEPTED_PRIMITIVES`]. Internal stub builders and probes
//! stay private; runtime-visible functions and resume operands serve the loop.
//!
//! # Entry and rooting contract
//!
//! - An executing caller has a live top frame, valid register windows, and a
//!   `pc` pointing *after* its call instruction. `dst`/`return_reg` are relative
//!   to that caller unless a function says otherwise. Tail calls require a
//!   caller below the departing frame; top-level expressions are not tail
//!   calls. `exit_depth` belongs to the driver, sampled before a nested call.
//! - Scheme frames and locals stay in `VmState`, not solely on the native
//!   stack. Calls may allocate, grow register storage, replace frames, or run
//!   arbitrary Scheme through a callback. Do not retain a frame reference,
//!   register pointer, or heap borrow across such a call. Re-read the top
//!   frame/base and refresh cached code before using them in the driver.
//! - These helpers do not collect. Allocations request collection; the driver
//!   services it only at a safe point, or, for a primitive that asks for a
//!   collection at its call (`Step::Collect`), at the `CollectAtCall` of the
//!   stub frame they push, an instruction of its own (#639); a built-in's
//!   load at its call (`BuiltinStep::LoadLibrary`) runs at the stub frame's
//!   `LoadLibraryAtCall` (#947), which lends the dispatching loop's driver to
//!   the load's body loops (#948). Rust argument vectors and capture copies
//!   are not roots. Only the loop a driver entry runs holds the carrier's
//!   `GcDriver`, and the loops of a load that instruction lends it to; every
//!   other nested loop has none and runs under a `NoGcScope`, so it cannot
//!   collect while those temporaries live (#702). The lent loops start only
//!   at dispatch level, from the stub frame, with nothing held in Rust. A
//!   compiled driver must use the same driver/safe-point discipline and the
//!   existing `VmState` root provider, and publish all live Scheme
//!   values before servicing a safe point. Hold a holder's guard
//!   (`GcDeferGuard::holding`) for temporaries held across a call that can
//!   run Scheme.
//! - A continuation is a heap object (#945). Carry it in a rooted register
//!   across thunk execution, and read its words again after the thunk,
//!   rather than hold anything read out of them across the call.
//!   Stub code is installed in `code_store` before its frame is made runnable.
//!
//! # Calls and normal results
//!
//! | Entry | Normal result | State that can change |
//! |---|---|---|
//! | [`call_value`] | `Ok(())`: value in `dst` or frames scheduled | All five dynamic components; heap/code stores |
//! | [`call_any`] | `Some(v)`: immediate value; `None`: drive scheduled frames | Same as `call_value` |
//! | [`tail_call_value`] | `Some(v)`: driver returns; `None`: continue dispatch | Reuses/pops caller; may change all dynamic components |
//! | [`vm_raise_value`] | Schedules handler and resumable raise remainder | Pops a handler; pushes frame/registers; leaves winds/prompts alone |
//! | [`capture_delimited`] | The continuation's object; caller must root it before yielding | Reads live state; the hole is cleared only in the object's copy |
//! | [`step_wind_jump`] | Schedules a wind step or installs target | May replace all five components; caller must signal transfer |
//! | [`abort_to_prompt`] | No normal result: return its `VmError` | Builds/installs a landing or schedules travel, then parks transfer |
//! | [`invoke_delimited`] | Identity or scheduled resumed region | Appends relocated frames/registers/prompts/handlers; re-enters winds |
//!
//! The five dynamic components are frames, registers, winds, prompts, and
//! exception handlers. An error is not a transaction rollback: a helper may
//! have changed them before failing. The driver owns error routing/recovery.
//! `Some` in the call APIs above is normal completion, never permission to
//! treat an escape as a procedure result. Closure-only fast paths require a
//! verified code id and preserve the same arity/register rules as dispatch.
//!
//! # Escape protocol
//!
//! 1. A full jump schedules its next wind thunk or restores its target. Its
//!    caller uses [`park_escape`] to store the delivered value in
//!    `state.pending_escape` and returns `VmError::ContinuationEscape`.
//!    An abort additionally sets `pending_transfer` ([`park_transfer`]): its
//!    landing stub can have exactly the depth of an ordinary callback return.
//!    It does so at every step of its travel, not only in [`abort_to_prompt`]:
//!    a driver that resumes into one of its after thunks clears the flag, and
//!    the next step (`ResumeWindJump`) sets it again.
//! 2. Propagate the error immediately. Do not store a callback result, run a
//!    pending consumer, or truncate dynamic stacks belonging to the abandoned
//!    call. Ordinary Rust resource cleanup is still required. All synchronous
//!    callback boundaries use [`across_reentry`], including parameter setters,
//!    `apply_proc`, `eval`, and library loading. It distinguishes an escape
//!    from a local continuation invocation that really returns to the callback.
//! 3. The driver checks `pending_escape` **before** classifying an error.
//!    Primitive error conversion can wrap the sentinel in a `Runtime` error,
//!    so matching only the error variant loses the transfer. If the frame depth
//!    is at or below this driver's `exit_depth`, leave the value parked and
//!    propagate `LoopExit::Escaped` to the enclosing driver, after closing
//!    what the driver's callee opened where the callee itself returned so
//!    (#1200). Otherwise consume
//!    the parked value, clear `pending_transfer`, refresh code/frame state, and
//!    resume dispatch. Never route a parked escape to a Scheme error handler.
//!
//! Only the driver that owns the landing consumes it. Top-level `execute`
//! resets transfer state between runs; helpers must not clear it speculatively.
//! A compiled tier must participate in this protocol, not catch the sentinel
//! and continue the native computation that was abandoned.
//!
//! # Replacing versus extending the machine
//!
//! A full jump (including an abort landing) uses the shared wind-step
//! policy (`next_wind_step_by_id`, over the target's extent as heap
//! words): pop before running an exiting record's `after`; run an entering
//! record's `before` before pushing it. Those thunks use their record's saved
//! handlers; live prompts remain findable until arrival replaces the machine.
//! A composable invoke instead extends the live machine and returns to its
//! caller. Its entry thunks use the invoke site's handlers, then append the
//! captured region with all frame, wind, and handler depths relocated. It must
//! not be routed through the replacement traversal. A raise crosses no wind
//! extent: only a subsequent continuation jump performs unwinding.
//!
//! Work owed after a Scheme call must be representable in captured frames:
//! `wind_jump_stub` resumes replacement travel; `invoke_step_stub` resumes
//! extension; `value_wind_stub` completes ordinary dynamic-wind;
//! `value_cwv_stub` applies a value-form `call-with-values`' consumer;
//! `abort_handler_stub` tail-calls the landing's handler; `raise_step_stub`
//! reinstalls a continuable handler or raises a secondary exception;
//! `force_stub` settles a promise once its thunk has returned. Their
//! register layouts are shared with the existing `Resume*` instruction arms.
//! Native Rust stack frames are not captured; moving a call into this module
//! does not make a synchronous native callback replayable.
//!
//! The detailed dynamic-state matrix is in `docs/VM_RUNTIME.md` §5.6, and GC
//! safe-point/deferral rules in `docs/GC_DESIGN.md` §7. The executable guards
//! are `control_flow_matrix.rs`, `escape_from_primitive.rs`, and the Scheme
//! control suites (including their existing backend-specific expectations).

use super::execution_state::{ReturnFrame, push_abort_stub};
use super::vm_state::gc_roots::switches;
use super::vm_state::{
    CaptureFrames, EvalCallee, LoopDriver, VmState, eval_closure, lend_for_load, load_global_cold,
    poll_in_window, run_loop_until, vm_eval_expr, vm_load_library, would_lend,
};
use crate::error::VmError;
use crate::types::code_object::{Arity, CodeBody, CodeObject, CodeRef, RegisterMaps};
use crate::types::continuation::{
    ExceptionHandler, Extent, VmContinuation, VmDelimitedContinuation,
};
use crate::types::frame_stack::{Frames, HEADER_WORDS, WORD_BYTES};
use crate::types::instruction::{ControlForm, Instruction, PrimitiveFnId};
use crate::types::{CallFrame, CodeObjectId, Depth, FrameStack};
use patina_core::continuation::{WindStep, next_wind_step_by_id};
use patina_core::heap::{Heap, PromiseState, SharedHeap};
use patina_core::procedure::Procedure;
use patina_core::tagged_value::TaggedValue;
use patina_core::{AssertNoGc, AtCall, CollectKind, GC_CHECK, LinkIdx, LinkTable, Room, ValueSlot};
use patina_primitives::{TaggedBuiltinStep, TaggedCallArgs, TaggedStep};
use patina_runtime::HasDiagnostic;
use std::rc::Rc;
use std::sync::Arc;

/// Call a compiled closure whose code id was resolved by the dispatcher.
///
/// # State contract
///
/// Requires a live caller, a verified closure/code-id pair and a caller-relative
/// return register. On success appends one frame and its argument window; leaves
/// winds, prompts and handlers unchanged. Arity/code lookup errors precede the push.
fn call_closure_resolved(
    state: &mut VmState,
    closure_val: TaggedValue,
    code: CodeRef,
    args: &[TaggedValue],
    return_reg: u16,
) -> Result<(), VmError> {
    check_arity(code.arity, args.len())?;

    let arity = code.arity;
    let base = match state
        .execution
        .push_closure_frame(code, closure_val, return_reg)
    {
        Ok(base) => base,
        Err(refused) => return Err(state.no_stack_room(refused)),
    };
    store_args_in_window(state, base, arity, args);

    Ok(())
}

/// `call_closure_resolved` sourcing arguments directly from the caller's
/// registers — the `Call` instruction's closure fast path. The callee
/// window is freshly allocated above the caller's, so the copy cannot
/// overlap and no intermediate argument buffer of any kind is needed.
/// (Tail calls can't use this: they reuse the caller's window in place.)
///
/// # State contract
///
/// Requires the live caller base, valid argument registers and a verified
/// closure/code-id pair. Appends one frame/window on success, preserving all
/// three dynamic-context stacks; re-read frame/base before further dispatch.
pub(super) fn call_closure_from_regs(
    state: &mut VmState,
    closure_val: TaggedValue,
    code: CodeRef,
    caller_base: usize,
    arg_regs: &[u16],
    return_reg: u16,
) -> Result<(), VmError> {
    check_arity(code.arity, arg_regs.len())?;

    let arity = code.arity;
    let base = match state
        .execution
        .push_closure_frame(code, closure_val, return_reg)
    {
        Ok(base) => base,
        Err(refused) => return Err(state.no_stack_room(refused)),
    };
    if let Arity::Variadic(fixed) = &arity {
        let fixed = *fixed as usize;
        for (i, &r) in arg_regs.iter().take(fixed).enumerate() {
            let value = argument_reg(state, caller_base, r);
            state.execution.init_arg(base, i, value);
        }
        // Cons the rest list straight from the caller's registers — no
        // staging Vec. Variadic calls are hot in practice: `map` and every
        // rest-arg stdlib procedure land here per call.
        let rest = state.heap().borrow().list_from_iter(
            arg_regs[fixed..]
                .iter()
                .map(|&r| argument_reg(state, caller_base, r)),
        );
        state.execution.init_arg(base, fixed, rest);
    } else {
        for (i, &r) in arg_regs.iter().enumerate() {
            let value = argument_reg(state, caller_base, r);
            state.execution.init_arg(base, i, value);
        }
    }
    // The callee's entry: a poll site (§12, #700), with its frame complete
    // and still at pc 0, whose map lists the arguments.
    super::vm_state::poll(state)?;

    Ok(())
}

/// A caller's register, read for `call_closure_from_regs`' argument copy.
/// The copy does not go through `reg_at`, so it makes `reg_at`'s check of a
/// retired register itself (#625). The callee's frame is already pushed, so
/// the reading frame is the one below the top.
#[inline(always)]
fn argument_reg(state: &VmState, caller_base: usize, reg: u16) -> TaggedValue {
    let value = state.execution.registers().at(caller_base + reg as usize);
    if GC_CHECK && value == TaggedValue::DEAD_SLOT {
        state.read_of_a_retired_register(1, reg, "as a call's argument");
    }
    value
}

// ─────────────────────────────────────────────────────────────────────────────
// Helpers
// ─────────────────────────────────────────────────────────────────────────────

///
/// # State contract
///
/// Read-only type probe. Does not alter any VM stack or invoke Scheme.
fn resolve_closure(state: &VmState, val: TaggedValue) -> Result<CodeRef, VmError> {
    CodeRef::of_closure(&state.heap().borrow(), val).ok_or_else(|| VmError::TypeError {
        message: format!("expected a procedure, got {}", val.type_name()),
    })
}

/// Build `apply`'s argument list from a register window: every argument but
/// the last verbatim, then the last spread out of a proper list.
///
/// Shared by `Instruction::Apply`, `Instruction::TailApply` and the
/// `VmControlPrimitive::Apply` handler, which is what keeps the head-position
/// form and the value form accepting the same shapes.
///
/// # State contract
///
/// Requires the live caller base and a nonempty, valid register list.
/// Reads state and allocates a Rust argument vector; changes no VM stack.
pub(super) fn spread_apply_args(
    state: &VmState,
    base: usize,
    args: &[u16],
) -> Result<Vec<TaggedValue>, VmError> {
    let (&last, fixed) = args.split_last().expect("apply site has no arguments");
    let spread = spread_apply_tail(state, state.reg_at(base, last))?;
    // `(apply proc lst)` is the dominant shape and has no fixed prefix, so the
    // flattened list *is* the argument vector — returning it avoids allocating
    // a second one and memcpying into it.
    if fixed.is_empty() {
        return Ok(spread);
    }
    let mut arg_vals: Vec<TaggedValue> = Vec::with_capacity(fixed.len() + spread.len());
    arg_vals.extend(fixed.iter().map(|&r| state.reg_at(base, r)));
    arg_vals.extend(spread);
    Ok(arg_vals)
}

/// The call `(apply proc arg ... arg-list)` makes: `proc`, and the fixed
/// arguments with the final list spread onto the end.
///
/// A `proc` that is `apply` again is unwrapped here, in a loop, so the
/// procedure returned never is. Dispatching each level instead recursed in
/// Rust once per `apply` — through `call_value` off the head of the stack,
/// through `tail_call_value` in tail position — and a deep enough nesting
/// built as data, `(apply apply (list apply (list apply …)))`, overflowed the
/// native stack and aborted the process.
///
/// # State contract
///
/// Reads only the heap; returns detached arguments or an arity or
/// improper-list error. The caller keeps them protected as for
/// [`spread_apply_tail`].
fn apply_call(
    state: &VmState,
    args: &[TaggedValue],
) -> Result<(TaggedValue, Vec<TaggedValue>), VmError> {
    let (mut callee, mut call_args) = apply_call_once(state, args)?;
    while vm_control_primitive(state, callee) == Some(VmControlPrimitive::Apply) {
        (callee, call_args) = apply_call_once(state, &call_args)?;
    }
    Ok((callee, call_args))
}

/// One level of [`apply_call`].
///
/// # State contract
///
/// As [`apply_call`].
fn apply_call_once(
    state: &VmState,
    args: &[TaggedValue],
) -> Result<(TaggedValue, Vec<TaggedValue>), VmError> {
    if args.len() < 2 {
        return Err(VmError::ArityMismatch {
            expected: "at least 2".into(),
            got: args.len(),
        });
    }
    let fixed = &args[1..args.len() - 1];
    let spread = spread_apply_tail(state, *args.last().unwrap())?;
    // As in `spread_apply_args`: with no fixed prefix the flattened list *is*
    // the argument vector, and `(f proc lst)` is the dominant shape.
    if fixed.is_empty() {
        return Ok((args[0], spread));
    }
    let mut call_args: Vec<TaggedValue> = Vec::with_capacity(fixed.len() + spread.len());
    call_args.extend_from_slice(fixed);
    call_args.extend(spread);
    Ok((args[0], call_args))
}

/// `apply`'s final argument, flattened. Errors if it is not a proper list.
///
/// # State contract
///
/// Reads only the heap; returns detached arguments or an improper-list error.
/// The caller must keep these values protected by the entry rooting contract.
fn spread_apply_tail(state: &VmState, last: TaggedValue) -> Result<Vec<TaggedValue>, VmError> {
    state
        .heap()
        .borrow()
        .list_to_vec(last)
        .ok_or_else(|| VmError::Runtime {
            message: "apply: last argument is not a proper list".into(),
        })
}

/// Call any callable value from a site that has no instruction behind it.
/// Sites include: `call-with-values`' consumer (the non-tail instruction; the
/// tail one goes through [`tail_call_value`] since #420), a prompt body, an
/// exception-handler thunk,
/// `call/cc`'s procedure
/// argument, a jump's wind thunks ([`push_wind_step`]), a composable invoke's
/// re-entry thunks ([`push_invoke_step`] — a separate site with a different
/// handler-stack policy, not the same one), a higher-order primitive's
/// callback ([`run_apply_proc`]).
///
/// **[`call_value`] plus the one thing those callers need and the dispatch
/// loop's callers get for free: whether the callee is finished.** `Some(v)` is
/// a callee that delivered `v` here and now — a primitive, a parameter object,
/// `values`, an identity composable continuation — and there is nothing left to
/// run. `None` is a frame on the stack, which the loop that owns this call must
/// drive to its `Return`. A control transfer out is an `Err`, as everywhere.
///
/// The frame depth is what answers that question, and it can: no `Ok` path
/// through `call_value` shortens the stack, and every one that resumes or
/// pushes lengthens it. That is the whole of this function — it holds no probe
/// of its own, so a callee is callable here exactly when it is callable from a
/// `Call` instruction.
///
/// **A live frame is a precondition**, for the read below and for the
/// `return_into` inside `call_value` that it reads back. It holds because the only
/// dispatch loop whose `exit_depth` is 0 is [`super::vm_state::execute`]'s, and that loop's one
/// frame is never popped by a tail call: pass 3 marks top-level expressions as
/// **not** in tail position (`pass3_tail.rs`), so `tail_call_value_with_probe`
/// — whose control-primitive branch pops before dispatching, and which
/// `TailCallWithValues` goes through — always leaves a caller behind. Every
/// other loop exits at a depth of 1 or more.
///
/// `return_reg` may be [`CallFrame::NO_RETURN`], a call with no destination
/// (a higher-order primitive's callback, [`run_apply_proc`], #714): a frame
/// the call pushes writes no register when it returns, and the value of a callee that
/// answers here and now comes back through `return_into`'s no-destination
/// form rather than a register ([`answered`]).
///
/// It did hold its own until 2026-09-05, one probe short: primitive →
/// parameter → continuation → closure, with **no control primitive**, which is
/// claimed by name before any of those and so matched nothing and fell through
/// to a registry lookup that missed. `(call-with-values (lambda () (values +
/// '(1 2))) apply)` was `Undefined variable:
/// patina.internal.control/apply`, and every caller added since inherited it —
/// the prompt body most recently (issue #179). Issue #186, and the `exit_depth`
/// it named as the obstacle turned out to be a parameter nothing read; see
/// [`handle_control_primitive`].
///
/// # State contract
///
/// Requires a live caller and writable caller-relative return slot. On success
/// never shortens the frame stack: Some means immediate delivery, None means
/// frames remain to run. Can change all dynamic stacks; propagate Err before cleanup.
pub(super) fn call_any(
    state: &mut VmState,
    func_val: TaggedValue,
    args: &[TaggedValue],
    return_reg: u16,
) -> Result<Option<TaggedValue>, VmError> {
    let depth_before = state.execution.depth();
    call_value(state, func_val, args, return_reg)?;
    if state.execution.depth() != depth_before {
        return Ok(None);
    }
    Ok(Some(answered(state, return_reg)))
}

/// What a callee that answered here and now delivered to `return_reg` of the
/// top frame: the register, or for [`CallFrame::NO_RETURN`], which writes
/// none, the value `return_into` handed back (#714).
#[inline(always)]
fn answered(state: &VmState, return_reg: u16) -> TaggedValue {
    if return_reg == CallFrame::NO_RETURN {
        state.execution.take_answer()
    } else {
        state.reg(return_reg)
    }
}

/// Try to call a parameter object with no argument, which reads it. Returns
/// `Some(Ok(value))` if `func_val` is a parameter, `None` otherwise.
///
/// Setting one, `(p v)`, never reaches here: the call paths send it to
/// `%parameter-set!` first ([`parameter_set_call`]), whose converter is a
/// call the machine makes (#478). It ran the converter from Rust here, on a
/// nested loop behind a re-entry boundary (`call_any_sync`, gone with it).
///
/// # State contract
///
/// Reads the parameter; changes no state.
fn try_call_parameter(
    state: &mut VmState,
    func_val: TaggedValue,
    args: &[TaggedValue],
) -> Option<Result<TaggedValue, VmError>> {
    let (current, _converter) = state.heap().borrow().parameter_parts(func_val)?;
    if !args.is_empty() {
        return Some(Err(VmError::ArityMismatch {
            expected: "0 or 1".into(),
            got: args.len(),
        }));
    }
    Some(Ok(current))
}

/// Outlined error constructor — `#[cold]` keeps the formatting machinery
/// out of the call paths that inline `check_arity`.
#[cold]
#[inline(never)]
fn arity_error(arity: Arity, n: usize) -> VmError {
    VmError::ArityMismatch {
        expected: match arity {
            Arity::Fixed(k) => format!("{}", k),
            Arity::Variadic(k) => format!("at least {}", k),
        },
        got: n,
    }
}

#[inline(always)]
fn check_arity(arity: Arity, n: usize) -> Result<(), VmError> {
    if arity.accepts(n) {
        Ok(())
    } else {
        Err(arity_error(arity, n))
    }
}

/// Fill the register window at `base` with a call's arguments per `arity`:
/// fixed args into `r0..`, a variadic rest collected into a list after them.
/// The caller has already checked arity.
///
/// # State contract
///
/// Requires an allocated destination window and already checked arity.
/// Writes argument/rest slots and may allocate a rest list; changes no stacks.
fn store_args_in_window(state: &mut VmState, base: usize, arity: Arity, arg_vals: &[TaggedValue]) {
    // The arguments were read out of registers, or out of a list, before
    // they got here. A retired register's fill among them came by a path
    // that skipped the check of `reg_at` (#625).
    if GC_CHECK && let Some(i) = arg_vals.iter().position(|&v| v == TaggedValue::DEAD_SLOT) {
        retired_register_as_argument(i);
    }
    if let Arity::Variadic(fixed) = arity {
        let fixed = fixed as usize;
        state.execution.init_args(base, fixed, arg_vals);
        let rest = state
            .heap()
            .borrow()
            .list_from_iter(arg_vals[fixed..].iter().copied());
        state.execution.init_arg(base, fixed, rest);
    } else {
        state.execution.init_args(base, arg_vals.len(), arg_vals);
    }
}

#[cold]
#[inline(never)]
fn retired_register_as_argument(index: usize) -> ! {
    panic!(
        "a retired register reached a call as its argument {index}: it was \
         read out of a register a liveness map said was dead, or one its \
         activation never wrote, by a path that does not check (#625, #714, \
         docs/GC_DESIGN.md §11)"
    )
}

/// The values a producer handed to `call-with-values`: the elements of a
/// `#<values>` object (from `values` with other than one argument, from a
/// primitive such as `exact-integer-sqrt`, or from a continuation invoked
/// with several), or the single value itself.
///
/// # State contract
///
/// Reads the heap only; returns detached values and changes none of the five
/// dynamic components. Protect the returned vector until its consumer runs.
pub(super) fn unpack_values(state: &VmState, primary: TaggedValue) -> Vec<TaggedValue> {
    match state.heap().borrow().get_values_as_tagged(primary) {
        Some(vals) => vals,
        None => vec![primary],
    }
}

/// Handle a VM-intercepted control primitive call.
///
/// Returns `Ok(())` for normal completion — either the result is in `dst`, or
/// a frame is on the stack for the dispatch loop to run. Which of the two it
/// is, is the frame depth's to say, and [`call_any`] is where that question
/// gets asked; nothing here reports it.
///
/// And `Err(VmError::ContinuationEscape)` when the arm transferred control:
/// `abort-current-continuation` always does, so the close-out its callers run
/// after the call — `pop_resolved_extents`, the exit-depth check in
/// `tail_call_value_with_probe` — is unreachable for that one.
///
/// **No `exit_depth`.** One was threaded in from `call_value` until 2026-09-05
/// and read by nothing: the only arm that took it was `Apply`, which handed it
/// straight back to `call_value`, which had no other use for it either. It
/// could not have had one — the non-tail path pops no frames, so it can never
/// reach an exit depth — and its cost was to make this dispatcher look
/// unreachable from the callers that have no such depth to give, which is why
/// [`call_any`] went without control primitives for as long as it did
/// (issue #186). The tail path does make exit-depth decisions, and makes them
/// itself, around this call rather than inside it.
///
/// # State contract
///
/// Requires a live caller with a valid dst slot. May mutate any dynamic
/// component, heap and code stores. Ok schedules frames or delivers into dst;
/// Err must propagate before any caller-owned close-out or result write.
fn handle_control_primitive(
    state: &mut VmState,
    ctrl: VmControlPrimitive,
    args: &[TaggedValue],
    dst: u16,
) -> Result<(), VmError> {
    match ctrl {
        VmControlPrimitive::DynamicWind => {
            if args.len() != 3 {
                return Err(VmError::ArityMismatch {
                    expected: "3".into(),
                    got: args.len(),
                });
            }
            // The value form reaches here, and a head-position call whose
            // sequence is shadowed (`JumpUnlessShadowed`); an unshadowed one
            // runs `PushWind`/`PopWind` in place. Run the same instructions in
            // a frame of the machine's own, so that everything this call
            // still owes — its record, its after-thunk, the delivery of its
            // body's value — is a pc a re-entering continuation restores
            // along with the frame, rather than a Rust frame it cannot
            // (issue #157, and PR #156's move for a jump's wind thunks).
            let code = value_wind_stub(state)?;
            state.check_stack_room(code.num_regs)?;
            let base = state.push_frame(code, CallFrame::NO_CLOSURE, dst)?;

            // Through `set_top`: the frame is already pushed, so `base` *is*
            // the top frame's, and the debug assert keeps that
            // machine-checked if these writes are ever moved above the push.
            state.execution.set_top(base, value_wind::BEFORE, args[0]);
            state.execution.set_top(base, value_wind::BODY, args[1]);
            state.execution.set_top(base, value_wind::AFTER, args[2]);
        }

        VmControlPrimitive::CallWithContinuationPrompt => {
            // (call-with-continuation-prompt body [tag [handler] arg ...])
            if args.is_empty() {
                return Err(VmError::ArityMismatch {
                    expected: "1+".into(),
                    got: 0,
                });
            }
            let tag = if args.len() > 1 {
                args[1]
            } else {
                // No tag: the heap's default tag, which
                // `(default-continuation-prompt-tag)` answers too (#957).
                state.heap().borrow().default_prompt_tag()
            };
            // No handler, or `#f`: the default handler, which takes one
            // thunk and calls it under a prompt of the same tag (#1029).
            // Stored as `#f`; the abort supplies the handler
            // (`abort_to_prompt`).
            let handler = if args.len() > 2 {
                args[2]
            } else {
                TaggedValue::FALSE
            };
            call_with_prompt(
                state,
                args[0],
                tag,
                handler,
                args.get(3..).unwrap_or(&[]),
                dst,
            )?;
        }

        VmControlPrimitive::DefaultPromptHandler => {
            // (%default-prompt-handler tag thunk): the handler of a prompt
            // installed with none or `#f`, which an abort to it supplies in
            // the handler's place (`abort_to_prompt`), with the prompt's tag
            // in front of the abort's values. Racket's and SRFI 226's: it
            // accepts one thunk and calls it under a prompt of the same tag
            // whose handler is the default again, in tail position (#1029).
            // Any other count is the handler's arity error, raised where the
            // handler runs, after the abort has left every extent.
            if args.len() != 2 {
                return Err(VmError::ArityMismatch {
                    expected: "1".into(),
                    got: args.len().saturating_sub(1),
                });
            }
            call_with_prompt(state, args[1], args[0], TaggedValue::FALSE, &[], dst)?;
        }

        VmControlPrimitive::AbortCurrentContinuation => {
            // (abort-current-continuation tag val...)
            if args.is_empty() {
                return Err(VmError::ArityMismatch {
                    expected: "1+".into(),
                    got: 0,
                });
            }
            // Every value after the tag goes to the handler, as Racket's
            // and SRFI 226's do (#1029); until then only the first did.
            let tag = args[0];
            let prompt_idx = find_prompt(state, tag)?;
            return Err(abort_to_prompt(state, prompt_idx, &args[1..]));
        }

        VmControlPrimitive::CallWithCurrentContinuation => {
            // (call/cc proc) — capture the current continuation and call proc with it
            if args.len() != 1 {
                return Err(VmError::ArityMismatch {
                    expected: "1".into(),
                    got: args.len(),
                });
            }
            if collects_before_capture(state, Depth::BASE, CALL_CC, args, dst)? {
                return Ok(());
            }
            let proc = args[0];
            // `dst` is dead at this point — the only writes it will ever
            // see are this call's result or a value delivered through the
            // continuation — so whatever it still holds must not go into
            // the snapshot: it is the capture's hole, which the capture
            // clears in its copy with the copy's dead registers
            // (`gc_roots::retire_snapshot`, which has the 296 MB the hole
            // once retained). Cleared here in the live frame too, as it was
            // before the capture cleared its own copy (#906): the frame
            // waits on this call for as long as `proc` runs, its map keeps
            // a call's destination, and what the register held would be
            // kept with it.
            state
                .execution
                .clear_destination(ReturnFrame::Top, dst, TaggedValue::NULL);
            // Capture a full continuation: one heap object of the whole
            // machine's words (#945). No safe point from the extents'
            // vectors to the object that holds them: they are in Rust alone
            // until then, asserted (#624).
            //
            // The window ends at the object, not at the write of it. From
            // there `cont_tv` is in Rust alone until `call_any` writes it
            // into `proc`'s frame or a primitive `proc` returns, and a
            // higher-order primitive may poll on the way, in a nested loop
            // of its own. That poll cannot collect: the object is covered by
            // the deferral rule, which `safe_point` asserts at collection,
            // rather than by the absence of polls, which an `AssertNoGc`
            // would assert (and that poll would trip it).
            let cont_tv = {
                let _window = AssertNoGc::new(state.heap());
                state.capture_full(dst)
            };
            // Call proc with the continuation object.
            // Proc could be a primitive or a VM closure.
            if let Some(result) = call_any(state, proc, &[cont_tv], dst)? {
                state.execution.return_into(ReturnFrame::Top, dst, result)?;
            }
        }

        VmControlPrimitive::CallWithComposableContinuation => {
            // (call-with-composable-continuation proc [tag]) — Racket's and
            // SRFI 226's: capture the continuation up to the innermost prompt
            // carrying `tag`, without leaving it, and call `proc` with it
            // (#1029). The same capture an abort makes before it travels;
            // here nothing travels, and the body goes on in `proc`.
            if args.is_empty() || args.len() > 2 {
                return Err(VmError::ArityMismatch {
                    expected: "1 to 2".into(),
                    got: args.len(),
                });
            }
            let proc = args[0];
            let tag = if args.len() > 1 {
                args[1]
            } else {
                state.heap().borrow().default_prompt_tag()
            };
            // A tag is checked as a tag, as the tree-walker checks it and as
            // Racket's contract does: a non-tag would otherwise read as a
            // tag no prompt carries.
            let is_tag = state.heap().borrow().is_prompt_tag(tag);
            if !is_tag {
                return Err(VmError::TypeError {
                    message:
                        "call-with-composable-continuation: second argument must be a prompt tag"
                            .into(),
                });
            }
            let prompt_idx = find_prompt(state, tag)?;
            let from = state.execution.prompts()[prompt_idx].stack_depth;
            let from = from.min(state.execution.depth());
            if collects_before_capture(state, from, CALL_COMPOSABLE, args, dst)? {
                return Ok(());
            }
            // `dst` is the capture's hole, dead until this call answers or
            // the continuation delivers into it: cleared in the live frame
            // before the capture, as `call/cc` clears it, so that what it
            // held is neither in the copy nor kept by the waiting frame.
            state
                .execution
                .clear_destination(ReturnFrame::Top, dst, TaggedValue::NULL);
            // From the capture to the object nothing polls, asserted (#624).
            // From there `cont_tv` is in Rust alone until `call_any` writes
            // it into `proc`'s frame or a primitive `proc` returns; a poll on
            // the way, in a higher-order primitive's nested loop, cannot
            // collect, by the deferral rule, as for `call/cc` above.
            let cont_tv = {
                let _window = AssertNoGc::new(state.heap());
                capture_delimited(state, prompt_idx, dst)
            };
            if let Some(result) = call_any(state, proc, &[cont_tv], dst)? {
                state.execution.return_into(ReturnFrame::Top, dst, result)?;
            }
        }

        VmControlPrimitive::Exit => {
            // R7RS 6.14: run the after thunk of every outstanding
            // `dynamic-wind`, then end the process. That is a jump to a
            // continuation outside every extent — chibi's `exit` is exactly
            // that, followed by `emergency-exit` — so it is one. The travel
            // runs each after thunk innermost first, in a frame of its own and
            // under the handler stack of its own `dynamic-wind` call, and the
            // arrival (`step_wind_jump`) ends the process instead of restoring
            // a machine. An after thunk that escapes abandons the exit as it
            // would any jump, and one that calls `exit` starts a new travel
            // from where this one had got to (#336).
            let status =
                patina_runtime::exit_status::requested_status(args).map_err(eval_to_vm_error)?;
            // The target is held only here until the jump writes it.
            let window = AssertNoGc::new(state.heap());
            let target = state.alloc_vm_continuation(
                VmContinuation {
                    dynamic_winds: Extent::EMPTY,
                    prompt_stack: Extent::EMPTY,
                    exception_handlers: Extent::EMPTY,
                    deliver_reg: 0,
                    exit_status: Some(status),
                    abort_landing: false,
                    stack_reserve_open: false,
                },
                // No frame: arriving ends the process first. Its re-entry
                // boundaries are copied with it, and never read either.
                CaptureFrames::Copy(&FrameStack::default()),
            );
            step_wind_jump(
                state,
                target,
                TaggedValue::UNSPECIFIED,
                WindStub::Push,
                window,
            )?;
            return Err(park_escape(state, TaggedValue::UNSPECIFIED));
        }

        VmControlPrimitive::Values => {
            // (values v1 v2 ...) — one value is itself; any other count is a
            // #<values> heap object, which is how multiple values travel
            // everywhere (call-with-values unpacks it, the display layer
            // shows it, the tree-walker does the same). There is no side
            // channel: a register-only protocol cannot go stale when a
            // `values` call is discarded.
            let packed = state.heap().borrow().values_of(args);
            state.execution.return_into(ReturnFrame::Top, dst, packed)?;
        }

        VmControlPrimitive::Force => {
            // (force obj) — R7RS §4.2.5. A promise that is done, and anything
            // that is not a promise, is answered here; a delayed promise's
            // thunk runs in `force_stub`'s frame, so that what `force` still
            // owes when it returns is a pc a continuation captured in the
            // thunk restores (#476).
            if args.len() != 1 {
                return Err(VmError::ArityMismatch {
                    expected: "1".into(),
                    got: args.len(),
                });
            }
            let obj = args[0];
            let state_now = state.heap().borrow().promise_state(obj);
            match state_now {
                None => state.execution.return_into(ReturnFrame::Top, dst, obj)?,
                Some(PromiseState::Forced(value)) => {
                    state.execution.return_into(ReturnFrame::Top, dst, value)?
                }
                Some(PromiseState::Delayed(thunk)) => {
                    let code = force_stub(state)?;
                    state.check_stack_room(code.num_regs)?;
                    let base = state.push_frame(code, CallFrame::NO_CLOSURE, dst)?;

                    state.execution.set_top(base, force_step::PROMISE, obj);
                    state.execution.set_top(base, force_step::THUNK, thunk);
                }
            }
        }

        VmControlPrimitive::CallWithValues => {
            // (call-with-values producer consumer)
            if args.len() != 2 {
                return Err(VmError::ArityMismatch {
                    expected: "2".into(),
                    got: args.len(),
                });
            }
            // Head position's tail sequence, in a frame of the machine's own,
            // for the reason `DynamicWind` gives above: the consumer still owed
            // is a pc a continuation captured in the producer restores with the
            // frame, not a Rust frame it cannot (#442). Until then the producer
            // ran on a nested loop, and a continuation captured in it did not
            // come back through the consumer: a producer returning by
            // `(k 1 2)` answered `#<procedure>`.
            let code = value_cwv_stub(state)?;
            state.check_stack_room(code.num_regs)?;
            let base = state.push_frame(code, CallFrame::NO_CLOSURE, dst)?;

            state.execution.set_top(base, value_cwv::PRODUCER, args[0]);
            state.execution.set_top(base, value_cwv::CONSUMER, args[1]);
        }

        VmControlPrimitive::Apply => {
            // (apply proc arg ... arg-list) — R7RS §6.10.
            //
            // Nothing implements `apply` in the primitive registry, because
            // the work is spreading a list into a real call and only the VM
            // can do that. Head position does not need one: the desugarer
            // lowers `(apply f xs)` to `Instruction::Apply`. Every other route
            // off the head of the stack arrives here — `apply` as a value, and
            // also `(apply +)`, which the desugarer's own arity check hands
            // back to the value path. In tail position `tail_call_value` takes
            // `apply` itself, before popping the frame (#420).
            let (callee, call_args) = apply_call(state, args)?;
            // The same dispatcher `Instruction::Apply` uses, so the value form
            // and the head-position form accept the same callees.
            return call_value(state, callee, &call_args, dst);
        }

        // ── Exception handling ────────────────────────────────────────────
        VmControlPrimitive::WithExceptionHandler => {
            // (with-exception-handler handler thunk)
            if args.len() != 2 {
                return Err(VmError::ArityMismatch {
                    expected: "2".into(),
                    got: args.len(),
                });
            }
            let handler_proc = args[0];
            let thunk = args[1];

            // Verify both are callable. The handler may be a continuation —
            // `(call/cc (lambda (k) (with-exception-handler k thunk)))` is
            // R7RS's idiom for capturing a raised object.
            {
                let heap = state.heap().borrow();
                if !heap.is_callable(handler_proc) {
                    return Err(VmError::TypeError {
                        message: "with-exception-handler: first argument must be a procedure"
                            .into(),
                    });
                }
                if !heap.is_callable(thunk) {
                    return Err(VmError::TypeError {
                        message: "with-exception-handler: second argument must be a procedure"
                            .into(),
                    });
                }
            }

            // Push exception handler (captures the frame depth). The handler is
            // popped when the thunk returns (via pop_exception_handlers) or when
            // raise invokes it. It records no wind depth: a raise does not
            // unwind, so there is nothing to unwind *to*.
            let handler_index = state.execution.push_handler(handler_proc);

            // A frameless result sends no Return to sweep this extent. Close
            // by the saved index: re-entry can leave entries above our own.
            // On an error/transfer, leave cleanup to the owning dispatch loop.
            if let Some(result) = call_any(state, thunk, &[], dst)? {
                state.execution.close_handlers(handler_index);
                state.execution.return_into(ReturnFrame::Top, dst, result)?;
            }
        }

        VmControlPrimitive::Raise => {
            vm_raise(state, args, dst, false)?;
        }

        VmControlPrimitive::RaiseContinuable => {
            vm_raise(state, args, dst, true)?;
        }

        VmControlPrimitive::Error => {
            // (error message obj ...)
            if args.is_empty() {
                return Err(VmError::ArityMismatch {
                    expected: "1+".into(),
                    got: 0,
                });
            }
            // R7RS 6.11 says the message *should* be a string — advice, not a
            // requirement. A non-string is displayed instead of refused; see
            // the `error` primitive in patina-primitives for why.
            let message = {
                let as_string = state.heap().borrow().get_string_contents(args[0]);
                match as_string {
                    Some(s) => s,
                    None => display_word(state.heap(), args[0]),
                }
            };
            let irritants = args[1..].to_vec();

            // Create exception object on heap
            let exception_tv = state.heap().borrow().alloc_exception(
                patina_core::ExceptionKind::Error,
                message,
                irritants,
            );

            // Raise it (non-continuable)
            vm_raise_value(state, exception_tv, dst, false)?;
        }
    }
    Ok(())
}

/// Implement `raise` / `raise-continuable`.
///
/// # State contract
///
/// Requires a live raise site and valid result slot. Checks one-argument
/// arity before delegating to vm_raise_value; has the same stack effects.
fn vm_raise(
    state: &mut VmState,
    args: &[TaggedValue],
    dst: u16,
    continuable: bool,
) -> Result<(), VmError> {
    if args.len() != 1 {
        return Err(VmError::ArityMismatch {
            expected: "1".into(),
            got: args.len(),
        });
    }
    vm_raise_value(state, args[0], dst, continuable)
}

/// Raise an exception value through the handler stack.
///
/// Pops the handler, then pushes the frame that calls it — `raise_step_stub`,
/// whose instructions after the call are what this raise still owes: putting
/// the handler back for a continuable raise, raising the secondary exception
/// for a non-continuable one. This returns as soon as that frame is pushed;
/// the caller's run loop drives it, exactly as it does for any other call.
///
/// **The debt is a frame because it has to be captured.** Until issue #178 it
/// was Rust: the continuable path ran the handler on a nested
/// `run_loop_until_outcome` and did its bookkeeping after, and the
/// non-continuable path could only notice a handler that returned when it was
/// a primitive that never pushed a frame at all. A continuation captured
/// inside the handler — `guard`'s `handler-k`, or a composable continuation
/// captured by an abort — replayed the handler's frames and returned straight
/// past all of it. Three divergences came from that one shape, and they are
/// one fix.
///
/// # State contract
///
/// Requires a live raise site and dst valid if the raise can return.
/// On handled success pops one handler and appends a stub frame/window;
/// winds and prompts stay unchanged. No handler yields a SchemeException.
pub(super) fn vm_raise_value(
    state: &mut VmState,
    exception: TaggedValue,
    dst: u16,
    continuable: bool,
) -> Result<(), VmError> {
    if let Some(handler_entry) = state.execution.pop_handler() {
        // The wind stack is left exactly as the raise found it. R7RS 6.11
        // calls the handler "in the dynamic environment of the call to
        // `raise`, except that the current exception handler is the outer
        // one" — the pop above is that exception, and it is the only one.
        //
        // A raise crosses no dynamic extent, so no after-thunk is due. This
        // used to unwind to the handler's own installation depth first, which
        // ran an after-thunk nothing had asked for and left the extent before
        // the handler could see it. `guard` then had nowhere to go back to, so
        // a declining clause could not re-raise where R7RS says it must
        // (Track L triage families 22 and 28).
        //
        // The unwind still happens for `guard` — one level up, where it
        // belongs. `guard-k` is an ordinary continuation, and jumping to it
        // runs the after-thunks through the wind machinery that already
        // handles every other control transfer.
        // One shape for both kinds of raise: push the stub that calls the
        // handler, and let the run loop drive it like any other call. The
        // difference between them is a register the stub reads afterwards.
        let code = raise_step_stub(state)?;
        // How far below the stub's own frame the handler was installed.
        // Stored as a distance because the stub frame can be captured and
        // replayed at another depth; see `raise_step::DEPTH_BELOW`. The true
        // distance, whatever prompts lie between: the handler's thunk may go
        // on after they have returned (issue #1201). A delimited capture
        // holds its own copy to the region (`hold_raises_to_region`).
        //
        // One that is live in another's stead has the depth of another place
        // ([`Depth::inside_frame`]). It goes back no further down than the
        // innermost prompt, as every handler did until #1201: lower, it could
        // outlive the extent of the one it stands for.
        let innermost = (state.execution.prompts().last()).map_or(Depth::BASE, |p| p.stack_depth);
        let mut place = handler_entry.stack_depth;
        if place.is_inside_frame() {
            place = place.max(innermost.inside_frame());
        }
        let below = state.execution.depth().distance_above(place);
        if place < innermost {
            state.raised_past_prompt = true;
        }
        let base = push_stub_frame(state, code, raise_step::NUM_REGS)?;
        // `push_stub_frame` leaves `return_reg` at 0, which is right for the
        // stubs that deliver their own value. This one returns through the
        // ordinary `Return`, so it needs the raise's own destination.
        state.execution.set_return_reg(dst);
        state
            .execution
            .set_top(base, raise_step::HANDLER, handler_entry.handler);
        state
            .execution
            .set_top(base, raise_step::EXCEPTION, exception);
        state.execution.set_top(
            base,
            raise_step::DEPTH_BELOW,
            TaggedValue::fixnum(below as i64),
        );
        state.execution.set_top(
            base,
            raise_step::CONTINUABLE,
            TaggedValue::boolean(continuable),
        );
        Ok(())
    } else {
        // No handler — format and propagate as Rust error
        // An interrupt no handler took, whether a poll raised it or a
        // declining `guard` raised it again, leaves as the interrupt it is,
        // for the runner that ends a script on one (#701).
        let interrupt = state.heap().borrow().exception_kind(exception)
            == Some(patina_core::ExceptionKind::Interrupt);
        if interrupt {
            return Err(VmError::Interrupt);
        }
        let display = display_word(state.heap(), exception);
        // Deliberately the same wording whether or not the raise was
        // continuable — the variant's `Display` supplies it. Continuability is
        // an implementation detail once nothing handles it, and since
        // `guard`'s re-raise is `raise-continuable` (R7RS 7.3), saying
        // "continuable" here reported a plain `(raise 'x)` whose guard
        // declined as `unhandled continuable exception: x` — naming a form
        // the user never wrote.
        Err(VmError::SchemeException { message: display })
    }
}

/// Classify whether a VmError should be catchable by Scheme exception handlers.
///
/// # State contract
///
/// Pure classification; no VM state is read or changed. The driver must check
/// pending_escape first, since a wrapped escape can have a catchable error type.
pub(super) fn is_catchable(err: &VmError) -> bool {
    match err {
        VmError::StackOverflow { .. } | VmError::Compile(_) | VmError::ContinuationEscape => false,
        VmError::WithLocation { error, .. } | VmError::WithDiagnostic { error, .. } => {
            is_catchable(error)
        }
        _ => true,
    }
}

/// Convert a VmError to an ExceptionKind + message for Scheme-level exception objects.
///
/// # State contract
///
/// Pure error conversion; no VM state is read or changed. Use only after
/// excluding parked transfers and checking is_catchable in the driver.
pub(super) fn classify_error(err: &VmError) -> (patina_core::ExceptionKind, String) {
    use patina_core::ExceptionKind;
    match err {
        VmError::UnboundVariable { name } => (
            ExceptionKind::Error,
            format!("Undefined variable: {}", name),
        ),
        VmError::ArityMismatch { expected, got } => (
            ExceptionKind::Error,
            format!(
                "Wrong number of arguments: expected {}, got {}",
                expected, got
            ),
        ),
        VmError::TypeError { message } => {
            // Strip "Type error: " prefix if present (matches tree-walker behavior)
            let msg = message
                .strip_prefix("Type error: ")
                .unwrap_or(message)
                .to_string();
            (ExceptionKind::Error, msg)
        }
        VmError::NoMatchingPrompt => (ExceptionKind::Error, "no matching prompt tag".to_string()),
        VmError::DivideByZero => (ExceptionKind::Error, "Division by zero".to_string()),
        VmError::Runtime { message } => {
            // Classify sub-errors by message content (matches tree-walker behavior)
            // Read before file: the file tests match a bare "file", which any
            // path can contain, and `load` puts the path it was given into
            // its parse errors. Asking the narrower question first is what
            // keeps `(read-error? e)` from depending on where a file lives.
            let kind = if message.contains("read:") || message.contains("parse") {
                ExceptionKind::ReadError
            } else if message.contains("Cannot open")
                || message.contains("Cannot delete")
                || message.contains("Cannot read")
                || message.contains("Cannot write")
                || message.contains("No such file")
                || message.contains("file")
            {
                ExceptionKind::FileError
            } else {
                ExceptionKind::Error
            };
            // Strip "Type error: " prefix if present (primitive errors come
            // through here via e.to_string() which includes the prefix)
            let msg = message
                .strip_prefix("Type error: ")
                .unwrap_or(message)
                .to_string();
            (kind, msg)
        }
        VmError::Primitive(e) => e.to_exception(),
        VmError::SchemeException { message } => (ExceptionKind::Error, message.clone()),
        VmError::Interrupt => (ExceptionKind::Interrupt, err.to_string()),
        // The message a program reads is the condition's name; the cap is
        // its irritant (`exception_irritants`).
        VmError::StackExhausted { .. } => {
            (ExceptionKind::StackExhausted, "stack exhausted".to_string())
        }
        // Unwrap location wrapper and classify the inner error.
        VmError::WithLocation { error, .. } | VmError::WithDiagnostic { error, .. } => {
            classify_error(error)
        }
        // Non-catchable (shouldn't reach here due to is_catchable check)
        VmError::StackOverflow { .. } | VmError::Compile(_) | VmError::ContinuationEscape => {
            (ExceptionKind::Error, err.to_string())
        }
    }
}

/// The irritants of the condition a `VmError` raises: the cap in bytes for
/// `&stack-exhausted` (#907), what `&heap-exhausted` says of the heap (5e.9,
/// 5g.3), and none for the rest, whose message says everything they have.
///
/// # State contract
///
/// Error conversion, as [`classify_error`] is, which allocates what it
/// answers: nothing may collect before the condition holds it.
pub(super) fn exception_irritants(heap: &patina_core::Heap, err: &VmError) -> Vec<TaggedValue> {
    match err {
        VmError::StackExhausted { cap } => {
            vec![TaggedValue::fixnum(i64::try_from(*cap).unwrap_or(i64::MAX))]
        }
        VmError::Primitive(error) => {
            (error.heap_full()).map_or_else(Vec::new, |full| full.irritants(heap))
        }
        VmError::WithLocation { error, .. } | VmError::WithDiagnostic { error, .. } => {
            exception_irritants(heap, error)
        }
        _ => vec![],
    }
}

/// Pop any `PromptFrame`s whose `stack_depth` meets or exceeds the current frame depth
/// (i.e., the prompt's body returned normally).
///
/// # State contract
///
/// Use only after normal value delivery or full-jump arrival, never merely
/// because a tail call popped a frame. Mutates only the prompt stack.
fn pop_resolved_prompts(state: &mut VmState) {
    state.execution.pop_resolved_prompts();
}

/// Close the extents keyed on frames that are no longer on the stack. Called
/// wherever the frame stack has just shrunk and the departing frame's value
/// has been delivered: `Return`, and each tail-position branch that pops the
/// frame itself because its callee (a control primitive, a primitive, a
/// parameter — a `call-with-values` consumer among them, through
/// `tail_call_value`) delivers straight to the caller.
///
/// A handler is live exactly while the thunk it was installed for has a
/// frame, which is `stack_depth < depth()`; the same holds of prompts.
/// So the pops are safe at any such point, and skipping them at one leaves a
/// stale entry that the next raise finds — the tail-position branches used to
/// skip them, and `(with-exception-handler h (lambda () (values 1)))` left
/// `h` installed for the rest of the program.
///
/// Wind records are *not* among the extents closed here, and no longer carry
/// a depth to close them by. Every record is pushed by `PushWind` and popped
/// by the `PopWind` that follows it in the same instruction sequence, or by
/// the jump that leaves its extent. A sweep by depth existed until 2026-09-02
/// as the only cleanup the **value form** of `dynamic-wind` had left once a
/// continuation abandoned its Rust frame; the value form runs `PushWind` and
/// `PopWind` itself now ([`value_wind_stub`]), and the sweep was reachable on
/// no input.
///
/// **Nothing is popped at the run loop's exit depth.** The depth test cannot
/// decide there: a handler the loop was *started under* — its thunk's frame
/// tail-replaced by the control primitive that started the loop, so it sits
/// at exactly `exit_depth` — is live, while one a tail-called
/// `with-exception-handler` installed *inside* the loop sits at the same
/// depth and is dead. `run_loop_until_outcome` closes the second kind from
/// its own entry count. Prompts at that depth belong to the Rust caller that
/// started the loop (a prompt body), which closes them itself.
///
/// # State contract
///
/// Requires completed value delivery after a frame return, not an in-flight
/// transfer. Pops resolved prompts/handlers except at the driver exit depth;
/// leaves frames, registers and winds untouched.
pub(super) fn pop_resolved_extents(state: &mut VmState, exit_depth: Depth) {
    let depth = state.execution.depth();
    if depth == exit_depth || depth == Depth::BASE {
        return;
    }
    pop_resolved_prompts(state);
    pop_exception_handlers(state);
}

/// Pop exception handlers whose thunk has returned (stack shrank below their depth).
///
/// # State contract
///
/// Requires a completed thunk return at a depth the owning driver may sweep.
/// Mutates only the handler stack; no Scheme call or wind traversal.
fn pop_exception_handlers(state: &mut VmState) {
    state.execution.pop_resolved_handlers();
}

// ─────────────────────────────────────────────────────────────────────────────
// Continuation jumps and their wind thunks
// ─────────────────────────────────────────────────────────────────────────────

/// The registers of a wind-step stub frame — the jump itself, held where a
/// `call/cc` inside the thunk will snapshot it along with every other
/// register. See [`Instruction::ResumeWindJump`].
pub(super) mod wind_step {
    /// The continuation being jumped to.
    pub(in crate::runtime) const TARGET: u16 = 0;
    /// The value it delivers on arrival.
    pub(in crate::runtime) const VALUE: u16 = 1;
    /// Index into the *target's* wind stack of the record whose `before`
    /// thunk this step is running, or `#f` for an `after` thunk (whose record
    /// was popped before it ran and is never pushed back).
    pub(in crate::runtime) const ENTERING: u16 = 2;
    /// Where the thunk returns. A wind thunk's value is discarded, but
    /// `Return` needs a slot to write into.
    pub(in crate::runtime) const THUNK_RESULT: u16 = 3;
    /// Window size of a stub frame.
    pub(in crate::runtime) const NUM_REGS: u16 = 4;
}

/// Where a jump's next step finds its stub frame (#714): pushed now, at the
/// travel's first step, or on top already, where `ResumeWindJump` takes the
/// step after a thunk returned into the travel's own stub.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum WindStub {
    /// The travel starts here: a continuation invoke, `exit`, an abort's
    /// travel. A step pushes the stub.
    Push,
    /// `ResumeWindJump`, in the travel's stub on top: a step restarts it in
    /// place, at pc 0, keeping the target and value in its window.
    Reuse,
}

/// Take the next step of a jump to the full continuation `target`: run one
/// wind thunk between the live wind stack and the target's, or, with none
/// left, arrive — restore the target's state and deliver `value`.
///
/// This is chibi's "travel to point", one thunk per step: leave the innermost
/// extent not shared with the target (pop its record, run its `after`), until
/// the live stack is a prefix of the target's; then enter the target's
/// remaining extents outermost first (run `before`, push the record). Each
/// thunk runs under a stub frame whose only instruction comes back here
/// ([`Instruction::ResumeWindJump`]), so the thunks are ordinary frames of
/// the machine the jump was made on rather than nested Rust calls. The stub
/// frame stays for the whole travel (#714): the first step pushes it
/// (`stub` is [`WindStub::Push`]), each later one restarts it in place
/// ([`WindStub::Reuse`]), and arrival replaces it with the target's frames,
/// so the target and value are in a frame's window from the first step on.
///
/// Each thunk also runs in the dynamic environment of its own `dynamic-wind`
/// call (R7RS §6.10): the wind stack below its record, and the handler stack
/// the record captured. So a raise in an after-thunk reaches the `guard`
/// whose escape is running it, the guard's handler fires a second time, and
/// its second jump — starting from the stack this one had got to — abandons
/// this jump and runs the after-thunks still outstanding. That is the
/// `finally` rule of Track L §6: the after-thunk's exception replaces the one
/// in flight, and unwinding continues.
///
/// Popping the record *before* running its after-thunk is what makes the
/// second jump terminate: the thunk is not on the stack it jumps from.
///
/// The caller signals the dispatch loop the way every continuation invoke
/// does — park the value, return the sentinel — and the loop decides whether
/// the frames now on the stack are its own to run.
///
/// `window` is the caller's `AssertNoGc`, opened where `target` and `value`
/// left the machine's roots — or before the read, if they never did. From
/// the read of `target`'s head to the copy-back, no safe point may run: an
/// unrooted `target` at a collecting one would be freed, and `cc`, its head,
/// holds its extents' vectors by value (#836, #945). The window closes where
/// they are back: at arrival, once the stack is restored and the value
/// delivered; on a step, once `push_wind_step` has written them into a
/// pushed stub, or restarted the stub that holds them, before the thunk is
/// called (#624).
///
/// # State contract
///
/// Requires a live full-continuation handle, and with [`WindStub::Reuse`]
/// the travel's stub frame on top. A scheduled step mutates winds, handlers,
/// frames and registers; arrival replaces all five components and delivers
/// value. Ok does not mean an ordinary call returned: the caller must park
/// the transfer and yield to the owning driver.
pub(super) fn step_wind_jump(
    state: &mut VmState,
    target: TaggedValue,
    value: TaggedValue,
    stub: WindStub,
    window: AssertNoGc,
) -> Result<(), VmError> {
    let cc = state
        .full_continuation(target)
        .ok_or_else(|| VmError::TypeError {
            message: "continuation jump: not a full continuation".into(),
        })?;
    step_wind_jump_with(state, target, cc, value, stub, window)
}

/// [`step_wind_jump`] with `target`'s head, `cc`, already read out of its
/// words: by a caller that read it to tell a continuation from another
/// callee (`try_invoke_full_continuation`) or for a step of its own
/// (`ResumeWindJump`), so that a jump reads its head once (#945).
pub(super) fn step_wind_jump_with(
    state: &mut VmState,
    target: TaggedValue,
    cc: VmContinuation,
    value: TaggedValue,
    stub: WindStub,
    window: AssertNoGc,
) -> Result<(), VmError> {
    // A target with no extent needs no heap read: the live stack is its
    // prefix only when it is empty too (poll-callcc's re-entry, #944).
    let step = if cc.dynamic_winds.is_empty() {
        if state.execution.winds().is_empty() {
            WindStep::Arrive
        } else {
            WindStep::Exit
        }
    } else {
        next_wind_step_by_id(
            state.execution.winds().iter().map(|r| r.id),
            cc.dynamic_winds.ids(&state.heap().borrow()),
        )
    };

    // Leaving an extent: pop first, then run its after-thunk.
    if step == WindStep::Exit {
        let record = state
            .execution
            .pop_wind()
            .expect("longer than its own prefix");
        let base = wind_step_frame(state, target, value, stub)?;
        return push_wind_step(
            state,
            base,
            TaggedValue::FALSE,
            record.after,
            record.handlers,
            window,
        );
    }

    // Entering one: run its before-thunk, and push the record only when that
    // returns — `ResumeWindJump` does it, from `ENTERING`.
    //
    if let WindStep::Enter(index) = step {
        let record = (cc.dynamic_winds)
            .get(&state.heap().borrow(), index)
            .expect("the step enters a record of the target's");
        let entering = TaggedValue::fixnum(index as i64);
        let base = wind_step_frame(state, target, value, stub)?;
        return push_wind_step(
            state,
            base,
            entering,
            record.before,
            record.handlers,
            window,
        );
    }

    // Arrived. At `exit`'s target every extent has been left, and there is no
    // machine to restore.
    if let Some(status) = cc.exit_status {
        patina_runtime::exit_status::end_process(status);
    }
    // Which of the re-entry boundaries now on the Rust stack the target is
    // inside: those it was captured inside that are still there, a prefix of
    // both stacks. The rest it leaves, and every loop and `across_reentry`
    // inside them unwinds on the way to the frames just restored — told by
    // this, where the depths cannot tell it (`VmState::reentry`). Set anew
    // by each arrival, since a jump made during another's travel replaces
    // it.
    //
    // Only when *every* boundary the target was captured inside is still
    // there. One captured inside a boundary that has since returned — an
    // earlier form of a `load`, a callback whose primitive is done — is not
    // coming from outside the boundaries now running; its frames are a
    // machine the Rust stack no longer has, and the frame depths decide
    // where it resumes, as they did before continuations carried these:
    // a later form of the same `load` resumes the earlier one's remainder
    // and carries on (`escape_from_primitive.rs`). Nothing can make
    // returning into a primitive that is done right: such a return is
    // refused where it happens (`DeadReturn`, #972), which is why the
    // procedures that call back into the program are Scheme (#471) or run
    // the callee as a frame (`force`, #476; a resumable primitive's call or
    // `eval`'s code, #478 and #477).
    //
    // The continuation's stack goes into the reservation the live one has
    // (#908's 7c), read out of its words with its boundaries in one borrow
    // of the heap (`VmState::arrive_full`, #945). A copy fits: it is of this
    // stack, or of the part of it under a prompt with the abort's stub on
    // top, which `abort_to_prompt` held to the cap. Were one not to, nothing
    // has been replaced.
    let (kept, inside) = match state.arrive_full(target, &cc) {
        Ok(counts) => counts,
        Err(refused) => return Err(state.no_stack_room(refused)),
    };
    let returned = kept < inside;
    state.reentry_kept = if returned {
        Some(VmState::RETURNED_BOUNDARY)
    } else {
        (kept < state.reentry.len()).then_some(kept)
    };
    // A continuation's arrival has replaced the stack, and the stack's
    // limit goes with it (#907): the reserve is open again where the
    // continuation was captured in it, and the soft limit is armed anywhere
    // else.
    state.stack_limit_after_arrival(cc.stack_reserve_open);
    // A snapshot can carry a prompt whose body is already finished, and this
    // is the one moment that can tell (issue #176).
    //
    // `pop_resolved_prompts` reads `stack_depth >= depth()` as "the
    // body's frame is gone, so the prompt is over". That reading is wrong at
    // *capture* time: a body whose tail expression is a control primitive —
    // `(call/cc …)` — has had its frame popped by the tail call while the
    // primitive is still to deliver its value, and an abort from inside it
    // must still find the prompt. Guile and Racket both answer that it does,
    // and `tests/scheme/control/prompts.scm` pins it.
    //
    // Here the same reading is exact, because the thing that made it wrong
    // cannot be pending: the value is being delivered *now*, by this arrival,
    // into the frame the snapshot restored. A prompt with no frame above it
    // has therefore already delivered its own value — the only thing that
    // could still have delivered it was the frame that is gone. Left in
    // place it is invisible to every later sweep, since no Return will ever
    // cross its depth again, and the next abort in the program lands on a
    // prompt whose body returned long before.
    //
    // A handler goes the same way (issue #1200). Where the `call/cc` was the
    // tail of the handler's thunk, this delivery is the thunk's return, and
    // the handler left in place answered the program's later raises. Only a
    // handler of exactly this depth is one of those (`pop_finished_handlers`).
    //
    // Not where the value is a callback's return to a Rust primitive
    // ([`CallFrame::NO_RETURN`]). A primitive has no frame, so one that is a
    // prompt's whole body runs at the depth of that prompt, and of a handler
    // whose thunk's tail the prompt is, and both are live until the
    // *primitive* returns. The callback's loop closes what the callback
    // opened, by its counts at entry (`dispatch_loop`).
    //
    // Where that primitive has itself returned, the loop the value reaches is
    // not this callback's, and its counts are not these stacks'. The return
    // is refused, and `route_error` closes both before it raises; or, at the
    // depth another callback's primitive waits at, it is taken for that one's
    // answer (#1066), with the prompts closed here and the handlers left.
    let to_primitive = cc.deliver_reg == CallFrame::NO_RETURN;
    if !to_primitive || returned {
        pop_resolved_prompts(state);
    }
    if !to_primitive {
        state.execution.pop_finished_handlers();
    }
    // Deliver into `deliver_reg` of the top frame. Any `base` the caller
    // hoisted is stale here — the whole register stack was just replaced.
    if !state.execution.is_empty() {
        state
            .execution
            .deliver_arrival(cc.deliver_reg, value, !returned)?;
    }
    drop(window);
    Ok(())
}

/// The status of the `exit` whose travel the machine is still in, if any: that
/// of the innermost wind-step frame whose jump targets an `exit`.
///
/// An error that reaches the top level from inside such a travel was raised by
/// an after thunk `exit` is running, or by something that thunk called, and
/// `execute` notes it so that the runner reporting the error still ends the
/// process (`patina_runtime::exit_status`). The frames say so exactly: a travel
/// something abandoned has had its stub frames replaced, and a continuation
/// captured inside one of its thunks carries them back when it is re-entered.
///
/// Each target is read where its stub frame holds it, in a register that
/// roots it: a read of its object's head in the heap (#945), where a clone of
/// a weak store's entry was until 4e.5.
///
/// # State contract
///
/// Read-only. Must run before the frames and registers are cleared.
pub(super) fn exit_in_progress(state: &VmState) -> Option<i32> {
    let stub = state.wind_jump_code?;
    state
        .execution
        .frames()
        .filter(|frame| frame.desc.raw() == stub.raw())
        .find_map(|frame| {
            let target = state
                .execution
                .registers()
                .get(frame.register_base + wind_step::TARGET as usize)?;
            state.full_continuation(target)?.exit_status
        })
}

/// The stub frame a wind step's thunk runs above, which carries the rest of
/// the jump (#714): pushed at the travel's first step ([`WindStub::Push`]),
/// with the target and value written into it, or the travel's own, on top,
/// restarted in place at pc 0 with both kept ([`WindStub::Reuse`]). Answers
/// its window's base. Its other two registers are the push's or the
/// restart's fill until [`push_wind_step`] writes `ENTERING` and the thunk's
/// return `THUNK_RESULT`.
///
/// # State contract
///
/// Requires, for `Reuse`, the travel's stub frame on top, holding `target`
/// and `value`. Pushes or restarts that one frame; writes only its window;
/// calls no Scheme.
fn wind_step_frame(
    state: &mut VmState,
    target: TaggedValue,
    value: TaggedValue,
    stub: WindStub,
) -> Result<usize, VmError> {
    let code = wind_jump_stub(state)?;
    match stub {
        WindStub::Push => {
            let base = push_stub_frame(state, code, wind_step::NUM_REGS)?;
            // `set_top` for the reason the value form's stub gives: the
            // frame is pushed, so the assert holds and keeps holding.
            state.execution.set_top(base, wind_step::TARGET, target);
            state.execution.set_top(base, wind_step::VALUE, value);
            Ok(base)
        }
        WindStub::Reuse => {
            debug_assert!(
                state.execution.top_frame().is_some_and(|top| {
                    top.desc.raw() == code.desc.raw()
                        && state
                            .execution
                            .registers()
                            .values(
                                top.register_base + wind_step::TARGET as usize
                                    ..top.register_base + wind_step::ENTERING as usize,
                            )
                            .eq([target, value])
                }),
                "a wind step reuses its travel's own stub frame"
            );
            Ok(state.execution.restart_stub(code, wind_step::ENTERING))
        }
    }
}

/// Run a wind step's thunk above its stub frame at `base`
/// ([`wind_step_frame`]): install the handler stack the thunk's
/// `dynamic-wind` call had, write which record the step enters, and call the
/// thunk under it.
///
/// Closes the jump's `window` once the stub holds the operands, before the
/// call: a thunk may run a nested loop, which polls.
///
/// # State contract
///
/// Requires the step's stub frame on top at `base`, holding the target and
/// value, and a popped exiting record or an unpushed entering record.
/// Installs the supplied handlers, writes `ENTERING`, and calls the thunk.
/// Calls can change all dynamic state.
fn push_wind_step(
    state: &mut VmState,
    base: usize,
    entering: TaggedValue,
    thunk: TaggedValue,
    handlers: Extent<ExceptionHandler>,
    window: AssertNoGc,
) -> Result<(), VmError> {
    install_thunk_handlers(state, handlers);
    state.execution.set_top(base, wind_step::ENTERING, entering);
    drop(window);
    // Nothing of the jump's continuation is held across the call: the
    // caller read the thunk and its record's handlers out of the target's
    // words before it (#945), and the target is rooted in `TARGET`, where
    // `ResumeWindJump` reads it again. Until 4e.5 `step_wind_jump` held a
    // clone of the weak store's entry across it, which nothing the call
    // reaches collecting made sound. The window cannot stay open over the
    // call, since a nested loop's polls assert that none is (#624).
    //
    // A primitive thunk returns here and now; its value is discarded either
    // way, and the stub frame is left on top for `ResumeWindJump` to run.
    call_any(state, thunk, &[], wind_step::THUNK_RESULT)?;
    Ok(())
}

/// Make `handlers` — the stack of the `dynamic-wind` call a thunk belongs to
/// — the live handler stack for the length of that thunk.
///
/// The depths inside a record's handlers are frame depths of a stack that
/// need not be the live one: the record may have been made far below the jump
/// site, or, on a re-entry, above it. `pop_exception_handlers` reads them
/// literally and would drop a handler as soon as a frame at or above its
/// recorded depth returned, so each is clamped to the depth the thunk starts
/// at: the depth the step's stub frame was pushed at, below it, which is the
/// same at every step since the stub stays for the whole travel (#714).
/// Clamping against one constant preserves the stack's non-decreasing order.
///
/// An abort out of the thunk keeps as many of them as its prompt recorded, in
/// place of the handlers the prompt was made under (#922). An arrival and a
/// raise read a handler's depth too, and must not take it for that one's. So
/// each is marked ([`Depth::inside_frame`]), but for those that the live stack
/// has in the same place, from the bottom up: an abort at the jump site would
/// keep the same ones.
///
/// There is no restore, and none is owed — *for a jump*, whose target replaces
/// the machine. Every step installs a stack and arrival installs the target's
/// own, so the jump site's stack is never the right one to come back to. That
/// argument does not carry to a transfer whose target would *extend* the live
/// machine, and a composable invoke is one: there the invoke site's stack is a
/// prefix of the right answer rather than an irrelevance, which is why its
/// re-entry thunks run under the live stack and not through here. R7RS 6.10
/// puts the thunk in its own
/// call's dynamic environment, not the jump's. That holds for a `VmError` the
/// thunk's *call* raises too (a `dynamic-wind` whose after is `42`): it is
/// routed through the record's handlers, which is where a raise from the thunk
/// belongs. A travel abandoned by an error that nothing catches abandons the
/// machine with it — `execute` clears the frames and every stack on the way
/// out.
///
/// # State contract
///
/// Requires the step's stub frame on top. Replaces only handlers, clamping
/// their saved depths to that frame's depth; reads the record's extent in
/// the heap (#944); does not call Scheme.
fn install_thunk_handlers(state: &mut VmState, handlers: Extent<ExceptionHandler>) {
    let (heap, execution) = state.heap_and_execution();
    execution.install_thunk_handlers(&heap.borrow(), handlers);
}

/// A code object the runtime builds rather than compiles, memoised in `slot`.
///
/// Every stub builder wants the same three properties, and stating them once
/// is the point of the helper. The object goes through `state.load`, so the
/// GC's "every frame's code came from the store" invariant (`gc_roots.rs`)
/// holds without qualification — none of the stubs it builds has constants
/// to trace (`VM_ISA.md` lists them), but the invariant is cheaper to keep
/// than to caveat, and a stub that ever does need them inherits the rule
/// rather than having to discover it. It is built at most once per
/// `VmState`, and `slot` holds its descriptor, a root of `VmState` that
/// keeps the descriptor, and so the body in the heap's code store, for the
/// machine's life (#942): a stub's unit is never let go. And its
/// `source_map` is empty, which
/// `attach_source_location` reads as "not a place in the program" and steps
/// past — see there.
///
/// # State contract
///
/// Loads/caches a code object in the supplied VmState slot. Changes only
/// the code store/cache, not frames, registers or dynamic-context stacks.
fn runtime_stub(
    state: &mut VmState,
    slot: impl Fn(&VmState) -> Option<TaggedValue>,
    set_slot: impl Fn(&mut VmState, TaggedValue),
    name: &str,
    instructions: impl FnOnce() -> Vec<Instruction>,
    num_regs: u16,
) -> Result<CodeRef, VmError> {
    if let Some(desc) = slot(state) {
        return state.code_ref(desc);
    }
    // Built only here, on the first call: a stub is fetched on every call of
    // what it serves, and the cached one is all but those first.
    let instructions = instructions();
    // Every register live at every pc (#905): a stub's frame keeps its whole
    // window, which its one word covers.
    debug_assert!(num_regs <= 64, "a stub's window is wider than its map");
    let register_roots = Some(RegisterMaps::all_live(instructions.len()));
    let desc = state.load(CodeObject {
        body: CodeBody {
            id: CodeObjectId::label(),
            name: Some(Arc::from(name)),
            escaped: Default::default(),
            instructions,
            num_regs,
            arity: Arity::Fixed(0),
            num_free: 0,
            source_map: Vec::new(),
            register_roots,
        },
        links: LinkTable::empty(),
        constants: Vec::new(),
    });
    set_slot(state, desc);
    state.code_ref(desc)
}

/// Push a frame running one of the runtime's own stubs, and return its
/// register base.
///
/// The boilerplate the two thunk-stepping stubs share — `ResumeWindJump` for a
/// jump and `ResumeComposableInvoke` for a composable invoke's extent
/// re-entry. What they do **not** share is deliberately left at the call
/// sites: the jump installs its record's handler stack and the invoke does
/// not, because a jump's target replaces the machine and an invoke's extends
/// it. Passing that as a flag would read as a knob; leaving it as one line at
/// one of two call sites reads as the decision it is.
///
/// The two thunk-stepping stubs leave `return_reg` at 0 and nothing ever
/// returns *into* their frames: the instruction either starts the next
/// thunk or finishes the transfer. The invoke pops its frame to do so; the
/// jump restarts its frame in place for the next thunk, and its arrival
/// replaces the frame (#714).
///
/// `raise_step_stub` is the third caller and breaks that: its `Call handler`
/// **does** return into the frame, and its own `Return` delivers the
/// handler's value to the raise's destination — so `vm_raise_value` patches
/// `return_reg` straight after this call. Anything here that assumed the
/// old invariant (dropping `return_reg` for stub frames, freeing the window
/// in a Resume arm) would break the raise path silently.
///
/// # State contract
///
/// Requires loaded stub code and its matching register count. Appends one
/// frame/window, initially returning to r0; caller fills operands before yielding.
/// Does not change winds, prompts or handlers.
///
/// A stub's frame takes no poll, so the push asks the stack's cap itself
/// (#907): past it, the hard-cap error, which nothing catches.
fn push_stub_frame(state: &mut VmState, code: CodeRef, num_regs: u16) -> Result<usize, VmError> {
    debug_assert_eq!(num_regs, code.num_regs);
    state.check_stack_room(num_regs)?;
    state.push_frame(code, CallFrame::NO_CLOSURE, 0)
}

/// The one-instruction code object every wind step's frame runs.
///
/// # State contract
///
/// Returns loaded/cached stub code via runtime_stub. Changes only the code
/// store/cache; no frame is pushed and no Scheme code runs.
fn wind_jump_stub(state: &mut VmState) -> Result<CodeRef, VmError> {
    runtime_stub(
        state,
        |s| s.wind_jump_code,
        |s, id| s.wind_jump_code = Some(id),
        "wind-jump",
        || vec![Instruction::ResumeWindJump],
        wind_step::NUM_REGS,
    )
}

/// The registers of the stub frame the **value** form of `dynamic-wind` runs
/// in — its three thunks, its body's value, and one slot for the two thunks
/// whose values are discarded. See [`value_wind_stub`].
mod value_wind {
    /// The before-thunk.
    pub(super) const BEFORE: u16 = 0;
    /// The body thunk.
    pub(super) const BODY: u16 = 1;
    /// The after-thunk.
    pub(super) const AFTER: u16 = 2;
    /// The body's value, which is the call's value. Held across the
    /// after-thunk, so it cannot share a slot with it.
    pub(super) const RESULT: u16 = 3;
    /// Where the before- and after-thunks return. Their values are discarded,
    /// but `Return` needs a slot to write into.
    pub(super) const DISCARD: u16 = 4;
    /// Window size of the stub frame.
    pub(super) const NUM_REGS: u16 = 5;
}

/// The code object the value form of `dynamic-wind` runs — the six
/// instructions `pass5_codegen` emits for head position, in a frame of their
/// own because there is no call site to emit them into.
///
/// **Kept in step by hand with `pass5_codegen.rs`'s `dynamic-wind` case**,
/// which is the price of the two entry points; a change to one is a change to
/// the other, and each names the other so an editor of either finds it. The
/// two are not textually identical and are not meant to be: pass 5 emits
/// `Return` only in tail position and lets the discarded thunk results land in
/// `expr.dst` and the before-thunk's own register, where a frame of its own
/// can afford a dedicated slot and always returns. The *order and identity* of
/// the instructions is what has to match, because that is what the two forms
/// agreeing depends on.
///
/// The point is not to save the nested Rust loop but to make this call's
/// remaining obligations *resumable*. A continuation captured in the body
/// restores the VM's frames, and this frame's pc is one of them, so a
/// re-entry that returns through here still pops the record, still runs this
/// call's own after-thunk, and still delivers the body's value to the caller
/// — none of which a Rust frame abandoned by the jump could do (issue #157).
///
/// Built by [`runtime_stub`], like [`wind_jump_stub`] and for the reasons
/// stated there.
///
/// # State contract
///
/// Returns loaded/cached stub code via runtime_stub. Changes only the code
/// store/cache; no frame is pushed and no Scheme code runs.
fn value_wind_stub(state: &mut VmState) -> Result<CodeRef, VmError> {
    let instructions = || {
        vec![
            Instruction::Call {
                func: value_wind::BEFORE,
                args: vec![],
                dst: value_wind::DISCARD,
            },
            Instruction::PushWind {
                before: value_wind::BEFORE,
                after: value_wind::AFTER,
            },
            Instruction::Call {
                func: value_wind::BODY,
                args: vec![],
                dst: value_wind::RESULT,
            },
            // Pops the record; the after-thunk is the `Call` that follows, so
            // that a jump out of *it* no longer sees this extent as entered.
            Instruction::PopWind,
            Instruction::Call {
                func: value_wind::AFTER,
                args: vec![],
                dst: value_wind::DISCARD,
            },
            Instruction::Return {
                val: value_wind::RESULT,
            },
        ]
    };
    runtime_stub(
        state,
        |s| s.value_wind_code,
        |s, id| s.value_wind_code = Some(id),
        "dynamic-wind",
        instructions,
        value_wind::NUM_REGS,
    )
}

/// The registers of the stub frame the **value** form of `call-with-values`
/// runs in. See [`value_cwv_stub`].
mod value_cwv {
    /// The producer thunk.
    pub(super) const PRODUCER: u16 = 0;
    /// The consumer.
    pub(super) const CONSUMER: u16 = 1;
    /// What the producer returned: one value, or a `#<values>` object.
    pub(super) const PRODUCED: u16 = 2;
    /// Window size of the stub frame.
    pub(super) const NUM_REGS: u16 = 3;
}

/// The code object the value form of `call-with-values` runs — the two
/// instructions `pass5_codegen` emits for it in tail position, in a frame of
/// their own, as [`value_wind_stub`] is for `dynamic-wind`.
///
/// The tail form, so the consumer replaces this frame and returns straight
/// to the call's destination, as a tail call's callee does: a closure takes
/// over the frame's window, and a primitive or parameter runs with the frame
/// still on the stack and pops it on return (`tail_call_value`, #420). So a
/// continuation captured in a primitive consumer's callback holds this frame
/// suspended past its last instruction, and re-entered after the primitive
/// has returned it stops there with a `PC out of bounds` error. The
/// procedures that call back into the program are Scheme since #471, or run
/// the callee as a frame (`force`, #476; a parameter's converter, #478;
/// `eval`'s code, #477), so no consumer leaves it that way any more.
///
/// # State contract
///
/// Returns loaded/cached stub code via runtime_stub. Changes only the code
/// store/cache; no frame is pushed and no Scheme code runs.
fn value_cwv_stub(state: &mut VmState) -> Result<CodeRef, VmError> {
    let instructions = || {
        vec![
            Instruction::Call {
                func: value_cwv::PRODUCER,
                args: vec![],
                dst: value_cwv::PRODUCED,
            },
            Instruction::TailCallWithValues {
                consumer: value_cwv::CONSUMER,
                producer_result: value_cwv::PRODUCED,
            },
        ]
    };
    runtime_stub(
        state,
        |s| s.value_cwv_code,
        |s, id| s.value_cwv_code = Some(id),
        "call-with-values",
        instructions,
        value_cwv::NUM_REGS,
    )
}

/// The registers of the stub frame a resumable primitive's call or
/// collection runs in. See [`resume_stub`], [`collect_stub`] and
/// [`Instruction::ResumePrimitive`].
pub(super) mod resume_step {
    /// The primitive's registry index, as a fixnum.
    pub(in crate::runtime) const INDEX: u16 = 0;
    /// The state the primitive asked to keep across the call.
    pub(in crate::runtime) const STATE: u16 = 1;
    /// The procedure the primitive asked to call.
    pub(in crate::runtime) const CALLEE: u16 = 2;
    /// What the call returned (or, for a collection, whether it ran), and
    /// then the value the frame returns.
    pub(in crate::runtime) const RESULT: u16 = 3;
    /// `#t` while CALLEE is the descriptor of the unit a `Step::Eval`
    /// compiled, which the frame enters with no closure (decision D4 on
    /// #782) and `ResumePrimitive` releases when the call has returned,
    /// unless it escaped (#943); in the variant that loads
    /// ([`super::load_stub`]), where CALLEE is the library's name, the load's
    /// own mark ([`in_flight`]) while the load runs and [`LOAD_RETURNED`]
    /// once it has returned.
    pub(in crate::runtime) const EVAL: u16 = 4;
    /// [`EVAL`] while the load of the variant that loads runs, the load's
    /// own: a negative fixnum made of the id of the re-entry boundary the
    /// load runs in, which names one load for the life of the machine. A
    /// continuation captured in the library's body holds it, and finds it
    /// when it is re-entered after the load (#779); the load, when it
    /// returns, finds it only in its own frame.
    pub(in crate::runtime) fn in_flight(boundary: u64) -> super::TaggedValue {
        super::TaggedValue::fixnum(-1 - boundary as i64)
    }
    /// Whether [`EVAL`] holds a load's in-flight mark.
    pub(in crate::runtime) fn is_in_flight(marker: super::TaggedValue) -> bool {
        marker.as_fixnum().is_some_and(|mark| mark < 0)
    }
    /// [`EVAL`] once that load has returned, its outcome on
    /// `VmState::pending_load` for the `ResumePrimitive` after it.
    pub(in crate::runtime) const LOAD_RETURNED: i64 = 2;
    /// The call's arguments, one to a register — or, past
    /// [`INLINE_ARGS`] of them, all of them as a list, for `Apply`.
    pub(in crate::runtime) const ARGS: u16 = 5;
    /// The most arguments a stub passes in registers: a converter takes one,
    /// and a list costs an allocation and a spread on every call.
    pub(in crate::runtime) const INLINE_ARGS: usize = 3;
    /// The variant that collects ([`super::collect_stub`]), after the call
    /// variants.
    pub(in crate::runtime) const COLLECT: usize = INLINE_ARGS + 2;
    /// The same, for a read's idle collection (5e.6, #1057).
    pub(in crate::runtime) const IDLE: usize = COLLECT + 1;
    /// The same, for the room a large request needs (5e.8, #1057).
    pub(in crate::runtime) const ROOM: usize = IDLE + 1;
    /// The same, for a capture's ([`super::capture_stub`]).
    pub(in crate::runtime) const CAPTURE: usize = ROOM + 1;
    /// The variant that loads a library ([`super::load_stub`], #947).
    pub(in crate::runtime) const LOAD: usize = CAPTURE + 1;
    /// One stub per argument count up to [`INLINE_ARGS`], one for more, four
    /// that collect, and one that loads.
    pub(crate) const VARIANTS: usize = LOAD + 1;
    /// Window size of the stub frame, the same for every variant, so that a
    /// frame can change variant between calls.
    pub(in crate::runtime) const NUM_REGS: u16 = ARGS + INLINE_ARGS as u16;
}

/// The code object a resumable primitive's call of `argc` arguments runs in:
/// `Call callee(args…)` / `ResumePrimitive` / `Return`, or with more than
/// [`resume_step::INLINE_ARGS`] arguments `Apply callee args` over a list. A
/// frame of the machine rather than a Rust call, so a continuation captured
/// in the call carries the rest of the primitive (#478); `force_stub` is the
/// same shape for `force`.
///
/// # State contract
///
/// Returns loaded/cached stub code via runtime_stub. Changes only the code
/// store/cache; no frame is pushed and no Scheme code runs.
fn resume_stub(state: &mut VmState, argc: usize) -> Result<CodeRef, VmError> {
    let variant = argc.min(resume_step::INLINE_ARGS + 1);
    let instructions = move || {
        let call = if argc <= resume_step::INLINE_ARGS {
            Instruction::Call {
                func: resume_step::CALLEE,
                args: (0..argc as u16).map(|i| resume_step::ARGS + i).collect(),
                dst: resume_step::RESULT,
            }
        } else {
            Instruction::Apply {
                func: resume_step::CALLEE,
                args: vec![resume_step::ARGS],
                dst: resume_step::RESULT,
            }
        };
        vec![
            call,
            Instruction::ResumePrimitive,
            Instruction::Return {
                val: resume_step::RESULT,
            },
        ]
    };
    runtime_stub(
        state,
        move |s| s.resume_codes[variant],
        move |s, id| s.resume_codes[variant] = Some(id),
        "resume-primitive",
        instructions,
        resume_step::NUM_REGS,
    )
}

/// The code object a resumable primitive's collection runs in
/// ([`patina_primitives::Step::Collect`], #639): `CollectAtCall` /
/// `ResumePrimitive` / `Return`. The frame suspends the caller at the call's
/// return pc and holds the primitive's state while the collection runs, so a
/// primitive that collects and then tries again (#607) keeps its arguments
/// rooted here; the value goes to the caller when the primitive is resumed
/// and done. A read that is about to wait has a variant of its own for its
/// idle collection, and a primitive about to make something large one for the
/// room it needs; each is called again from the arguments its frame holds
/// (`patina_primitives::call_again_step`; 5e.6, 5e.8, #1057).
///
/// # State contract
///
/// Returns loaded/cached stub code via runtime_stub. Changes only the code
/// store/cache; no frame is pushed and no Scheme code runs.
fn collect_stub(state: &mut VmState, at: AtCall) -> Result<CodeRef, VmError> {
    let variant = match at {
        AtCall::Asked(CollectKind::Major) => resume_step::COLLECT,
        AtCall::Idle => resume_step::IDLE,
        AtCall::Room => resume_step::ROOM,
    };
    runtime_stub(
        state,
        move |s| s.resume_codes[variant],
        move |s, id| s.resume_codes[variant] = Some(id),
        "collect-at-call",
        move || {
            vec![
                Instruction::CollectAtCall { at },
                Instruction::ResumePrimitive,
                Instruction::Return {
                    val: resume_step::RESULT,
                },
            ]
        },
        resume_step::NUM_REGS,
    )
}

/// The code object that collects for the room a capture needs, and then makes
/// the capture's call again (5e.8, #1057): `CollectAtCall` / `TailApply`. By a
/// tail call, so that the stack captured is the one the program made.
///
/// # State contract
///
/// Returns loaded/cached stub code via runtime_stub. Changes only the code
/// store/cache; no frame is pushed and no Scheme code runs.
fn capture_stub(state: &mut VmState) -> Result<CodeRef, VmError> {
    runtime_stub(
        state,
        |s| s.resume_codes[resume_step::CAPTURE],
        |s, id| s.resume_codes[resume_step::CAPTURE] = Some(id),
        "collect-for-capture",
        || {
            vec![
                Instruction::CollectAtCall { at: AtCall::Room },
                Instruction::TailApply {
                    func: resume_step::CALLEE,
                    args: vec![resume_step::ARGS],
                },
            ]
        },
        resume_step::NUM_REGS,
    )
}

/// The names of the two primitives that capture: its own, and qualified.
const CALL_CC: (&str, &str) = (
    "call-with-current-continuation",
    "patina.internal.control/call-with-current-continuation",
);
const CALL_COMPOSABLE: (&str, &str) = (
    "call-with-composable-continuation",
    "patina.internal.control/call-with-composable-continuation",
);

/// What a control primitive that captures does first (5e.8, #1057): if the
/// heap has no room for a copy of the stack above `from`, have it collect,
/// and then call the primitive named `name` on `args` again, from
/// [`capture_stub`]'s frame. Answers whether that is what happens. The copy
/// may take what the heap keeps in reserve for the allocation before a safe
/// point: the procedure it is made for is entered through one.
///
/// # State contract
///
/// Requires the frame the call's value is for on top. Where it answers false
/// nothing has changed; otherwise it has allocated a list and pushed one
/// frame returning to `dst`.
#[inline]
fn collects_before_capture(
    state: &mut VmState,
    from: Depth,
    (name, qualified_name): (&'static str, &str),
    args: &[TaggedValue],
    dst: u16,
) -> Result<bool, VmError> {
    let words = state.execution.stack().words_above(from.bytes());
    let room = state.heap().borrow().room_for(words * size_of::<u64>());
    match room {
        Room::Enough => return Ok(false),
        Room::None => return Err(state.heap_exhausted()),
        Room::AfterCollection => {}
    }
    let code = capture_stub(state)?;
    state.check_stack_room(code.num_regs)?;
    let base = state.push_frame(code, CallFrame::NO_CLOSURE, dst)?;
    let (callee, args) = {
        let heap = state.heap().borrow();
        // The primitive's own arity says no more than the machine checks.
        let any = patina_core::procedure::Arity::Min(0);
        (
            heap.shared_primitive(name, any, qualified_name, None),
            heap.list_from_iter(args.iter().copied()),
        )
    };
    state.execution.set_top(base, resume_step::CALLEE, callee);
    state.execution.set_top(base, resume_step::ARGS, args);
    Ok(true)
}

/// The code object a built-in primitive's load runs in
/// ([`patina_primitives::BuiltinStep::LoadLibrary`], #947):
/// `LoadLibraryAtCall` / `ResumePrimitive` / `Return`. The frame suspends
/// the caller at the call's return pc and holds the primitive's state, and
/// the library's name in its `CALLEE` register, while the load runs; the
/// value goes to the caller when the primitive is resumed and done. Unlike
/// [`collect_stub`]'s, its instruction clears nothing of the caller: a
/// continuation captured in the body and re-entered after the load reads the
/// call's destination as it was (`resume_primitive`, #779).
///
/// # State contract
///
/// Returns loaded/cached stub code via runtime_stub. Changes only the code
/// store/cache; no frame is pushed and no Scheme code runs.
fn load_stub(state: &mut VmState) -> Result<CodeRef, VmError> {
    runtime_stub(
        state,
        |s| s.resume_codes[resume_step::LOAD],
        |s, id| s.resume_codes[resume_step::LOAD] = Some(id),
        "load-at-call",
        || {
            vec![
                Instruction::LoadLibraryAtCall,
                Instruction::ResumePrimitive,
                // At `LOAD_STUB_RETURN_PC`.
                Instruction::Return {
                    val: resume_step::RESULT,
                },
            ]
        },
        resume_step::NUM_REGS,
    )
}

/// The pc of [`load_stub`]'s `Return`, past its `ResumePrimitive`.
const LOAD_STUB_RETURN_PC: usize = 2;

/// The pc [`load_stub`]'s frame is suspended at while its
/// `LoadLibraryAtCall` runs: past the instruction, at the
/// `ResumePrimitive`. The pc a lent driver's loads collect above
/// (`vm_state::lend_for_load`, #948).
pub(super) const LOAD_STUB_LOAD_PC: usize = LOAD_STUB_RETURN_PC - 1;

/// The stub variant for `work`: [`resume_stub`]'s for a call of its argument
/// count, [`collect_stub`] or [`load_stub`].
///
/// # State contract
///
/// As `resume_stub`: changes only the code store/cache.
fn stub_for(state: &mut VmState, work: &StubWork) -> Result<CodeRef, VmError> {
    match work {
        StubWork::Call { args, .. } => resume_stub(state, args.len()),
        StubWork::Collect(at) => collect_stub(state, *at),
        StubWork::Load { .. } => load_stub(state),
    }
}

/// Put the work a primitive is suspended for, and the state kept across it,
/// into the stub frame at `base`, as [`stub_for`]'s variant reads them.
///
/// # State contract
///
/// Requires the stub frame on top at `base`. Writes its call registers, and
/// allocates a list past the inline count; calls no Scheme. A `Step::Eval`'s
/// window (`StubWork::Call`'s `eval`) closes once its unit's descriptor is
/// in the `CALLEE` register, which roots it from there on.
fn set_suspension(state: &mut VmState, base: usize, suspension: Suspension) {
    let Suspension { work, kept } = suspension;
    state.execution.set_top(base, resume_step::STATE, kept);
    match work {
        StubWork::Call { callee, args, eval } => {
            let is_eval = eval.is_some();
            if is_eval {
                poll_in_window(state, switches::poll_before_callee_write());
            }
            state.execution.set_top(base, resume_step::CALLEE, callee);
            drop(eval);
            state
                .execution
                .set_top(base, resume_step::EVAL, TaggedValue::boolean(is_eval));
            if args.len() <= resume_step::INLINE_ARGS {
                for (i, arg) in args.into_iter().enumerate() {
                    state
                        .execution
                        .set_top(base, resume_step::ARGS + i as u16, arg);
                }
            } else {
                let list = state.heap().borrow().list_from_iter(args);
                state.execution.set_top(base, resume_step::ARGS, list);
            }
        }
        StubWork::Collect(_) => {
            // Nothing to call. The push or the restart has filled the
            // callee, argument and result registers (#714), so a frame
            // going round again keeps nothing of the last call alive through
            // the collection; until then it cleared them here.
            state
                .execution
                .set_top(base, resume_step::EVAL, TaggedValue::FALSE);
        }
        StubWork::Load { name } => {
            // The name `LoadLibraryAtCall` reads, and no load in flight yet.
            state.execution.set_top(base, resume_step::CALLEE, name);
            state
                .execution
                .set_top(base, resume_step::EVAL, TaggedValue::FALSE);
        }
    }
}

/// Deliver first (#639): before `resume_stub`'s frame on top collects, clear
/// the register the primitive's value goes to. A liveness map keeps a call's
/// destination as a root from the call on, for the value or continuation
/// that will arrive there (`written_register`), so until something is
/// delivered it would keep whatever it held before the call alive through the
/// collection. `(gc)`'s value is unspecified, so this delivers it; a
/// primitive that goes on after the collection delivers its own value over
/// this when it is done. Nothing reads the register before then: the call
/// has not returned, and a continuation that re-enters the frame restores
/// its registers from its own snapshot.
///
/// Nothing is cleared when the frame returns out of this loop rather than
/// into a frame it runs (`Return` at `exit_depth`): its value then goes to
/// the loop's Rust caller, and the frame below belongs to another loop.
///
/// # State contract
///
/// Requires the stub frame on top. Writes one register of the frame below it
/// when that frame is this loop's; changes no frame and calls no Scheme.
pub(super) fn deliver_before_collecting(state: &mut VmState, exit_depth: Depth) {
    // The frame below the stub is this loop's when the stub sits above the
    // loop's exit depth.
    if state.execution.top_frame_depth() <= exit_depth {
        return;
    }
    if !state.execution.has_caller() {
        return;
    }
    let Some(stub) = state.execution.top_frame() else {
        return;
    };
    let return_reg = stub.return_reg;
    // A stub with no destination has no register to clear, and one whose
    // callback's primitive is gone is refused where its own value is
    // delivered (`DeadReturn`), not here.
    state
        .execution
        .clear_destination(ReturnFrame::Caller, return_reg, TaggedValue::UNSPECIFIED);
}

/// The registry index of `prim`, if this machine may have to suspend its
/// call (`PrimitiveRegistry::may_suspend`): a resumable primitive, a read, or
/// one that may make something large.
fn suspendable_index(state: &VmState, prim: &Procedure) -> Option<usize> {
    let Procedure::Primitive {
        qualified_name,
        registry_index,
        ..
    } = prim;
    let registry = state.primitive_registry();
    let index = registry.resolve_index_cached(qualified_name, registry_index)?;
    registry.may_suspend(index).then_some(index)
}

/// `%parameter-set!`'s registry index when `(func_val arg)` is setting a
/// parameter object: the backends dispatch that call to it, so a converter is
/// a call the machine makes (#478).
fn parameter_set_call(
    state: &VmState,
    func_val: TaggedValue,
    args: &[TaggedValue],
) -> Option<usize> {
    if args.len() != 1 || !state.heap().borrow().is_parameter(func_val) {
        return None;
    }
    state.parameter_set()
}

/// `display` of a word on the VM's heap, for an error message: the word
/// crosses into a context as a host's does (`NoGcScope::cross`), and the
/// datum writer writes it there (#706).
fn display_word(heap: &SharedHeap, tv: TaggedValue) -> String {
    patina_core::NoGcScope::cross(heap, [tv], |cx, [v]| {
        patina_primitives::primitives::io::datum_writer::format_display(cx, v)
    })
}

/// A primitive's error as the VM raises it (#744). Out of line and cold: it
/// runs only when a primitive fails, and its clone of the error sat in the
/// primitive call's hot path otherwise.
#[cold]
#[inline(never)]
fn eval_to_vm_error(e: patina_primitives::EvalError) -> VmError {
    let diagnostic = e.diagnostic();
    VmError::Primitive(Box::new(e.without_diagnostic().clone())).with_diagnostic(diagnostic)
}

/// A resumable primitive's step as this machine takes it: a value, or work
/// for `resume_stub`'s frame to do before the primitive resumes — a call
/// (`Step::Eval`'s datum compiled into a unit linked in the environment,
/// [`eval_closure`], whose top code the frame enters with no closure), or a
/// collection.
enum VmStep {
    Done(TaggedValue),
    Suspend(Suspension),
}

/// What a resumable primitive is suspended for, in `resume_stub`'s frame,
/// and the state it keeps meanwhile.
struct Suspension {
    work: StubWork,
    /// The primitive's state, kept across the work.
    kept: TaggedValue,
}

/// The work a stub frame does for a suspended primitive.
enum StubWork {
    /// Call `callee` with `args` ([`resume_stub`]).
    Call {
        callee: TaggedValue,
        args: TaggedCallArgs,
        /// For a `Step::Eval`'s unit ([`resume_step::EVAL`]), the window it
        /// was loaded under ([`EvalCallee`]), which covers its descriptor,
        /// rooted nowhere, until `set_suspension` writes it into the
        /// `CALLEE` register (#836); `None` for any other callee.
        eval: Option<AssertNoGc>,
    },
    /// Collect at the call ([`collect_stub`], #639).
    Collect(AtCall),
    /// Load the library named `name`, a list of strings
    /// ([`patina_primitives::library_name_value`]), at the call
    /// ([`load_stub`], #947).
    Load { name: TaggedValue },
}

/// The primitive's `step`, or its error, as a [`VmStep`].
///
/// # State contract
///
/// For `Step::Eval`, expands, compiles and loads the datum, which can load
/// libraries and so run their bodies, across a re-entry boundary; an escape
/// out of one is returned as the sentinel. Leaves no frame pushed.
fn vm_step(
    state: &mut VmState,
    step: Result<TaggedBuiltinStep, patina_primitives::EvalError>,
) -> Result<VmStep, VmError> {
    Ok(match step.map_err(eval_to_vm_error)? {
        TaggedBuiltinStep::Done(value) => VmStep::Done(value),
        TaggedBuiltinStep::LoadLibrary { name, state: kept } => VmStep::Suspend(Suspension {
            work: StubWork::Load { name },
            kept,
        }),
        TaggedBuiltinStep::Call {
            callee,
            args,
            state: kept,
        } => VmStep::Suspend(Suspension {
            work: StubWork::Call {
                callee,
                args,
                eval: None,
            },
            kept,
        }),
        TaggedBuiltinStep::Collect { at, state: kept } => VmStep::Suspend(Suspension {
            work: StubWork::Collect(at),
            kept,
        }),
        TaggedBuiltinStep::Eval {
            expr,
            env,
            state: kept,
        } => {
            // A re-entry boundary: an `import` loads its libraries here, and
            // a raise in a library body can reach a handler of the program's
            // that escapes. The frames every caller is about to push onto or
            // rewrite are then gone (#482).
            let depth_before = state.execution.depth();
            #[expect(
                clippy::disallowed_methods,
                reason = "[cx] holds `kept`, the primitive's state, and the step's `env` across \
                          the datum's expansion, which loads libraries and runs their bodies; the \
                          caller holds the primitive's arguments. Guarded on the data: the \
                          expansion runs in a context (`NoGcScope::cross`), beneath which nothing \
                          collects, and each library body the expansion loads is its registry \
                          entry's, and runs on a nested entry with no driver, and the compile and \
                          `load_unit` after it run no \
                          Scheme, and the unit's window (`EvalCallee`, then `StubWork::Call`'s \
                          `eval`) asserts it to the `CALLEE` write. The cross's scope keeps the \
                          depth above 0 for the whole expansion, and a collection needs depth 0, \
                          so no loop the load starts collects, whatever driver it holds: this is \
                          point C, an import met mid-form, which PRD/GC_PRD.md §11.3 keeps \
                          deferred for good, and not the load step a stub frame's instruction \
                          makes, the one nested loop Q3 lets collect (#782, #948)"
            )]
            let EvalCallee { callee, window } = across_reentry(
                state,
                depth_before,
                |s| eval_closure(s, expr, &env),
                |_| TaggedValue::UNSPECIFIED,
            )
            .map_err(Reentry::into_vm_error)?;
            VmStep::Suspend(Suspension {
                work: StubWork::Call {
                    callee,
                    args: TaggedCallArgs::new(),
                    eval: Some(window),
                },
                kept,
            })
        }
    })
}

/// Start the resumable primitive at `index` on `args`, for a call whose value
/// goes to `dst`: deliver it there if the primitive is done at once, or push
/// `resume_stub`'s frame to make the call it asks for.
///
/// # State contract
///
/// Requires a live caller with a valid dst slot. Runs the primitive's Rust
/// first half; on a call, pushes one frame returning to dst. Calls no Scheme.
fn start_resumable(
    state: &mut VmState,
    index: usize,
    args: &[TaggedValue],
    dst: u16,
) -> Result<(), VmError> {
    let registry = Rc::clone(state.primitive_registry());
    let ctx = VmApplyContext {
        state: state as *mut VmState,
    };
    match vm_step(state, registry.start(index, args, &ctx))? {
        VmStep::Done(value) => state.execution.return_into(ReturnFrame::Top, dst, value)?,
        VmStep::Suspend(suspension) => push_resume_frame(state, index, suspension, dst)?,
    }
    Ok(())
}

/// [`start_resumable`] for a call in tail position: the primitive runs with
/// the calling frame still on the stack, then the frame is popped and the
/// value delivered to its caller, or `resume_stub`'s frame replaces it.
/// Returns `Some(value)` when the enclosing loop must exit with `value`, as
/// [`tail_call_value`] does.
///
/// # State contract
///
/// Requires a live tail-call frame above its caller and the driver exit
/// depth. Pops that frame; may push the stub frame in its place. Calls no
/// Scheme.
fn tail_start_resumable(
    state: &mut VmState,
    index: usize,
    args: &[TaggedValue],
    exit_depth: Depth,
) -> Result<Option<TaggedValue>, VmError> {
    let registry = Rc::clone(state.primitive_registry());
    let ctx = VmApplyContext {
        state: state as *mut VmState,
    };
    // Taken, `Step::Eval`'s expansion included, before the frame is popped:
    // the expander can load a library, which runs code of its own.
    let step = vm_step(state, registry.start(index, args, &ctx))?;
    let frame = state.execution.pop_frame();
    let return_reg = frame.return_reg;

    match step {
        VmStep::Done(value) => {
            if state.execution.depth() == exit_depth {
                return Ok(Some(value));
            }
            state
                .execution
                .return_into(ReturnFrame::Top, return_reg, value)?;
            // The popped frame's extents close now, as after `Return`.
            pop_resolved_extents(state, exit_depth);
        }
        VmStep::Suspend(suspension) => push_resume_frame(state, index, suspension, return_reg)?,
    }
    Ok(None)
}

/// Push `resume_stub`'s frame for the resumable primitive at `index`, to do
/// the work it is suspended for and resume it with what that answers; the
/// frame returns the primitive's value to `return_reg` of the frame below.
///
/// # State contract
///
/// Requires the frame the value is for on top. Allocates the argument list
/// and pushes one frame; calls no Scheme. A collection runs later, at the
/// frame's `CollectAtCall`.
fn push_resume_frame(
    state: &mut VmState,
    index: usize,
    suspension: Suspension,
    return_reg: u16,
) -> Result<(), VmError> {
    let code = stub_for(state, &suspension.work)?;
    state.check_stack_room(code.num_regs)?;
    let base = state.push_frame(code, CallFrame::NO_CLOSURE, return_reg)?;

    state
        .execution
        .set_top(base, resume_step::INDEX, TaggedValue::fixnum(index as i64));
    set_suspension(state, base, suspension);
    Ok(())
}

/// A resumable primitive's call has returned into `resume_stub`'s frame at
/// `base`: resume the primitive; see [`Instruction::ResumePrimitive`].
///
/// # State contract
///
/// Requires the stub frame on top at `base`. Runs the primitive's Rust
/// continuation; writes the RESULT register, or the call registers and pc.
pub(super) fn resume_primitive(state: &mut VmState, base: usize) -> Result<(), VmError> {
    let marker = state.reg_at(base, resume_step::EVAL);
    if resume_step::is_in_flight(marker) {
        return reenter_after_the_load(state, base);
    }
    let index = state
        .reg_at(base, resume_step::INDEX)
        .as_fixnum()
        .ok_or_else(|| VmError::Runtime {
            message: "resume-primitive: malformed stub frame".into(),
        })? as usize;
    if state.reg_at(base, resume_step::EVAL) == TaggedValue::TRUE {
        // An `eval`'s unit is let go as soon as its call has returned,
        // unless it escaped (#943, decision D4 on #782), as a form's is when
        // its run ends. Its descriptor leaves the register first, so that a
        // released one is held by nothing; a re-entry finds the escaped
        // unit's, and the release passes over it.
        let desc = state.reg_at(base, resume_step::CALLEE);
        state
            .execution
            .set_top(base, resume_step::CALLEE, TaggedValue::FALSE);
        let unit = state.heap().borrow().vm_code_parts(desc).map(|p| p.unit);
        if let Some(unit) = unit {
            state.release_unit_if_unescaped(CodeObjectId(unit));
        }
    }
    let kept = state.reg_at(base, resume_step::STATE);
    // After a load, `RESULT` was never written: the outcome is the
    // primitive's to take, once.
    let loaded = if marker == TaggedValue::fixnum(resume_step::LOAD_RETURNED) {
        Some(state.pending_load.take().ok_or_else(|| VmError::Runtime {
            message: "resume-primitive: a load left no outcome".into(),
        })?)
    } else {
        None
    };
    let result = match loaded {
        Some(_) => TaggedValue::UNSPECIFIED,
        None => state.reg_at(base, resume_step::RESULT),
    };
    let registry = Rc::clone(state.primitive_registry());
    let ctx = VmApplyContext {
        state: state as *mut VmState,
    };
    // The stub awaits the primitive's answer, which may come after nested
    // loops ran above it (#904).
    state.execution.mark_awaiting();
    let step = match loaded {
        Some(outcome) => registry.resume_loaded(index, kept, outcome, &ctx),
        None => registry.resume(index, kept, result, &ctx),
    };
    take_step(state, base, step)?;
    Ok(())
}

/// What a resumed primitive answered, taken in the stub frame at `base`: its
/// value written to `RESULT`, for the frame's `Return` (answers `true`), or
/// the frame restarted in the variant for the work it is suspended for next
/// (answers `false`).
///
/// # State contract
///
/// Requires the stub frame on top at `base`, awaiting. Writes `RESULT`, or
/// restarts the frame and writes its operands; calls no Scheme.
fn take_step(
    state: &mut VmState,
    base: usize,
    step: Result<TaggedBuiltinStep, patina_primitives::EvalError>,
) -> Result<bool, VmError> {
    match vm_step(state, step)? {
        // The primitive's second half can call back, and a `Step::Eval`'s
        // expansion load libraries, on nested loops above this frame.
        VmStep::Done(value) => {
            state
                .execution
                .return_into(ReturnFrame::TopAt(base), resume_step::RESULT, value)?;
            Ok(true)
        }
        VmStep::Suspend(suspension) => {
            // Round again from the top, in the variant for this call's
            // argument count, or the one that collects; the loop picks up a
            // changed code object. Restarted before its operands are
            // written, so that they are the next round's own (`set_top`,
            // #904); `set_suspension` reads neither the pc nor the code. The
            // primitive's index carries over, and every other register is
            // filled (#714): a round with fewer arguments, or one that
            // collects, keeps nothing of the last call.
            let code = stub_for(state, &suspension.work)?;
            state.execution.restart_stub(code, resume_step::STATE);
            set_suspension(state, base, suspension);
            Ok(false)
        }
    }
}

/// `LoadLibraryAtCall` in [`load_stub`]'s frame at `base`: load the library
/// the frame's `CALLEE` register names, and leave its outcome for the
/// `ResumePrimitive` after it ([`Instruction::LoadLibraryAtCall`], #947).
///
/// The primitive's state is in the frame, and the primitive's frame is the
/// machine's while the library's body runs; this holds the name, as
/// strings, and the frame's index and a handle on its state word, which it
/// reads only where the frame is not on top when the load returns (a failed
/// body, a displaced load). The load is the machine's own
/// (`vm_load_library`), run with the dispatching loop's driver, which this
/// instruction lends it ([`lend_for_load`], #948): its body forms run on
/// loops that may collect, beneath this frame, suspended at the pc past
/// this instruction, whose map keeps its every register, and the frames
/// beneath it at their calls' return pcs. A dispatching loop with no driver,
/// a nested loop's, has none to lend, and the load stays deferred beneath
/// that loop's scope.
///
/// The frame's `EVAL` register holds the load's own in-flight mark until it
/// returns, so that a continuation captured in the body, which holds the
/// frame as it is then, is told apart when it is re-entered after the load
/// ([`reenter_after_the_load`]), and so that the load delivers its outcome
/// only into its own frame ([`is_this_load`]). The caller's destination
/// register is left as it is: a re-entry reads it.
///
/// # State contract
///
/// Requires the stub frame on top at `base`. Runs library bodies on nested
/// loops above the frame, across a re-entry boundary; an escape out of one
/// is returned as the sentinel, with the value parked. On a return, the stub
/// frame is on top again and `VmState::pending_load` holds the outcome. A
/// failed body's frames are dropped where the primitive goes on without the
/// library, which is resumed here, and raised over otherwise; where another
/// call's frames have taken the stub's place, the sentinel is returned, or
/// the primitive's error ([`finish_displaced_load`]).
pub(super) fn load_at_call(state: &mut VmState, base: usize) -> Result<(), VmError> {
    let name_word = state.reg_at(base, resume_step::CALLEE);
    let name =
        patina_primitives::library_name_of(&state.heap().borrow(), name_word).ok_or_else(|| {
            VmError::Runtime {
                message: "load-at-call: malformed library name".into(),
            }
        })?;
    // This load's own in-flight mark: the id of the boundary `across_reentry`
    // opens for it, which no other boundary takes.
    let in_flight = resume_step::in_flight(state.next_reentry);
    state.execution.set_top(base, resume_step::EVAL, in_flight);
    // The stub awaits the load's outcome, which comes after nested loops ran
    // above it (#904).
    state.execution.mark_awaiting();
    let depth_before = state.execution.depth();
    let handlers_before = state.execution.handlers().len();
    let prompts_before = state.execution.prompts().len();
    // What finishing the call needs if a continuation re-entered during the
    // load takes the frame's place ([`finish_displaced_load`]), or the body
    // fails beneath its frames. Where the load is lent the driver, the state
    // word is held by a handle, which roots it across the load's collections
    // (#948): on the displaced path the stub frame that held it is gone, and
    // the handle is its only place. Where it is not, the load is deferred
    // beneath the dispatching loop's scope, and the raw copy is enough.
    let kept = state.reg_at(base, resume_step::STATE);
    let lends = would_lend(state) && !switches::unrooted_load_copy();
    let call = DisplacedCall {
        index: state.reg_at(base, resume_step::INDEX),
        kept: lends.then(|| state.heap().borrow().hold(kept)),
        unrooted: kept,
        dst: state
            .execution
            .top_frame()
            .map_or(CallFrame::NO_RETURN, |frame| frame.return_reg),
        caller_base: state
            .execution
            .frames()
            .nth(1)
            .map(|frame| frame.register_base),
    };
    let loaded = lend_for_load(state, base, |state, lent| {
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][stub-lent][machine][rooted] the state is in the machine: the \
                      primitive's state is in the stub frame, suspended at the pc past this \
                      instruction, whose map keeps its every register, and the frame is read \
                      again from the machine; this frame holds `name`, as strings, and `call`, \
                      the stub's index (a fixnum) and a handle on its state word, which roots \
                      it, for a load whose frame a continuation displaces or whose body fails. \
                      The load runs with the driver this instruction lends (Q3 on #782, #948), \
                      and may collect; beneath a dispatching loop with no driver it is deferred \
                      by that loop's scope"
        )]
        across_reentry(
            state,
            depth_before,
            |s| {
                vm_load_library(s, &name, lent).map_err(|e| {
                    VmError::Runtime {
                        message: e.to_string(),
                    }
                    .with_diagnostic(e.diagnostic())
                })
            },
            |_| TaggedValue::UNSPECIFIED,
        )
    });
    // The outcome as the primitive took it when it loaded from Rust
    // (`VmApplyContext::load_scheme_library`): a failure as the internal
    // error carrying the loader's message and diagnostic.
    let outcome = match loaded {
        Ok(library) => Ok(Rc::new(library)),
        Err(Reentry::Escaped) => return Err(VmError::ContinuationEscape),
        Err(failed) => Err(failed.into_eval_error()),
    };
    if !is_this_load(state, base, in_flight) {
        // The handle goes with the copy: the stub frame that held the state
        // is gone, and the handle is the only place the word is.
        return finish_displaced_load(state, call, outcome);
    }
    if state.execution.depth() != depth_before {
        // A body that failed on its own terms leaves its frames above this
        // one, as a failed nested loop does. The primitive is resumed with
        // the failure here, from the copy: an error it answers is raised
        // over those frames, where its location is the body's, as when it
        // loaded from Rust and answered the error from its call. For a
        // library it can do without (`scheme-report-environment`'s optional
        // ones) it goes on: the frames are dropped, with what they
        // installed, as the failure has abandoned them, and it goes on in
        // its frame.
        let Err(error) = outcome else {
            return Err(VmError::Runtime {
                message: "load-at-call: a load returned beneath its frames".into(),
            });
        };
        let index = call.index.as_fixnum().ok_or_else(|| VmError::Runtime {
            message: "load-at-call: malformed stub frame".into(),
        })? as usize;
        let registry = Rc::clone(state.primitive_registry());
        let ctx = VmApplyContext {
            state: state as *mut VmState,
        };
        let kept = call.kept(state);
        let step = registry.resume_loaded(index, kept, Err(error), &ctx);
        // The state is in a context now, and the frame still holds the word.
        drop(call);
        let step = step.map_err(eval_to_vm_error)?;
        state
            .execution
            .abandon_above(depth_before, handlers_before, prompts_before);
        if take_step(state, base, Ok(step))? {
            // Its value is in `RESULT`: on to the stub's `Return`, past the
            // `ResumePrimitive` that would resume it again.
            state.execution.set_pc(LOAD_STUB_RETURN_PC);
        }
        return Ok(());
    }
    // The frame holds the state; a library is its registry entry's, and an
    // error holds no value.
    drop(call);
    state.pending_load = Some(outcome);
    state.execution.return_into(
        ReturnFrame::TopAt(base),
        resume_step::EVAL,
        TaggedValue::fixnum(resume_step::LOAD_RETURNED),
    )?;
    Ok(())
}

/// A load stub's call as [`load_at_call`] copies it before the load: the
/// primitive's registry index, a handle on its state, the caller's
/// destination register, and the caller's window.
struct DisplacedCall {
    index: TaggedValue,
    /// The state word, rooted by the handle until the call is finished,
    /// where the load is lent the driver (#948). `None` where it is not, the
    /// load deferred beneath the dispatching loop's scope, and under the
    /// positive control's switch (`test_support::UnrootedLoadCopy`), which
    /// keeps the word in `unrooted` alone, as a holder no root sees.
    kept: Option<patina_core::Owned>,
    /// The state word as it was copied, read only where `kept` is `None`.
    unrooted: TaggedValue,
    dst: u16,
    caller_base: Option<usize>,
}

impl DisplacedCall {
    /// The state word: the handle's, or the raw copy where the load was
    /// deferred or under the control.
    fn kept(&self, state: &VmState) -> TaggedValue {
        match &self.kept {
            Some(handle) => state.heap().borrow().held(handle),
            None => self.unrooted,
        }
    }
}

/// The end of a load whose stub frame a continuation displaced: one captured
/// in another load's body, of a call that has returned, was re-entered
/// during this load, and the frames it restored took this frame's place, so
/// the frame at the stub's base, if any, is the other call's, and nothing is
/// delivered into it.
///
/// What the primitive does here is what it did when it loaded from Rust: it
/// went on with the library, and wrote its value into its caller's
/// destination register at the caller's window, which the restored frames
/// hold. So the primitive is resumed here with the outcome, from the copy,
/// and a value it answers is written into that register of the frame below
/// the top, where that frame is at the caller's window; an error it answers
/// is raised. Control then goes on in the restored frames, as after an
/// escape, and the other call's frame, finding its own load in flight,
/// returns as `reenter_after_the_load` says. A further load or call the
/// primitive asks for has no frame to run in, and is abandoned with the
/// call.
///
/// When the load returns is not kept. The body's nested loops run above
/// this frame, so their exit depth, a stack offset that a `Return` compares
/// for equality, is this frame's top, where it was the caller's when the
/// primitive loaded from Rust. The restored frames ran on such a loop then
/// too, and it ended at the first return to the caller's top: one the
/// re-entered caller made from a call of its own, which handed that call's
/// value to the loader as the body form's and let the library finish in the
/// middle of the caller's code. With the stub frame between, no restored
/// frame need end at that offset, and the program runs on above the load:
/// a program that asks for the library again is then answered a circular
/// dependency, as chibi answers, where it used to finish the program.
///
/// # State contract
///
/// Runs the primitive's Rust continuation, which calls no Scheme; writes at
/// most one register of the frame below the top. Answers the escape
/// sentinel, with nothing of value parked, or the primitive's error.
fn finish_displaced_load(
    state: &mut VmState,
    call: DisplacedCall,
    outcome: patina_primitives::LoadOutcome,
) -> Result<(), VmError> {
    let index = call.index.as_fixnum().ok_or_else(|| VmError::Runtime {
        message: "load-at-call: malformed stub frame".into(),
    })? as usize;
    let registry = Rc::clone(state.primitive_registry());
    let ctx = VmApplyContext {
        state: state as *mut VmState,
    };
    let kept = call.kept(state);
    let step = registry.resume_loaded(index, kept, outcome, &ctx);
    // The handle was the state's only place until `resume_loaded` took it
    // into a context: it is let go here, not when the load returned.
    let DisplacedCall {
        kept: handle,
        dst,
        caller_base,
        ..
    } = call;
    drop(handle);
    if let VmStep::Done(value) = vm_step(state, step)? {
        let below = state.execution.frames().nth(1);
        let deliver = below
            .is_some_and(|frame| Some(frame.register_base) == caller_base && dst < frame.num_regs);
        if deliver {
            state
                .execution
                .return_into(ReturnFrame::Caller, dst, value)?;
        }
    }
    Err(park_escape(state, TaggedValue::UNSPECIFIED))
}

/// Whether the frame at `base` is the load stub whose load marked it
/// `in_flight`: on top, or beneath the frames a failed body left. It is not
/// where a continuation captured in another load's body was re-entered
/// during this one and restored the other call's frames in its place.
///
/// # State contract
///
/// Reads the frames; changes nothing.
fn is_this_load(state: &VmState, base: usize, in_flight: TaggedValue) -> bool {
    let Some(load) = state.resume_codes[resume_step::LOAD] else {
        return false;
    };
    let frame_is_the_stub = state
        .execution
        .frames()
        .take_while(|frame| frame.register_base >= base)
        .any(|frame| frame.register_base == base && frame.desc == load);
    frame_is_the_stub
        && state
            .execution
            .registers()
            .get(base + resume_step::EVAL as usize)
            == Some(in_flight)
}

/// `ResumePrimitive` in [`load_stub`]'s frame at `base` with the load still
/// in flight: a continuation captured in the library's body has been
/// re-entered after the load, and the body form it was captured in has
/// returned into this frame, through the return register its nested entry
/// gave it, register 0.
///
/// Today's answer is kept, #779's part 2, which its own PR changes. When the
/// primitive loaded from Rust, the form returned into the frame that called
/// the primitive, writing its register 0, and that frame carried on past the
/// call with its destination register as the capture left it. So this frame
/// returns the form's value into the frame below's register 0, not into the
/// call's destination, and the primitive is not resumed. With no frame
/// below, it returns out of the loop, as the form did.
///
/// # State contract
///
/// Requires the stub frame on top at `base`. Re-points the frame's return
/// register and writes its `RESULT`; calls no Scheme.
fn reenter_after_the_load(state: &mut VmState, base: usize) -> Result<(), VmError> {
    // Read raw: the re-entered form's value, written over the frame's
    // registry index.
    let returned = state.execution.registers().at(base);
    state.execution.set_return_reg(0);
    state.execution.mark_awaiting();
    state
        .execution
        .return_into(ReturnFrame::TopAt(base), resume_step::RESULT, returned)?;
    Ok(())
}

/// The registers of the stub frame `force` runs a delayed promise's thunk in.
/// See [`force_stub`] and [`Instruction::ResumeForce`].
pub(super) mod force_step {
    /// The promise being forced.
    pub(in crate::runtime) const PROMISE: u16 = 0;
    /// The thunk the frame calls: the promise's, or on a later turn that of
    /// the promise a `delay-force` handed it.
    pub(in crate::runtime) const THUNK: u16 = 1;
    /// What the thunk returned, and then the value the frame returns.
    pub(in crate::runtime) const RESULT: u16 = 2;
    /// Window size of the stub frame.
    pub(in crate::runtime) const NUM_REGS: u16 = 3;
}

/// The code object a delayed promise's thunk runs in: `Call thunk` /
/// `ResumeForce` / `Return`. A frame of the machine rather than a Rust call,
/// like the value forms' stubs, so a continuation captured in the thunk
/// carries the rest of the force (#476).
///
/// # State contract
///
/// Returns loaded/cached stub code via runtime_stub. Changes only the code
/// store/cache; no frame is pushed and no Scheme code runs.
fn force_stub(state: &mut VmState) -> Result<CodeRef, VmError> {
    let instructions = || {
        vec![
            Instruction::Call {
                func: force_step::THUNK,
                args: vec![],
                dst: force_step::RESULT,
            },
            Instruction::ResumeForce,
            Instruction::Return {
                val: force_step::RESULT,
            },
        ]
    };
    runtime_stub(
        state,
        |s| s.force_code,
        |s, id| s.force_code = Some(id),
        "force",
        instructions,
        force_step::NUM_REGS,
    )
}

/// One turn of `force`'s bookkeeping, after the promise's thunk returned
/// into `force_stub`'s frame at `base`; see [`Instruction::ResumeForce`].
///
/// # State contract
///
/// Requires the stub frame on top at `base`. Writes its RESULT register, or
/// its THUNK register and pc; changes the promise's state on the heap. Calls
/// no Scheme.
pub(super) fn resume_force(state: &mut VmState, base: usize) -> Result<(), VmError> {
    let promise = state.reg_at(base, force_step::PROMISE);
    let result = state.reg_at(base, force_step::RESULT);
    let now = state
        .heap()
        .borrow()
        .promise_state(promise)
        .ok_or_else(|| VmError::Runtime {
            message: "force: the promise being forced is gone".into(),
        })?;
    let settled = match now {
        // The thunk forced this promise re-entrantly: that value stands, and
        // this thunk's result is dropped (R7RS 7.3, "unless promise-done?").
        PromiseState::Forced(value) => Some(value),
        PromiseState::Delayed(_) => {
            if state.heap().borrow().is_promise(result) {
                // `delay-force`: this promise takes the other's state, and the
                // other shares this one's, so either forced later sees one
                // value (`Heap::promise_update`).
                state.heap().borrow().promise_update(promise, result);
                let next = state
                    .heap()
                    .borrow()
                    .promise_state(promise)
                    .expect("still one");
                match next {
                    PromiseState::Forced(value) => Some(value),
                    PromiseState::Delayed(thunk) => {
                        state.execution.set_top(base, force_step::THUNK, thunk);
                        None
                    }
                }
            } else {
                // SAFETY: the stub frame's registers: live words of this
                // heap, and nothing collects before the store.
                let (promise, value) = unsafe {
                    (
                        patina_core::Value::from_tagged(promise),
                        patina_core::Value::from_tagged(result),
                    )
                };
                // Through the funnel, counted at `promise_force_vm` (#708).
                state
                    .heap()
                    .borrow()
                    .store(patina_core::MachinePromiseBox(promise), value);
                Some(result)
            }
        }
    };
    match settled {
        Some(value) => state.execution.set_top(base, force_step::RESULT, value),
        // Not done: round again from the `Call`, in this same frame, so a
        // chain of `delay-force`s runs in constant space.
        None => state.execution.set_pc(0),
    }
    Ok(())
}

/// The handler stack a `dynamic-wind` record captures: a heap vector of
/// the live handlers' words, or the empty extent, which allocates nothing,
/// where none is installed, as most `dynamic-wind` calls run (#944). The
/// vector is the one made last while the handler stack has not changed
/// since (`HandlerStack`), which the live stack keeps.
///
/// # State contract
///
/// Reads handlers and makes a vector of them in the heap, or reuses the
/// one made last; leaves all dynamic components unchanged. A new extent is
/// held by the handler stack from the start, and `PushWind` pushes its
/// record in the same instruction.
pub(super) fn captured_handlers(state: &mut VmState) -> Extent<ExceptionHandler> {
    let (heap, execution) = state.heap_and_execution();
    execution.capture_handlers(&heap.borrow())
}

// ─────────────────────────────────────────────────────────────────────────────
// VmApplyContext — implements ApplyContext with higher-order proc support
// ─────────────────────────────────────────────────────────────────────────────

/// `ApplyContext` implementation for the VM.
///
/// Holds a raw pointer to the `VmState` so that `apply_proc` (which takes
/// `&self`) can mutably re-enter the VM execution loop.  This is sound because
/// `apply_proc` is only called synchronously during `call_primitive_proc`, which
/// already has exclusive `&mut VmState` access, and the pointer is never shared
/// across threads.
struct VmApplyContext {
    state: *mut VmState,
}

/// How a re-entry into the VM ended, when it did not end normally.
pub(super) enum Reentry {
    /// A continuation captured outside the boundary was invoked inside it.
    /// The value it carries is on [`VmState::pending_escape`].
    Escaped,
    /// The body failed on its own terms.
    Failed(VmError),
}

/// Run `body` across a re-entry into the VM, detecting a continuation that
/// escaped past the boundary.
///
/// Every `ApplyContext` method, and every synchronous nested run, is such a
/// boundary: the Rust code below it holds a stack it loses if a continuation
/// is invoked inside. When one arrives from outside the boundary — told by
/// the boundaries it was captured inside ([`VmState::reentry`]), or by a
/// stack cut below the boundary — the carried value is parked on
/// [`VmState::pending_escape`] and the caller is told to unwind rather than
/// carry on with frames it no longer owns.
///
/// `depth_before` is the caller's own frame depth *before* it pushed anything
/// for this call — passed in rather than sampled here, because a caller that
/// has already pushed a frame (as `call_any_sync` did) would otherwise compare
/// against the pushed depth and read every normal return as an escape.
///
/// Route new boundaries through here. The first attempt at this fix covered
/// one boundary of four, and `load` and `parameterize` stayed broken because
/// nothing made the omission visible.
///
/// # State contract
///
/// Requires depth_before sampled before the callback pushes anything, and
/// no live heap borrow. body may change all dynamic state. On transfer returns
/// Escaped with the value parked, leaving the landing intact for its driver;
/// it performs no dynamic-stack cleanup or transaction rollback.
pub(super) fn across_reentry<T>(
    state: &mut VmState,
    depth_before: Depth,
    body: impl FnOnce(&mut VmState) -> Result<T, VmError>,
    value_of: impl FnOnce(&T) -> TaggedValue,
) -> Result<T, Reentry> {
    // This boundary's place on `VmState::reentry`: the number of boundaries
    // outside it. A continuation captured in here carries its id; one
    // captured before it was entered does not, and arriving leaves it.
    let level = state.reentry.len();
    state.reentry.push(state.next_reentry);
    state.next_reentry += 1;
    // No callback's value is taken inside this boundary until a callback of
    // its own says where (`run_apply_proc`): a frame brought back in here
    // that returns to a call with no destination has nobody to take it.
    let floor = state
        .execution
        .set_answer_floor(super::execution_state::NO_ANSWER_FLOOR);
    let result = body(state);
    state.execution.set_answer_floor(floor);
    state.reentry.pop();
    // A transfer has abandoned this call whatever the depths say, and the
    // depths cannot say: an abort cuts every stack back to its prompt and
    // pushes one stub frame, which lands at exactly `depth_before` when the
    // prompt sits one frame below this boundary. See
    // [`VmState::pending_transfer`] for why the frames cannot be asked.
    //
    // Here rather than at each boundary, because this function is the one
    // place that decides it — its own doc has said so since the first attempt
    // at the escape fix "covered one boundary of four". Issue #177's first fix
    // covered one of four again: `force` (through `apply_proc`) worked while
    // `eval` and a tail-position parameter *set* (then through `call_any_sync`,
    // which stored the abort's value into the parameter) did not.
    if state.pending_transfer {
        return Err(Reentry::Escaped);
    }
    // A continuation captured outside this boundary arrived inside it. Asked
    // of the continuation, not of the frames: one captured before the
    // primitive was called and one the callback captured after a tail call
    // popped its own frame restore the very same machine, and only the first
    // leaves (#469, #472); one captured outside at a deeper stack restores
    // more frames than this boundary started with, not fewer (#473). The
    // depth test stays as the rule it always was, for a stack cut below the
    // boundary by a route that is not an arrival.
    let left = state.reentry_kept.is_some_and(|kept| kept <= level);
    if left || state.execution.depth() < depth_before {
        // Any error here belongs to a call that is being abandoned; what
        // resumes is the continuation's value, not this one's outcome. The
        // loop that saw it arrive has usually parked it already.
        if state.pending_escape.is_none() {
            let carried = result.as_ref().ok().map(value_of);
            state.pending_escape = Some(carried.unwrap_or(TaggedValue::UNSPECIFIED));
        }
        return Err(Reentry::Escaped);
    }
    // Not left. On a normal return a value still parked is one a
    // continuation captured in here delivered at this boundary's own depth —
    // the callback returning through it — which the loop parked because the
    // depth alone read as an escape, and which `result` already carries. Left
    // parked, the next error any loop saw was taken for that continuation
    // arriving (#474).
    if result.is_ok() {
        state.pending_escape = None;
    }
    result.map_err(Reentry::Failed)
}

impl Reentry {
    /// [`Reentry::into_eval_error`] for a boundary the machine crosses itself
    /// rather than a primitive's callback: the escape is the non-catchable
    /// sentinel, which the dispatch loop takes with the value parked; a
    /// failure is the body's own error.
    pub(super) fn into_vm_error(self) -> VmError {
        match self {
            Reentry::Escaped => VmError::ContinuationEscape,
            Reentry::Failed(e) => e,
        }
    }

    /// The escape sentinel is deliberately `ContinuationEscape`: it is already
    /// non-catchable, so no `guard` between the primitive and the dispatch
    /// loop can swallow it.
    fn into_eval_error(self) -> patina_primitives::EvalError {
        match self {
            Reentry::Escaped => patina_primitives::EvalError::ContinuationEscape,
            Reentry::Failed(e) => patina_primitives::EvalError::InternalError(e.to_string())
                .with_diagnostic(e.diagnostic()),
        }
    }
}

impl patina_primitives::ApplyContext for VmApplyContext {
    #[expect(
        clippy::disallowed_methods,
        reason = "[no-driver] holds `args` until the call returns: a closure callee gets them \
                  copied into its frame, but a primitive callee reads them from this frame \
                  (`call_primitive_proc` on the borrowed slice), across any callback it makes in \
                  turn. Deferred by the entry: `run_apply_proc` runs the callee's loop with no \
                  driver, so `run_loop_until_outcome` opens a `NoGcScope` over it and hides the \
                  dispatching loop's driver for its extent. Nothing beneath collects: a stub \
                  frame's load instruction there, the one site Q3 lets lend a driver to a nested \
                  loop (#782, #948), finds none to lend, and a collection needs depth 0 besides. A \
                  primitive's `apply_in` comes here beneath its `Cx`, and the primitive holds its \
                  own values, each with its reason at its call"
    )]
    fn apply_proc(
        &self,
        proc: TaggedValue,
        args: Vec<TaggedValue>,
    ) -> Result<TaggedValue, patina_primitives::EvalError> {
        // SAFETY: we have exclusive access (see struct doc comment).
        let state = unsafe { &mut *self.state };
        let depth_before = state.execution.depth();
        across_reentry(
            state,
            depth_before,
            |s| run_apply_proc(s, proc, &args),
            |v| *v,
        )
        .map_err(Reentry::into_eval_error)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "[holds-nothing][no-driver] holds nothing: `expr` moves into the compile, and \
                  `vm_eval_expr` runs it in its unit linked in `env`, which the caller holds, with \
                  the machine's `globals` left as they are; the records the code uses are held by \
                  its unit, which its frame, a marked closure or the running code reports. The run \
                  is a nested entry (`execute_nested` passes no driver), under the `NoGcScope` its \
                  loop opens, and the libraries its expansion imports load beneath the expansion's \
                  `NoGcScope::cross`. Its one caller in the workspace, `run_synchronously`, is one \
                  this machine never reaches; a host's higher-order primitive that calls it holds \
                  values of its context, which the nested entry keeps live: it hides the \
                  dispatching loop's driver, so no loop beneath it collects"
    )]
    fn eval_expr(
        &self,
        expr: TaggedValue,
        env: &Rc<patina_core::environment::Environment>,
    ) -> Result<TaggedValue, patina_primitives::EvalError> {
        // SAFETY: we have exclusive access (see struct doc comment).
        let state = unsafe { &mut *self.state };
        let depth_before = state.execution.depth();
        across_reentry(state, depth_before, |s| vm_eval_expr(s, expr, env), |v| *v)
            .map_err(Reentry::into_eval_error)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "[holds-nothing][no-driver][cx] holds nothing: the library comes back by \
                  value. Beneath the calling primitive's `Cx`, under which nothing collects: the \
                  load is handed no lent driver, so each body form runs on a nested entry \
                  (`execute_nested`, no driver), under the `NoGcScope` its loop opens, with the \
                  dispatching loop's driver hidden. Q3 lets a nested loop collect only where a \
                  stub frame's load instruction starts it (#782, #948), and this call is not one"
    )]
    fn load_scheme_library(
        &self,
        _cx: &mut patina_core::Cx<'_>,
        name: &[String],
    ) -> Result<Rc<patina_core::library::Library>, patina_primitives::EvalError> {
        // SAFETY: we have exclusive access (see struct doc comment).
        let state = unsafe { &mut *self.state };
        // A library is not a `TaggedValue`; an escape out of a load resumes
        // with whatever the continuation carried, not with the library.
        let depth_before = state.execution.depth();
        across_reentry(
            state,
            depth_before,
            |s| {
                vm_load_library(s, name, None).map_err(|e| {
                    VmError::Runtime {
                        message: e.to_string(),
                    }
                    .with_diagnostic(e.diagnostic())
                })
            },
            |_| TaggedValue::UNSPECIFIED,
        )
        .map(Rc::new)
        .map_err(Reentry::into_eval_error)
    }

    /// The program's environment, during a library's load as after it, as
    /// the tree-walker, chibi and Gauche answer (#823): the machine's
    /// `globals` are no longer swapped to the library being loaded.
    fn interaction_environment(&self) -> Rc<patina_core::environment::Environment> {
        // SAFETY: pointer is valid for the lifetime of the primitive call.
        unsafe { (*self.state).global_env().clone() }
    }

    /// The machine's call of a primitive that takes the context (#706): the
    /// context made where the call is, and the argument words handed over as
    /// its values with no copy.
    fn call_cx(
        &self,
        handler: patina_primitives::CxHandler,
        args: &[TaggedValue],
    ) -> Result<TaggedValue, patina_primitives::EvalError> {
        // SAFETY: pointer is valid for the lifetime of the primitive call.
        unsafe { (*self.state).call_cx(handler, args) }
    }

    /// A higher-order primitive's call back (#706): [`Self::apply_proc`],
    /// with its value branded in the primitive's context.
    fn apply_in<'gc>(
        &self,
        _cx: &mut patina_core::Cx<'gc>,
        proc: patina_core::Value<'gc>,
        args: &[patina_core::Value<'gc>],
    ) -> Result<patina_core::Value<'gc>, patina_primitives::EvalError> {
        let args = patina_core::Value::tagged_slice(args).to_vec();
        #[expect(
            clippy::disallowed_methods,
            reason = "[cx][no-driver] the call back `apply_in` is for: what the primitive holds \
                      across it are values of its `Cx`, and the call runs on a nested entry with \
                      no driver, under a `NoGcScope`, as `apply_proc`'s own reason says; each of \
                      its callers gives what it holds across it, at its call"
        )]
        let result = self.apply_proc(proc.tagged(), args)?;
        // SAFETY: the call ran on a nested entry, with no driver and under
        // its `NoGcScope`, which cannot collect, and the word it answered
        // stays live until the primitive's context, whose brand `'gc` is,
        // closes: beneath a context nothing collects.
        Ok(unsafe { patina_core::Value::from_tagged(result) })
    }

    /// A resumable primitive's half, in the context the machine makes for
    /// it, as [`Self::call_cx`] makes one (#706).
    fn step_cx(
        &self,
        args: &[TaggedValue],
        step: patina_primitives::StepFn<'_>,
    ) -> Result<TaggedStep, patina_primitives::EvalError> {
        // SAFETY: pointer is valid for the lifetime of the primitive call.
        unsafe { (*self.state).step_cx(args, step) }
    }
}

/// Apply a procedure (a VM closure or a primitive) to args within the VM,
/// running the execution loop if needed. Used by `VmApplyContext::apply_proc`.
///
/// The call has no destination ([`CallFrame::NO_RETURN`], #714): a callee
/// that answers here and now hands its value back through `call_any`, and a
/// closure's frame, which this loop runs to its `Return` at `depth_before`,
/// hands it back from there, writing no register. So no word is kept past
/// the caller's window, where a scratch slot for the callee's value was
/// until then. A continuation that re-enters the callback after the
/// primitive has returned brings back a frame whose value nobody takes:
/// this function says where a value is taken while it runs
/// (`ExecutionState::set_answer_floor`), and a return to no destination
/// anywhere else is an error a program can catch (`DeadReturn`, #972,
/// #1048).
///
/// # State contract
///
/// Requires a live caller under across_reentry. Writes no register of the
/// caller, and may run a nested loop, changing all dynamic state. Its caller
/// must interpret transfer flags before accepting the returned value.
fn run_apply_proc(
    state: &mut VmState,
    proc: TaggedValue,
    args: &[TaggedValue],
) -> Result<TaggedValue, VmError> {
    let depth_before = state.execution.depth();
    // Where this callback's value is taken: here, at this depth, and nowhere
    // else while it runs (`DeadReturn`, #972). Put back on every way out.
    let outer = state.execution.set_answer_floor(depth_before.bytes());
    let result = run_callback(state, proc, args, depth_before);
    state.execution.set_answer_floor(outer);
    result
}

/// [`run_apply_proc`]'s call and loop, between its two writes of the answer
/// floor.
///
/// # State contract
///
/// As `run_apply_proc`'s.
#[expect(
    clippy::disallowed_methods,
    reason = "[machine][no-driver] the state is in the machine: `call_any` put `proc`'s arguments \
              in its frame, which the machine roots, and this frame holds nothing. The loop it \
              runs is entered with no driver (`run_loop_until(…, None)`), so it opens a \
              `NoGcScope` and hides the dispatching loop's driver: nothing inside it collects, a \
              stub frame's load instruction there included, which finds no driver to lend (Q3 on \
              #782, #948)"
)]
fn run_callback(
    state: &mut VmState,
    proc: TaggedValue,
    args: &[TaggedValue],
    depth_before: Depth,
) -> Result<TaggedValue, VmError> {
    if let Some(result) = call_any(state, proc, args, CallFrame::NO_RETURN)? {
        // Primitive — returned immediately.
        state.execution.debug_assert_windows_tile();
        return Ok(result);
    }
    // VM closure was pushed; run until it returns.
    //
    // `Escaped` needs no special handling here: a loop exiting at its own
    // floor means the callback delivered its value — a continuation captured
    // and invoked *inside* it does exactly that — and the one case where it
    // does not is a transfer, which `across_reentry` catches for every
    // boundary at once. A nested entry: no driver, so it never collects
    // (#702).
    let result = run_loop_until(state, depth_before, LoopDriver::Nested);
    // The callback kept no word past the caller's window (#714).
    if result.is_ok() {
        state.execution.debug_assert_windows_tile();
    }
    result
}

/// Recognized VM-intercepted control primitives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum VmControlPrimitive {
    DynamicWind,
    CallWithContinuationPrompt,
    AbortCurrentContinuation,
    CallWithCurrentContinuation,
    CallWithComposableContinuation,
    DefaultPromptHandler,
    CallWithValues,
    Values,
    Apply,
    WithExceptionHandler,
    Raise,
    RaiseContinuable,
    Error,
    Exit,
    Force,
}

/// The single source of truth for which qualified names the VM intercepts.
/// `resolve_primitive_calls` must never emit `CallPrimitive` for any of these
/// (its exclusion is cross-checked against this table by
/// `excluded_covers_every_intercepted_primitive` in
/// `compiler/primitive_calls.rs`).
///
/// The predicate is "the registry cannot implement this — it needs the VM's
/// own call machinery". For fifteen of the sixteen the reason is control
/// flow: a directly dispatched registry handler would bypass the VM's
/// continuation/exception cooperation. `apply` is the exception and is why the
/// predicate is worded that way rather than as "control primitives": spreading
/// a list into a call is not control flow, but it is equally impossible from
/// inside a registry handler, and there is no handler to bypass — the registry
/// entry `(patina internal control)` exports has no body at all.
pub(crate) const VM_INTERCEPTED_PRIMITIVES: &[(&str, VmControlPrimitive)] = &[
    (
        "patina.internal.control/dynamic-wind",
        VmControlPrimitive::DynamicWind,
    ),
    (
        "patina.internal.control/call-with-continuation-prompt",
        VmControlPrimitive::CallWithContinuationPrompt,
    ),
    (
        "patina.internal.control/abort-current-continuation",
        VmControlPrimitive::AbortCurrentContinuation,
    ),
    (
        "patina.internal.control/call-with-current-continuation",
        VmControlPrimitive::CallWithCurrentContinuation,
    ),
    (
        "patina.internal.control/call/cc",
        VmControlPrimitive::CallWithCurrentContinuation,
    ),
    (
        "patina.internal.control/call-with-values",
        VmControlPrimitive::CallWithValues,
    ),
    ("patina.internal.control/values", VmControlPrimitive::Values),
    ("patina.internal.control/apply", VmControlPrimitive::Apply),
    (
        "patina.internal.errors/with-exception-handler",
        VmControlPrimitive::WithExceptionHandler,
    ),
    ("patina.internal.errors/raise", VmControlPrimitive::Raise),
    (
        "patina.internal.errors/raise-continuable",
        VmControlPrimitive::RaiseContinuable,
    ),
    ("patina.internal.errors/error", VmControlPrimitive::Error),
    // Bound in `(patina internal system)` with `emergency-exit`, which is not
    // intercepted: it runs no after thunks, so the registry's is all it needs.
    ("patina.internal.system/exit", VmControlPrimitive::Exit),
    // Intercepted so that a delayed promise's thunk runs as a frame of the
    // machine (`force_stub`, #476); the registry's `force` ran it across a
    // re-entry boundary.
    ("patina.internal.lazy/force", VmControlPrimitive::Force),
    (
        "patina.internal.control/call-with-composable-continuation",
        VmControlPrimitive::CallWithComposableContinuation,
    ),
    // Bound nowhere: the procedure an abort supplies as the handler of a
    // prompt installed with none or `#f` (`abort_to_prompt`, #1029).
    (
        DEFAULT_PROMPT_HANDLER,
        VmControlPrimitive::DefaultPromptHandler,
    ),
];

/// The qualified name of the default prompt handler, which no library
/// exports: `abort_to_prompt` makes a primitive of this name to call in
/// the place of a prompt's `#f` handler, and the VM intercepts it
/// (`VmControlPrimitive::DefaultPromptHandler`, #1029).
pub(crate) const DEFAULT_PROMPT_HANDLER: &str = "patina.internal.control/%default-prompt-handler";

/// If `func_val` is a VM-intercepted control primitive, return which one.
///
/// # State contract
///
/// Read-only callee classification. Does not invoke Scheme or change VM state.
fn vm_control_primitive(state: &VmState, func_val: TaggedValue) -> Option<VmControlPrimitive> {
    let proc = state.heap().borrow().get_procedure(func_val)?;
    let Procedure::Primitive { qualified_name, .. } = proc.as_ref();
    intercepted_primitive(qualified_name)
}

/// Which intercepted control primitive the primitive of this qualified name
/// is, if any. [`vm_control_primitive`] asks it of a callee at run time, and
/// the compiler of an operator's compile-time binding
/// (`primitive_calls::resolve_primitive_calls`), so the two cannot disagree
/// about which procedure is `call-with-values`.
pub(crate) fn intercepted_primitive(qualified_name: &str) -> Option<VmControlPrimitive> {
    // Cheap prefix reject before the linear string scan: every intercepted
    // primitive lives under the excluded namespaces — enforced by
    // `excluded_covers_every_intercepted_primitive` in primitive_calls.rs.
    if !crate::compiler::primitive_calls::is_excluded(qualified_name) {
        return None;
    }
    VM_INTERCEPTED_PRIMITIVES
        .iter()
        .find(|(name, _)| *name == qualified_name)
        .map(|&(_, ctrl)| ctrl)
}

/// The control form with an instruction sequence of its own that the
/// primitive of this qualified name is the procedure of, if any: what pass 5
/// compiles a call through a name bound to it as, and what a rebinding of it
/// marks shadowed.
pub(crate) fn control_form(qualified_name: &str) -> Option<ControlForm> {
    match intercepted_primitive(qualified_name)? {
        VmControlPrimitive::CallWithValues => Some(ControlForm::CallWithValues),
        VmControlPrimitive::DynamicWind => Some(ControlForm::DynamicWind),
        _ => None,
    }
}

/// Try to invoke `func_val` as a full (`call/cc`) continuation. Returns the
/// value it delivers if it was one — the stack has been replaced, or the
/// first thunk of the travel pushed — and `None` if it was not.
///
/// The travel may not finish here: a jump with a wind thunk to run pushes
/// that thunk's frames and comes back through `ResumeWindJump`. Either way
/// this call is over, and the caller signals the dispatch loop.
///
/// Delimited continuations are the other half of the same probe, and are
/// [`invoke_delimited`]'s business rather than this function's: a composable
/// invoke *returns*, so its caller has to say where — which this signature
/// has no room for and its three callers each answer differently.
///
/// # State contract
///
/// None leaves state unchanged. Some means step_wind_jump scheduled or
/// completed a transfer and can have replaced all dynamic state; the caller
/// must park the returned value and propagate the escape, not store a result.
fn try_invoke_full_continuation(
    state: &mut VmState,
    func_val: TaggedValue,
    args: &[TaggedValue],
) -> Result<Option<TaggedValue>, VmError> {
    let Some(cc) = state.full_continuation(func_val) else {
        return Ok(None);
    };
    // The head is read just before the window opens, with nothing between
    // that could poll: it holds fixnums, flags and the extent vectors the
    // target's own words reach, and the caller's registers root the target.
    // The window then covers the head and `deliver_val` in Rust locals until
    // the step closes it. Opening it before the probe moved the probe's
    // inlining (measured 2026-11-30: `try_invoke_full_continuation` and
    // `delimited_continuation` went out of line, 664 B of call paths
    // changed), so it opens on the continuation's path only.
    let window = AssertNoGc::new(state.heap());
    let deliver_val = deliver_value(state, args);
    step_wind_jump_with(state, func_val, cc, deliver_val, WindStub::Push, window)?;
    Ok(Some(deliver_val))
}

/// Push a prompt for `tag` with `handler` and call `body` with `body_args`
/// under it, delivering into `dst` — `call-with-continuation-prompt`, and
/// the default handler's re-installed prompt (#1029).
///
/// # State contract
///
/// Requires a live caller and valid caller-relative dst. Pushes one prompt
/// entry; Ok leaves the body's frame scheduled, or delivers a no-frame
/// body's value and closes the prompt. On Err, propagate.
fn call_with_prompt(
    state: &mut VmState,
    body: TaggedValue,
    tag: TaggedValue,
    handler: TaggedValue,
    body_args: &[TaggedValue],
    dst: u16,
) -> Result<(), VmError> {
    let prompt_idx = state.execution.push_prompt(tag, handler, dst);
    // Anything past the handler goes to the body, as Racket's does.
    // These were dropped on the floor until the review of #175 — a
    // one-argument body was called with none.
    //
    // `call_any`, not `call_closure`: the body is any procedure, which
    // is what Racket, Guile and the tree-walker all take — a
    // primitive, a parameter object, a continuation. `call_closure`
    // took a compiled closure and nothing else (issue #179).
    // `Some` is a body that needed no frame and has already finished —
    // a primitive, a parameter object, a delimited continuation that
    // was the identity. No `Return` is coming to carry the prompt off
    // by depth, so this is the one call site that closes its own
    // prompt. `None` means a frame was pushed and the ordinary sweep
    // will do it.
    if let Some(result) = call_any(state, body, body_args, dst)? {
        // `truncate(prompt_idx)`, not `pop()`: the top of the stack is
        // not necessarily the frame this call pushed. A no-frame body
        // can still re-enter the VM — `assoc` with a comparator that
        // opens a prompt of its own, a parameter converter that does —
        // and a prompt left above ours is what `pop()` would take,
        // closing someone else's and leaving this one live for the
        // next abort to land on.
        state.execution.close_prompts(prompt_idx);
        state.execution.return_into(ReturnFrame::Top, dst, result)?;
    }
    Ok(())
}

/// The innermost prompt carrying `tag`.
///
/// # State contract
///
/// Reads prompts only. The returned index is valid until prompt-stack
/// mutation; consume it before calling arbitrary Scheme.
pub(super) fn find_prompt(state: &VmState, tag: TaggedValue) -> Result<usize, VmError> {
    state
        .execution
        .prompts()
        .iter()
        .rposition(|p| p.tag == tag)
        .ok_or(VmError::NoMatchingPrompt)
}

/// `abort-current-continuation`: leave every extent between here and the
/// prompt, and call the prompt's handler with the abort's `values`, in tail
/// position of the prompt's call (#1029). A prompt whose handler is `#f`
/// has the default handler called instead, with the prompt's tag in front
/// of the values ([`DEFAULT_PROMPT_HANDLER`]). Nothing is captured: a
/// handler that wants the continuation is handed it by an abort made inside
/// `call-with-composable-continuation`, as Racket's and SRFI 226's are.
///
/// One copy, two callers — the control primitive, and the `AbortToPrompt`
/// instruction no pass emits. They were two copies of forty lines, and both
/// of the last two corrections to this sequence had to be written twice.
/// Never returns normally. Its value is what the dispatch loop is handed: the
/// escape sentinel once the abort is under way, or a genuine failure. A caller
/// that forgot to park one used to go on dispatching into a frame stack the
/// abort had just rewritten, and the signature is the only thing that can make
/// that impossible.
///
/// # State contract
///
/// Requires a current prompt index. May change every dynamic component and
/// continuation/code stores. Always return its error immediately; a parked
/// transfer belongs to the driver, not to a handler for ordinary Rust errors.
pub(super) fn abort_to_prompt(
    state: &mut VmState,
    prompt_idx: usize,
    values: &[TaggedValue],
) -> VmError {
    let prompt = state.execution.prompts()[prompt_idx];
    // Where the abort lands is the stack under the prompt with the
    // handler's stub on it, and a stub can be larger than the frames the
    // abort drops: a prompt whose frames end within a stub's bytes of the
    // cap has a landing past it. Refused here, as the stack's exhaustion at
    // this call, before anything is cut or left, so that the two
    // paths below agree and each has room for what it builds (#907, #908's
    // 7c).
    let under_prompt = prompt.stack_depth.min(state.execution.depth());
    let stub_bytes = crate::types::frame_stack::FRAME_HEADER_BYTES
        + abort_step::NUM_REGS as usize * crate::types::frame_stack::WORD_BYTES;
    if let Err(exhausted) = state.check_stack_landing(under_prompt.bytes() + stub_bytes) {
        return exhausted;
    }
    // From here until the stub or the landing's object holds them, what the
    // stub is given — the handler (the default handler's procedure, made
    // here, for a `#f` one), and a list of the values where there are
    // neither one nor two, or the handler is the default — is in Rust
    // locals alone (the values themselves are
    // still the abort call's arguments), and so are the landing's extents
    // until its object holds them: no safe point in between, asserted
    // (#624). The window ends at the stub write on the fast path and is
    // handed to the jump on the other.
    let window = AssertNoGc::new(state.heap());
    let (handler, val, val2, shape) = abort_handler_call(state, &prompt, values);

    // Build the machine as it will be once the abort has landed — every stack
    // cut back to the prompt — and put one stub frame on top of it, returning
    // to `prompt.dst` in the frame that called
    // `call-with-continuation-prompt`, whose instructions tail-call the
    // prompt's handler. Then *jump* to it.
    //
    // Reusing the jump is the whole point (issue #165). An abort has to leave
    // every extent between here and the prompt, which is what a jump's travel
    // does, and doing it by hand instead is what made this path wrong twice
    // over: its after-thunks ran under the live handler stack rather than
    // their own record's (`push_wind_step` installs those, and had the only
    // caller), and they ran on a nested Rust loop, so a continuation captured
    // in one and re-entered restarted the thunk from the top and lost the
    // abort's value — #157's signature, on the third of the four places that
    // ran wind thunks. Travelling to a continuation gets both right, and the
    // handler call becomes a frame along with them: a continuation captured
    // in the *handler* is now an ordinary capture too.
    let stub = match abort_handler_stub(state, shape) {
        Ok(code) => code,
        Err(e) => return e,
    };
    let landing_depth = prompt.stack_depth.min(state.execution.depth());
    let wind_depth = prompt.dynamic_wind_depth.min(state.execution.winds().len());
    let handler_depth = prompt
        .exception_handler_depth
        .min(state.execution.handlers().len());
    // As many as the prompt recorded, whichever they are by now (#922).
    state
        .execution
        .displace_handlers(&prompt, handler_depth, landing_depth);
    // Nothing to leave — no extent between the abort and its prompt, which is
    // the common case — means there is no travel to run, and the landing can
    // be cut out of the live machine in place. Building it as a snapshot and
    // travelling to it instead costs a copy of every surviving register and
    // frame, plus a heap continuation, plus a second copy on arrival: ~20% on
    // a loop of 300-frame aborts, measured interleaved against the previous
    // release (with a weak-store entry beside the continuation, until #945).
    if state.execution.winds().len() == wind_depth {
        state.execution.truncate_to_prompt(prompt_idx);
        // An abort's landing has cut the stack: where the soft limit is
        // armed again if the reserve was open (#907).
        state.rearm_stack_limit();
        // The landing is within the cap (checked above), so the stack's
        // reservation has room for the stub; were it refused, the stack is
        // at its cap (#908's 7c).
        if let Err(refused) = state
            .execution
            .push_abort_stub(stub, prompt.dst, handler, val, val2)
        {
            drop(window);
            return state.no_stack_room(refused);
        }
        drop(window);
        return park_transfer(state, val);
    }

    // Otherwise the same landing has to be described rather than applied: the
    // travel needs the live wind stack intact to know what it is leaving, so
    // the machine cannot be cut back until it arrives.
    let mut stack = state.execution.stack_below(landing_depth);
    // What the path above decides by cutting the machine and asking
    // (`rearm_stack_limit`), decided here for the landing it describes: the
    // reserve stays open only if it is open now and the stack the prompt
    // delimits, before the handler's stub goes on it, is still above the
    // soft limit (#907). The two paths must not differ in where they end up.
    let stack_reserve_open = state.stack_reserve_open_over(stack.bytes());
    // Onto a copy, whose buffer grows: the push is not refused. The
    // landing is within the cap (checked above), so its arrival has room.
    let _ = push_abort_stub(&mut stack, stub, prompt.dst, handler, val, val2);
    let (dynamic_winds, prompt_stack, exception_handlers) = {
        let (heap, execution) = state.heap_and_execution();
        let heap = &heap.borrow();
        (
            Extent::capture(heap, &execution.winds()[..wind_depth]),
            Extent::capture(heap, &execution.prompts()[..prompt_idx]),
            // The live stack's kept extent where no handler was installed
            // between the prompt and the abort.
            execution.capture_handler_range(heap, 0..handler_depth),
        )
    };
    let target = VmContinuation {
        dynamic_winds,
        prompt_stack,
        exception_handlers,
        // The jump delivers its value into the top frame's `deliver_reg` on
        // arrival: the stub's `VAL`, which already holds that value, `val`.
        deliver_reg: abort_step::VAL,
        exit_status: None,
        abort_landing: true,
        stack_reserve_open,
    };
    // With the boundaries the abort is made inside, which the object
    // copies: an abort's leaving them is `pending_transfer`'s to say, as it
    // was before continuations carried these, so its landing keeps every
    // one. The landing's stack is copied once more, into the object's
    // words: a path that has an extent to leave, which the fast path above
    // has not.
    let target_tv = state.alloc_vm_continuation(target, CaptureFrames::Copy(&stack));
    match step_wind_jump(state, target_tv, val, WindStub::Push, window) {
        Ok(()) => park_transfer(state, val),
        Err(e) => e,
    }
}

/// The registers of the stub frame a raise's handler is called in.
/// See [`Instruction::ResumeRaise`] and [`raise_step_stub`].
pub(super) mod raise_step {
    /// The handler being called, held so that a continuable raise can put it
    /// back once it returns.
    pub(in crate::runtime) const HANDLER: u16 = 0;
    /// The raised object: the handler's argument, and the irritant of the
    /// secondary exception if the handler returns from a non-continuable
    /// raise.
    pub(in crate::runtime) const EXCEPTION: u16 = 1;
    /// How far *below this frame* the handler's own `stack_depth` sat when
    /// the raise popped it. A distance, not an index: the frame can be
    /// captured and replayed at another depth, and only a distance survives
    /// that (see the `ResumeRaise` arm). In a delimited capture's copy, no
    /// further than the copy's bottom ([`super::hold_raises_to_region`]).
    pub(in crate::runtime) const DEPTH_BELOW: u16 = 2;
    /// Whether this was `raise-continuable`.
    pub(in crate::runtime) const CONTINUABLE: u16 = 3;
    /// The handler's value. Returned to the raise's own destination for a
    /// continuable raise; for a non-continuable one the `Return` is never
    /// reached with it.
    pub(in crate::runtime) const RESULT: u16 = 4;
    /// Window size of the stub frame.
    pub(in crate::runtime) const NUM_REGS: u16 = 5;
}

/// `(handler exception)`, then whatever the raise still owes, then return —
/// the three instructions a raise's handler runs under.
///
/// A frame, for the same reason the value form of `dynamic-wind` became one
/// in #158 and an abort's handler call in #165: what the raise still owes is
/// then a **pc**, which a continuation captured inside the handler restores
/// along with the frames. See [`Instruction::ResumeRaise`] for the three
/// divergences that cost while it was Rust (issue #178).
///
/// # State contract
///
/// Returns loaded/cached stub code via runtime_stub. Changes only the code
/// store/cache; no frame is pushed and no Scheme code runs.
fn raise_step_stub(state: &mut VmState) -> Result<CodeRef, VmError> {
    let instructions = || {
        vec![
            Instruction::Call {
                func: raise_step::HANDLER,
                args: vec![raise_step::EXCEPTION],
                dst: raise_step::RESULT,
            },
            Instruction::ResumeRaise,
            Instruction::Return {
                val: raise_step::RESULT,
            },
        ]
    };
    runtime_stub(
        state,
        |s| s.raise_step_code,
        |s, id| s.raise_step_code = Some(id),
        "raise-step",
        instructions,
        raise_step::NUM_REGS,
    )
}

/// Hold each raise in the region above `bottom`, which a delimited capture
/// takes, to that region: its stub frame puts the handler back no further
/// down than the region's bottom. Answers the copy of the region that says
/// so, or `None` where no raise reaches below `bottom` and the live frames
/// can be taken as they are.
///
/// A handler installed outside the delimiting prompt sits below the region.
/// Where the raise happened, that is where a continuable one owes it back: its
/// thunk may go on after the prompt has returned (issue #1201). A replay does
/// not have that thunk. Put back at the same distance there, the handler would
/// sit below every frame the region owns, where no return of theirs closes it,
/// and answer raises after the region is done, or not, by how many frames
/// happened to separate the `with-exception-handler` from the prompt (issue
/// #178). At the region's bottom it goes when the region returns, as Guile
/// answers.
///
/// Done to the copy, because that is what the two cases differ in: the frame
/// where the raise happened, and one a *full* continuation brings back with
/// the whole stack below it, keep the true distance.
///
/// Which captures need it is read off the frames. The handlers do not say: a
/// running handler may have installed one of its own where the prompt counted
/// the one that is running. The walk adds a fifth to the cycles of a capture
/// 1,000 frames deep, so a program in which no raise has gone past a prompt is
/// spared it ([`VmState::raised_past_prompt`]).
///
/// # State contract
///
/// Writes only fixnums, in the copy, before its object is made. Reads two
/// fields of `state` and its frames, and changes none.
fn hold_raises_to_region(state: &VmState, bottom: Depth) -> Option<FrameStack> {
    if !state.raised_past_prompt {
        return None;
    }
    let stub = state.raise_step_code?;
    let live = state.execution.stack();
    raises_reaching_below(bottom, live.frames(), live.words(), stub).next()?;
    let region = state.execution.stack_above(bottom);
    for (below, to_bottom) in
        raises_reaching_below(Depth::BASE, region.frames(), region.words(), stub)
    {
        below.set(TaggedValue::fixnum(to_bottom as i64));
    }
    Some(region)
}

/// The raises in progress above `bottom` that owe their handler back below it:
/// for each, the register of its stub frame that says how far down, and how far
/// `bottom` is. `frames` and `words` are one stack's, the live one's or a
/// copy's, and `stub` is the code of a raise's stub frame.
fn raises_reaching_below<'a>(
    bottom: Depth,
    frames: Frames<'a>,
    words: &'a [ValueSlot],
    stub: TaggedValue,
) -> impl Iterator<Item = (&'a ValueSlot, usize)> {
    frames
        .map(|frame| (frame, (frame.register_base - HEADER_WORDS) * WORD_BYTES))
        .take_while(move |(_, pushed_at)| *pushed_at >= bottom.bytes())
        .filter(move |(frame, _)| frame.desc == stub)
        .map(move |(frame, pushed_at)| {
            let below = &words[frame.register_base + raise_step::DEPTH_BELOW as usize];
            (below, pushed_at - bottom.bytes())
        })
        .filter(|(below, to_bottom)| {
            let distance = below.get().as_fixnum();
            distance.is_some_and(|distance| distance as usize > *to_bottom)
        })
}

/// The registers of the stub frame each `before` thunk of a composable
/// invoke's extent re-entry runs under. See [`Instruction::ResumeComposableInvoke`].
pub(super) mod invoke_step {
    /// The delimited continuation being invoked. Held here, not only in a Rust
    /// local: an unrooted one at a collecting safe point would be freed while
    /// the thunks run, and each step reads its words again (#945).
    pub(in crate::runtime) const CONT: u16 = 0;
    /// The value the invoke delivers into the captured hole.
    pub(in crate::runtime) const VALUE: u16 = 1;
    /// Where the resumed computation returns, as a fixnum.
    pub(in crate::runtime) const DST: u16 = 2;
    /// Which of the continuation's extents this step is entering, as a fixnum.
    pub(in crate::runtime) const INDEX: u16 = 3;
    /// Where the thunk returns. Its value is discarded, but `Return` needs a
    /// slot to write into.
    pub(in crate::runtime) const THUNK_RESULT: u16 = 4;
    /// Window size of a stub frame.
    pub(in crate::runtime) const NUM_REGS: u16 = 5;
}

/// The one-instruction code object every step of a composable invoke runs.
///
/// # State contract
///
/// Returns loaded/cached stub code via runtime_stub. Changes only the code
/// store/cache; no frame is pushed and no Scheme code runs.
fn invoke_step_stub(state: &mut VmState) -> Result<CodeRef, VmError> {
    runtime_stub(
        state,
        |s| s.invoke_step_code,
        |s, id| s.invoke_step_code = Some(id),
        "invoke-step",
        || vec![Instruction::ResumeComposableInvoke],
        invoke_step::NUM_REGS,
    )
}

/// Push the stub carrying the rest of a composable invoke, and call the
/// `before` thunk of the extent at `index`.
///
/// The thunk runs under the **invoke site's** handler stack — no
/// `install_thunk_handlers` here, unlike `push_wind_step`. That difference is
/// the whole reason this exists rather than reusing the jump: a jump's target
/// replaces the machine, so the record's own stack is the only candidate; a
/// composable invoke's extends it, so the invoke site's stack is a prefix of
/// the right answer. Installing the record's raw list here loses the invoke
/// site's handlers and resurrects capture-site ones whose extent is over,
/// which is pinned in `tests/scheme/control/prompts.scm` ("a re-entry thunk runs under the invoke site's handler").
///
/// Closes the invoke's `window` (see [`invoke_delimited`]) once the stub
/// holds `cont` and `value`, before the call: a thunk may run a nested loop,
/// which polls.
///
/// # State contract
///
/// Requires the delimited handle, a valid captured-wind index and its
/// before thunk. Appends a rooted stub and calls the thunk under live handlers;
/// the call may change all dynamic state. Push the wind record only on resume.
pub(super) fn push_invoke_step(
    state: &mut VmState,
    cont: TaggedValue,
    value: TaggedValue,
    dst: u16,
    index: usize,
    thunk: TaggedValue,
    window: AssertNoGc,
) -> Result<(), VmError> {
    let code = invoke_step_stub(state)?;
    let base = push_stub_frame(state, code, invoke_step::NUM_REGS)?;
    state.execution.set_top(base, invoke_step::CONT, cont);
    state.execution.set_top(base, invoke_step::VALUE, value);
    state
        .execution
        .set_top(base, invoke_step::DST, TaggedValue::fixnum(dst as i64));
    state
        .execution
        .set_top(base, invoke_step::INDEX, TaggedValue::fixnum(index as i64));
    drop(window);

    // Nothing of the continuation is held across the call: its head is a
    // copy its callers read before, and the next step reads it again from
    // `CONT`, which roots it (#945). Until 4e.5 the callers held a clone of
    // the weak store's entry across it, which nothing the call reaches
    // collecting made sound (`docs/GC_DESIGN.md` §7, the invoke's window).
    //
    // A primitive thunk returns here and now; its value is discarded either
    // way, and the stub frame is left on top for the instruction to run.
    call_any(state, thunk, &[], invoke_step::THUNK_RESULT)?;
    Ok(())
}

/// The registers of the stub frame an abort's prompt handler is called from.
/// See [`abort_handler_stub`].
pub(super) mod abort_step {
    /// The procedure called: the prompt's handler, or the default handler
    /// for a prompt whose handler is `#f`.
    pub(in crate::runtime) const HANDLER: u16 = 0;
    /// The handler's first argument where it has one or two, otherwise the
    /// list of them.
    pub(in crate::runtime) const VAL: u16 = 1;
    /// The handler's second argument where it has exactly two; unspecified
    /// otherwise.
    pub(in crate::runtime) const VAL2: u16 = 2;
    /// Window size of the stub frame.
    pub(in crate::runtime) const NUM_REGS: u16 = 3;
    /// The shapes of the handler's call, each a stub of its own and an index
    /// into `VmState::abort_handler_codes`: one argument, two, or a list.
    /// One stub per shape rather than one that branches on a flag, so that
    /// a stub runs one instruction and is no wider for the second value.
    pub(in crate::runtime) const ONE: usize = 0;
    pub(in crate::runtime) const TWO: usize = 1;
    pub(in crate::runtime) const LIST: usize = 2;
    /// How many shapes there are.
    pub(in crate::runtime) const SHAPES: usize = 3;
}

/// What an abort's stub calls, and with what: `(handler, val, val2, shape)`
/// for [`abort_step`]'s registers and its stub. One or two values go to the
/// handler as they are, and no list is made for them; any other count goes
/// as a list. Two are inline because an abort carrying a value and the
/// continuation `call-with-composable-continuation` captured is the
/// protocol's usual way to hand a handler both: with a list for it, the
/// capture probe `abort100` read +3.86% instructions an abort against the
/// capture targets' basis and failed their gate; inline, about 500 fewer an
/// abort, it read -1.31% (#1029).
/// A prompt whose handler is `#f` has the default handler called with the
/// prompt's tag in front of the values: a primitive of the name the VM
/// intercepts, made here, since nothing binds it ([`DEFAULT_PROMPT_HANDLER`]).
///
/// # State contract
///
/// Allocates the list and, on its first use on a heap, the default
/// handler's procedure, and
/// nothing else. Polls nothing: the caller holds an `AssertNoGc` until the
/// stub holds what this answers.
fn abort_handler_call(
    state: &mut VmState,
    prompt: &crate::types::continuation::PromptFrame,
    values: &[TaggedValue],
) -> (TaggedValue, TaggedValue, TaggedValue, usize) {
    if prompt.handler == TaggedValue::FALSE {
        let heap = state.heap().borrow();
        // One a heap, since a program can abort without end (5c.5, #1055).
        let handler = heap.shared_primitive(
            "%default-prompt-handler",
            patina_core::procedure::Arity::Min(1),
            DEFAULT_PROMPT_HANDLER,
            None,
        );
        let args = heap.list_from_iter(std::iter::once(prompt.tag).chain(values.iter().copied()));
        return (handler, args, TaggedValue::UNSPECIFIED, abort_step::LIST);
    }
    match values {
        [one] => (
            prompt.handler,
            *one,
            TaggedValue::UNSPECIFIED,
            abort_step::ONE,
        ),
        [first, second] => (prompt.handler, *first, *second, abort_step::TWO),
        _ => {
            let args = state.heap().borrow().list_from_iter(values.iter().copied());
            (
                prompt.handler,
                args,
                TaggedValue::UNSPECIFIED,
                abort_step::LIST,
            )
        }
    }
}

/// The instruction an abort lands on, for its `shape` ([`abort_step`]): a
/// tail call of the handler with the abort's one value or two, or a tail
/// application of it to a list of the values (#1029).
///
/// A frame rather than a `call_any`, for the reason the value form of
/// `dynamic-wind` became a frame in #158: what the abort still owes once its
/// thunks have run is then a **pc**, which a continuation captured on the
/// way restores along with it. A tail call rather than a call, as Racket's
/// and the tree-walker's are: the handler's frame replaces the stub's and
/// returns to the prompt's caller, so a handler that aborts again, or loops
/// through its prompt, does not grow the stack.
///
/// # State contract
///
/// Returns loaded/cached stub code via runtime_stub. Changes only the code
/// store/cache; no frame is pushed and no Scheme code runs.
fn abort_handler_stub(state: &mut VmState, shape: usize) -> Result<CodeRef, VmError> {
    let (name, instruction) = match shape {
        abort_step::ONE => (
            "abort-handler",
            Instruction::TailCall {
                func: abort_step::HANDLER,
                args: vec![abort_step::VAL],
            },
        ),
        abort_step::TWO => (
            "abort-handler-2",
            Instruction::TailCall {
                func: abort_step::HANDLER,
                args: vec![abort_step::VAL, abort_step::VAL2],
            },
        ),
        _ => (
            "abort-handler-list",
            Instruction::TailApply {
                func: abort_step::HANDLER,
                args: vec![abort_step::VAL],
            },
        ),
    };
    runtime_stub(
        state,
        move |s| s.abort_handler_codes[shape],
        move |s, id| s.abort_handler_codes[shape] = Some(id),
        name,
        || vec![instruction],
        abort_step::NUM_REGS,
    )
}

/// Snapshot the frames between `prompt` and the live top as a delimited
/// continuation.
///
/// `hole` is where the capturing call would have written its own result —
/// what this continuation resumes into, in the innermost frame it captures.
/// Recorded only when there *is* an innermost frame: a
/// `call-with-composable-continuation` in tail position of the prompt body
/// has already popped that frame, and `hole` then names a register in a frame
/// below the prompt, which this continuation does not own.
///
/// Answers the continuation's object (#945), its extents' vectors and its
/// copy of the frames in its words, made with no copy between the live
/// stack and the words.
///
/// # State contract
///
/// Requires a current prompt index and a valid hole in the innermost
/// captured frame, if any. Reads all five dynamic components and returns a
/// detached continuation without changing them; the live handler stack may
/// keep the extent made of it, which only caches what it holds
/// (`HandlerStack`). The caller holds an `AssertNoGc` over the call, and
/// roots the object before any safe point.
pub(super) fn capture_delimited(state: &mut VmState, prompt_idx: usize, hole: u16) -> TaggedValue {
    let prompt = &state.execution.prompts()[prompt_idx];
    // A prompt's recorded depths can outrun the stacks they index: a `raise`
    // pops the handler entry it is running *before* calling it, so a handler
    // that aborts to a prompt established under itself arrives with
    // `exception_handlers` shorter than the prompt recorded. Clamped, not
    // sliced — nothing above the boundary is left to capture — and clamped for
    // all three, since the same "recorded against a stack that has since
    // shrunk" applies to a jump popping winds mid-travel. Slicing panicked.
    let depth_at_capture = prompt.stack_depth.min(state.execution.depth());
    let wind_depth_at_capture = prompt.dynamic_wind_depth.min(state.execution.winds().len());
    let handler_depth_at_capture = prompt
        .exception_handler_depth
        .min(state.execution.handlers().len());
    let empty = state
        .execution
        .stack()
        .words_above(depth_at_capture.bytes())
        == 0;
    // An empty capture is the identity continuation, and it carries no dynamic
    // environment at all — no frames to run under means nothing for prompts,
    // handlers or extents to belong to, and an identity invoke appends no
    // frame whose return could sweep them back off. Established here rather
    // than assumed at the invoke: an extent open inside the prompt body should
    // always have a frame of its own (`PushWind` is followed by `PopWind` in
    // the same code object, so the frame running them cannot tail-call away),
    // but a release build that met a counter-example would silently re-enter
    // nothing and push records nothing pops.
    let (shared, execution) = state.heap_and_execution();
    let guard = shared.borrow();
    let heap = &guard;
    let dynamic_winds = if empty {
        Extent::EMPTY
    } else {
        Extent::capture(heap, &execution.winds()[wind_depth_at_capture..])
    };
    // Everything above the delimiting prompt is *inside* the captured region
    // and belongs to the continuation: for prompts the slice above
    // `prompt_idx`, for handlers the slice above the length the prompt
    // recorded.
    //
    // Except when nothing was captured. An empty capture is the identity
    // continuation — `(k v)` is `v`, no code runs — so there is no region for
    // a dynamic environment to belong to, and taking one would only leak it:
    // an identity invoke appends no frame whose return could sweep it back
    // off. (The set is not always empty: `with-exception-handler` tail-called
    // from a prompt body installs at the prompt's own depth.)
    //
    // Only the handlers above the length the prompt recorded, never one
    // installed outside it (D7 on #782): the matrix's
    // `resume+outer-handler` rows pin that an invoke under another handler
    // does not get the capture site's outer one back for the resumed body.
    // The wind records captured above are not trimmed: each still carries
    // the whole handler stack of its own `dynamic-wind` call, outer handlers
    // included, and an escape out of a resumed region runs its `after`
    // under them, on both backends today; whether to trim them is the
    // owner's question on #945.
    // Where the prompt recorded no handler, the slice is the whole stack,
    // and the extent the live stack keeps is taken.
    let (prompt_stack, exception_handlers) = if empty {
        (Extent::EMPTY, Extent::EMPTY)
    } else {
        let handlers = handler_depth_at_capture..execution.handlers().len();
        (
            Extent::capture(heap, &execution.prompts()[prompt_idx + 1..]),
            execution.capture_handler_range(heap, handlers),
        )
    };
    // The hole is dead by construction — the capturing call never returns a
    // value into it — and is cleared in the copy, not kept as it stands,
    // where the object's allocation clears the copy's dead registers
    // (`gc_roots::retire_snapshot`, #906, as `call/cc`'s is).
    let deliver_reg = (!empty).then_some(hole);
    drop(guard);
    let head = VmDelimitedContinuation {
        dynamic_winds,
        deliver_reg,
        depth_at_capture,
        wind_depth_at_capture,
        handler_depth_at_capture,
        prompt_stack,
        exception_handlers,
    };
    let held = hold_raises_to_region(state, depth_at_capture);
    let frames = match &held {
        Some(region) => CaptureFrames::Copy(region),
        None => CaptureFrames::Live(depth_at_capture),
    };
    state.alloc_vm_delimited_continuation(head, frames)
}

/// How an invoke of a delimited continuation ended.
enum DelimitedInvoke {
    /// Its frames are on the stack and running, the value delivered into the
    /// hole they were waiting on. Whatever they return goes to the `dst` the
    /// invoke named.
    ///
    /// Reported to every caller as a pushed frame, never as a parked escape.
    /// A composable continuation *returns*, so a caller with Rust work left
    /// — a `call-with-values` consumer to apply, a jump to finish, a handler
    /// entry to re-push — is still owed that work; the escape sentinel tells
    /// it the opposite.
    Resumed,
    /// It captured no frames, so it is the identity continuation: the value
    /// it was invoked with *is* its result, and the caller places that value
    /// the way it places any other immediate one.
    ///
    /// It hands back the caller's `AssertNoGc`, for the caller to drop once
    /// it has placed the value: until then the value is in Rust alone, and
    /// may be a `#<values>` built for this invoke that nothing else holds.
    Identity(AssertNoGc),
}

/// Invoke a delimited (composable) continuation: re-enter the extents it
/// captured, append its frames to the live stack, and deliver `value` into
/// the hole the innermost one is waiting on.
///
/// `dst` is where the *resumed computation's* value goes — the register the
/// `(k v)` call would have written. The captured frames still return to the
/// prompt they were captured under, which is not where this invoke happened
/// and, after an abort, is not on the stack at all, so the outermost one is
/// re-pointed here.
///
/// Delivering into the hole and re-pointing that return are the two halves of
/// resuming `(list 'got ␣)` with `10` and getting `(got 10)` back. Appending
/// the frames alone gives neither: the resumed computation reads a register
/// nothing wrote, and its value returns to a register no one reads. That is
/// what this used to do, in two copies (issue #160).
///
/// **The extents are re-entered a step at a time, each under a stub frame**
/// (issue #167). The thunks used to run on a nested Rust loop, so a
/// continuation captured in one and re-entered restarted that thunk from the
/// top and lost the resumed value — #157's signature, on the last of the four
/// places that ran wind thunks. `cont` is the continuation's *handle*, not
/// just its payload, because the stub carries it across those steps.
///
/// `window` is the caller's `AssertNoGc`, opened before `value` was built
/// and, in tail position, before the pop that took `cont` and `value` out of
/// the invoking frame — after the read of `dc`, `cont`'s head, while `cont`
/// is still where the caller found it. No safe point may run until the
/// captured frames are appended and `value` delivered, until
/// `push_invoke_step` has written `cont` and `value` into the stub, which
/// closes it, or, for the identity continuation, until the caller has
/// placed `value` (#624): `cont` and the extents `dc` holds by value are in
/// Rust alone until then (#945).
///
/// # State contract
///
/// Requires a live caller, matching handle/payload and caller-relative dst.
/// Identity leaves state unchanged. Otherwise schedules entry thunks or appends
/// the captured region; a successful resume extends rather than replaces the
/// machine, while a thunk can escape and change every dynamic component.
fn invoke_delimited(
    state: &mut VmState,
    cont: TaggedValue,
    dc: VmDelimitedContinuation,
    value: TaggedValue,
    dst: u16,
    window: AssertNoGc,
) -> Result<DelimitedInvoke, VmError> {
    if dc.deliver_reg.is_none() {
        // An empty capture is the identity continuation, and carries no
        // extents either: `capture_delimited` keys `deliver_reg` and
        // `dynamic_winds` on the same `frames.is_empty()` test twelve lines
        // apart, so this is established by construction rather than checked
        // here — an assert restating it could not fail.
        return Ok(DelimitedInvoke::Identity(window));
    }
    let first = dc.dynamic_winds.get(&state.heap().borrow(), 0);
    match first {
        // Nothing to re-enter, which is the common case: finish here rather
        // than pay a stub frame to discover there is no thunk to run.
        None => finish_delimited_invoke(state, cont, &dc, value, dst)?,
        Some(record) => push_invoke_step(state, cont, value, dst, 0, record.before, window)?,
    }
    Ok(DelimitedInvoke::Resumed)
}

/// Append the captured region and deliver — everything a composable invoke
/// owes once its extents have been re-entered.
///
/// Reached directly when there were none, and from
/// [`Instruction::ResumeComposableInvoke`] when the last `before` thunk has
/// returned. `wind_base` is *derived* rather than carried: by the time this
/// runs, every captured record has been pushed, so the base they start at is
/// what is left when their count is taken off the top.
///
/// `cont` is the continuation, whose head is `dc`: its frames are read in
/// its words, where it is rooted or held within the instruction (#945).
///
/// # State contract
///
/// Requires a nonempty captured region with a deliver_reg, and all of its
/// wind records already appended to the live wind stack. Appends relocated
/// frames/registers/prompts/handlers and delivers value; leaves winds in place.
pub(super) fn finish_delimited_invoke(
    state: &mut VmState,
    cont: TaggedValue,
    dc: &VmDelimitedContinuation,
    value: TaggedValue,
    dst: u16,
) -> Result<(), VmError> {
    // A re-entry grows the stack by the whole captured region with no frame
    // entry (#907): refused where it would pass the cap. Short of that, the
    // poll on the generic call's return raises `&stack-exhausted` once the
    // region has taken the stack to the soft limit.
    let bytes = (state.heap().borrow())
        .vm_delimited_continuation_words(cont)
        .map(|words| VmDelimitedContinuation::stack(words).bytes())
        .expect("the invoke's continuation is a delimited one");
    state.check_stack_bytes(bytes)?;
    // The cap is within the stack's reservation, so the append has room;
    // were it refused, nothing has been appended (#908's 7c).
    let appended = {
        let (heap, execution) = state.heap_and_execution();
        let heap = heap.borrow();
        let words = heap
            .vm_delimited_continuation_words(cont)
            .expect("the invoke's continuation is a delimited one");
        execution.append_delimited(&heap, words, dc, value, dst)?
    };
    match appended {
        Ok(()) => Ok(()),
        Err(refused) => Err(state.no_stack_room(refused)),
    }
}

/// [`invoke_delimited`] for an invoke in tail position: the invoking frame is
/// done, so it is popped first and the resumed computation returns to *its*
/// caller — otherwise the appended frames would return into a frame whose
/// only remaining act is to return again.
///
/// Returns what a tail dispatch returns: `Ok(Some(v))` when the popped frame
/// was the loop's own, and `Ok(None)` when the value went to a live caller or
/// the continuation's frames are now running.
///
/// # State contract
///
/// Requires a live tail-call frame and matching handle/payload. Pops its
/// frame/window before invoking; may change all five dynamic components.
/// Some is normal driver completion, None schedules/returns into a caller;
/// propagate any escape before further cleanup.
///
/// `window` is the caller's `AssertNoGc`, open across the pop, which frees
/// the register window that may have held `cont` and `value`, and opened
/// before `value` was built if the caller built it ([`invoke_delimited`]).
pub(super) fn tail_invoke_delimited(
    state: &mut VmState,
    cont: TaggedValue,
    dc: VmDelimitedContinuation,
    value: TaggedValue,
    exit_depth: Depth,
    window: AssertNoGc,
) -> Result<Option<TaggedValue>, VmError> {
    let frame = state.execution.pop_frame();
    let return_reg = frame.return_reg;

    match invoke_delimited(state, cont, dc, value, return_reg, window)? {
        DelimitedInvoke::Resumed => Ok(None),
        // The identity continuation passes the value straight through, so
        // this is an ordinary tail return — the same close-out a primitive in
        // tail position takes, `Return`'s empty-stack guard included: an
        // abort truncates to its prompt, which may be below this loop's exit
        // depth, and the frame just popped can be the last one.
        DelimitedInvoke::Identity(window) => {
            let depth = state.execution.depth();
            if depth == exit_depth || depth == Depth::BASE {
                return Ok(Some(value));
            }
            state
                .execution
                .return_into(ReturnFrame::Top, return_reg, value)?;
            drop(window);
            pop_resolved_extents(state, exit_depth);
            Ok(None)
        }
    }
}

/// What `(k …)` delivers: `(k v)` delivers `v`; `(k)` and `(k v1 v2 …)`
/// deliver a `#<values>` object, exactly as `(values …)` would return one — so
/// a producer that escapes through a continuation still hands
/// `call-with-values` its values.
///
/// Built only once the callee is known to be a continuation. It used to be the
/// first thing the continuation probe did, so every non-continuation callee
/// that reached it paid a `Vec` (and, for other than one argument, a heap
/// allocation) to decline.
///
/// # State contract
///
/// May allocate a multiple-values heap object; leaves all dynamic stacks
/// and registers unchanged. Protect the result until it is stored or parked.
fn deliver_value(state: &mut VmState, args: &[TaggedValue]) -> TaggedValue {
    state.heap().borrow().values_of(args)
}

/// Try to call `func_val` as a primitive. Returns `Some(result)` if it was a
/// primitive, `None` if it's a VM closure (caller should push a frame instead).
/// If `func_val` is a primitive procedure, return it. This is only a type
/// check — no argument copying — so call sites can hand their argument
/// vector to `call_primitive_proc` by move exactly when it will be consumed,
/// instead of cloning it defensively before knowing the callee's kind.
///
/// # State contract
///
/// Read-only heap classification; no Scheme call or VM state mutation.
fn primitive_procedure(state: &VmState, func_val: TaggedValue) -> Option<Rc<Procedure>> {
    state.heap().borrow().get_procedure(func_val)
}

/// Park `value` for the dispatch loop that owns the resumed frame and return
/// the sentinel that unwinds the Rust frames in between.
///
/// Always an unwind, never a return. The frames now on `state` may belong to
/// any enclosing dispatch loop — or to none of them, if the escape targets a
/// frame further out — and only `run_loop_until` knows its own `exit_depth`,
/// so it is the one place allowed to decide whether to resume or exit. Every
/// synchronous boundary in between (a primitive's callback, say) sees the
/// sentinel and learns that the value is the resumed computation's, not its
/// own — which is the whole difference between writing a register in a live
/// frame and writing one in a frame that no longer exists.
///
/// `value` is what the continuation *delivers*
/// ([`deliver_value`]), which for `(k)` and `(k v1 v2 …)` is a `#<values>`
/// object rather than the first argument. The two invoke paths used to park
/// different things — `ResumeWindJump` the delivered value, the direct path
/// `args[0]` — so the same `(k 1 2)` carried different values depending on
/// whether the jump happened to cross a wind.
///
/// # State contract
///
/// Sets only pending_escape and returns the nonlocal-transfer sentinel.
/// The caller must already have scheduled/restored the transfer target;
/// return the sentinel immediately, without additional dynamic-stack cleanup.
pub(super) fn park_escape(state: &mut VmState, value: TaggedValue) -> VmError {
    state.pending_escape = Some(value);
    VmError::ContinuationEscape
}

/// [`park_escape`] for a transfer that installed a landing to run, rather than
/// unwinding to one that was already there. See [`VmState::pending_transfer`].
///
/// An abort with an extent to leave parks this way at every step of its
/// travel: here in [`abort_to_prompt`] for the first, and in `ResumeWindJump`
/// for each after it, since the loop that ran the thunk in between cleared the
/// flag on its way into the thunk (#342).
///
/// # State contract
///
/// Sets pending_transfer as well as pending_escape for an abort landing.
/// Leaves all dynamic stacks as prepared by the caller and returns the sentinel.
pub(super) fn park_transfer(state: &mut VmState, value: TaggedValue) -> VmError {
    state.pending_transfer = true;
    park_escape(state, value)
}

/// Dispatch a call to an arbitrary callee value — the body of the `Call`
/// instruction, also used by `CallPrimitive`'s deopt path and, through
/// [`call_any`], by every caller that dispatches a callee without an
/// instruction behind it.
///
/// On return the callee has either delivered its value into `dst` or pushed a
/// frame for the dispatch loop to run; a control transfer out of it is an
/// `Err` ([`park_escape`]), never an `Ok`.
///
/// # State contract
///
/// Requires a live caller and valid caller-relative dst. Ok delivers a
/// value there or leaves frames scheduled; a callee may change all five dynamic
/// components. On Err, propagate before storing a result or sweeping extents.
pub(super) fn call_value(
    state: &mut VmState,
    func_val: TaggedValue,
    arg_vals: &[TaggedValue],
    dst: u16,
) -> Result<(), VmError> {
    // The callee is almost always a plain closure, and the callable heap
    // types are mutually exclusive — so probe the closure case first and
    // let the common path pay one type check instead of failing the four
    // rarer probes below (control primitive, primitive, parameter,
    // continuation) on every call. Keep the probed code id so the closure
    // branch doesn't resolve it a second time.
    let closure_code = CodeRef::of_closure(&state.heap().borrow(), func_val);
    call_value_with_probe(state, func_val, closure_code, arg_vals, dst)
}

/// `call_value` for a callee whose closure probe already ran — the `Call`
/// arm's non-closure branch passes `None` so the probe isn't repeated.
///
/// # State contract
///
/// Same entry/exit contract as call_value. A supplied code id must be the
/// verified closure probe for func_val; None runs the non-closure probes.
pub(super) fn call_value_with_probe(
    state: &mut VmState,
    func_val: TaggedValue,
    closure_code: Option<CodeRef>,
    arg_vals: &[TaggedValue],
    dst: u16,
) -> Result<(), VmError> {
    if closure_code.is_none() {
        // The calling frame awaits the callee's value: one that answers here
        // and now is written into `dst` by `return_into`, after whatever
        // frames its callbacks ran above the caller (#904).
        state.execution.mark_awaiting();
        // Intercept higher-order control primitives that need VM cooperation.
        if let Some(ctrl) = vm_control_primitive(state, func_val) {
            return handle_control_primitive(state, ctrl, arg_vals, dst);
        }
        if let Some(prim) = primitive_procedure(state, func_val) {
            if let Some(index) = suspendable_index(state, &prim) {
                return start_resumable(state, index, arg_vals, dst);
            }
            let result = call_primitive_proc(state, &prim, arg_vals);
            state
                .execution
                .return_into(ReturnFrame::Top, dst, result?)?;
            return Ok(());
        }
        if let Some(index) = parameter_set_call(state, func_val, arg_vals) {
            return start_resumable(state, index, &[func_val, arg_vals[0]], dst);
        }
        if let Some(result) = try_call_parameter(state, func_val, arg_vals) {
            state
                .execution
                .return_into(ReturnFrame::Top, dst, result?)?;
            return Ok(());
        }
        if let Some(delivered) = try_invoke_full_continuation(state, func_val, arg_vals)? {
            return Err(park_escape(state, delivered));
        }
        if let Some(dc) = state.delimited_continuation(func_val) {
            let window = AssertNoGc::new(state.heap());
            let value = deliver_value(state, arg_vals);
            if let DelimitedInvoke::Identity(_window) =
                invoke_delimited(state, func_val, dc, value, dst, window)?
            {
                // The identity continuation resumes nothing, so nothing will
                // deliver `value` but this.
                state.execution.return_into(ReturnFrame::Top, dst, value)?;
            }
            return Ok(());
        }
    }
    let code = match closure_code {
        Some(code) => code,
        None => {
            // A `Step::Eval`'s unit, which `resume_stub`'s frame enters by
            // its descriptor with no closure (decision D4 on #782, #943): no
            // program value is a descriptor, so only that frame's `CALLEE`
            // register gets here with one.
            if let Some(code) = eval_unit_code(state, func_val) {
                let depth = state.execution.depth();
                call_closure_resolved(state, CallFrame::NO_CLOSURE, code, arg_vals, dst)?;
                state.note_unit_entered(func_val, depth);
                return Ok(());
            }
            // Not callable: resolve_closure produces the standard type error.
            resolve_closure(state, func_val)?
        }
    };
    call_closure_resolved(state, func_val, code, arg_vals, dst)
}

/// The code of a `Step::Eval`'s unit, if `func_val` is its descriptor
/// (`resume_step::CALLEE`). Out of line and cold: every other callee that
/// reaches it is about to be refused as no procedure.
#[cold]
#[inline(never)]
fn eval_unit_code(state: &VmState, func_val: TaggedValue) -> Option<CodeRef> {
    let heap = state.heap().borrow();
    if !heap.is_vm_code(func_val) {
        return None;
    }
    CodeRef::of(&heap, func_val)
}

/// Dispatch a call to an arbitrary callee value in tail position — the body
/// of the `TailCall` instruction, also used by the deopt path of tail-shaped
/// primitive sites (PRD P8.2). Primitives and parameters run with the frame
/// still on the stack, then pop it and deliver straight to the caller; a
/// control primitive pops it first and is dispatched from the caller, except
/// `apply`, which is a tail call of its procedure; closures reuse the current
/// frame's register window. Returns `Some(value)` when the enclosing
/// `run_loop_until` must exit with `value`.
///
/// **A primitive runs before the frame is popped**, as any tail callee runs
/// with its caller still returning through it. Until continuations carried
/// their re-entry boundaries (`VmState::reentry`, #469) this was also how an
/// escape out of the primitive's callback was told — by a shallower stack —
/// and popping first put the primitive at exactly the depth a continuation
/// captured just outside the tail call restores to (#420).
///
/// # State contract
///
/// Requires a live tail-call frame above its caller and the driver exit
/// depth. May reuse/pop the frame and change all dynamic components. Some
/// means normal driver completion; None means continue with current state.
/// Transfers propagate as Err, never as a normal return value.
pub(super) fn tail_call_value(
    state: &mut VmState,
    func_val: TaggedValue,
    arg_vals: &[TaggedValue],
    exit_depth: Depth,
) -> Result<Option<TaggedValue>, VmError> {
    // Same closure-first probe as `call_value` — see there for why probe
    // order is safe.
    let closure_code = CodeRef::of_closure(&state.heap().borrow(), func_val);
    tail_call_value_with_probe(state, func_val, closure_code, arg_vals, exit_depth)
}

/// `tail_call_value` for a callee whose closure probe already ran — the
/// `TailCall` arm's non-closure branch passes `None`.
///
/// # State contract
///
/// Same entry/exit contract as tail_call_value. The optional code id must
/// come from a verified closure probe for func_val.
pub(super) fn tail_call_value_with_probe(
    state: &mut VmState,
    func_val: TaggedValue,
    closure_code: Option<CodeRef>,
    arg_vals: &[TaggedValue],
    exit_depth: Depth,
) -> Result<Option<TaggedValue>, VmError> {
    if closure_code.is_none() {
        // Intercept higher-order control primitives in tail position.
        // Strategy: pop the current frame first (simulating "already
        // returned"), then dispatch the primitive as if called from the
        // parent frame.
        if let Some(ctrl) = vm_control_primitive(state, func_val) {
            // `apply` in tail position is a tail call of its procedure, and
            // goes the way that tail call would, with this frame still on the
            // stack. Popping it first ran a primitive procedure at the depth
            // of this frame's caller, where a continuation its callback
            // invokes restores to — `across_reentry` saw no shallower stack,
            // and `((as-value apply) member (list 2 lst esc))` inside a
            // `call/cc` lost the escape its comparator made (#420).
            if ctrl == VmControlPrimitive::Apply {
                let (callee, call_args) = apply_call(state, arg_vals)?;
                return tail_call_value(state, callee, &call_args, exit_depth);
            }
            let frame = state.execution.pop_frame();
            let return_reg = frame.return_reg;

            let depth = state.execution.depth();
            // Now at depth N-1. Handle with dst = return_reg (slot in frame
            // N-2). (At exit depth, return_reg is still the right dst — not
            // 0, which could clobber live registers like MutableCell
            // pointers.)
            //
            // The extents keyed on the popped frame stay open across the
            // dispatch: a `raise` in tail position must still find the
            // handler its thunk was called under.
            handle_control_primitive(state, ctrl, arg_vals, return_reg)?;
            // The control primitive has completed. If it delivered its
            // result without pushing a frame, the tail call has returned and
            // the popped frame's extents close now, as after `Return`; a
            // frame it did push closes them when that frame returns. Then,
            // if this is the exit depth, the enclosing loop is done.
            if state.execution.depth() == depth {
                pop_resolved_extents(state, exit_depth);
            }
            if state.execution.depth() == exit_depth {
                let result = answered(state, return_reg);
                return Ok(Some(result));
            }
            return Ok(None);
        }

        // Primitives in tail position: call them, write result to current
        // frame's return_reg, then simulate a Return.
        //
        // Probed before continuations, matching `call_value_with_probe`'s
        // order. The two are interchangeable — the callable heap variants are
        // mutually exclusive, the same argument the closure-first probe above
        // rests on — and a primitive callee is far commoner than a
        // continuation, so this saves the two heap borrows
        // `try_invoke_continuation` spends before it can decline.
        if let Some(prim) = primitive_procedure(state, func_val) {
            if let Some(index) = suspendable_index(state, &prim) {
                return tail_start_resumable(state, index, arg_vals, exit_depth);
            }
            let result = call_primitive_proc(state, &prim, arg_vals)?;
            let frame = state.execution.pop_frame();
            if state.execution.depth() == exit_depth {
                return Ok(Some(result));
            }
            let return_reg = frame.return_reg;
            state
                .execution
                .return_into(ReturnFrame::Top, return_reg, result)?;

            // The popped frame's extents close now, as after `Return`.
            pop_resolved_extents(state, exit_depth);
            return Ok(None);
        }

        // Continuation invocation in tail position.
        if let Some(delivered) = try_invoke_full_continuation(state, func_val, arg_vals)? {
            return Err(park_escape(state, delivered));
        }
        if let Some(dc) = state.delimited_continuation(func_val) {
            // Opened before `value` is built: a `#<values>` built here is
            // held by nothing else.
            let window = AssertNoGc::new(state.heap());
            let value = deliver_value(state, arg_vals);
            return tail_invoke_delimited(state, func_val, dc, value, exit_depth, window);
        }

        // Parameters in tail position: same as primitives, and a set through
        // `%parameter-set!`, whose converter the machine calls.
        if let Some(index) = parameter_set_call(state, func_val, arg_vals) {
            let args = [func_val, arg_vals[0]];
            return tail_start_resumable(state, index, &args, exit_depth);
        }
        if let Some(result) = try_call_parameter(state, func_val, arg_vals) {
            let result = result?;
            let frame = state.execution.pop_frame();
            if state.execution.depth() == exit_depth {
                return Ok(Some(result));
            }
            let return_reg = frame.return_reg;
            state
                .execution
                .return_into(ReturnFrame::Top, return_reg, result)?;

            pop_resolved_extents(state, exit_depth);
            return Ok(None);
        }
    }

    let new_code = match closure_code {
        Some(code) => code,
        // Not callable: resolve_closure produces the standard type error.
        None => resolve_closure(state, func_val)?,
    };
    tail_call_closure_resolved(state, func_val, new_code, arg_vals)?;
    Ok(None)
}

/// The tail-position closure branch of `tail_call_value`, shared with the
/// `TailCall` instruction's closure fast path: reuse the current frame's
/// register window for the resolved callee.
///
/// # State contract
///
/// Requires a live tail-call frame and a verified closure/code-id pair.
/// Checks arity, reuses its window and resets its pc/closure/code; may grow
/// registers. Preserves frame count and winds/prompts/handlers.
pub(super) fn tail_call_closure_resolved(
    state: &mut VmState,
    func_val: TaggedValue,
    new_code: CodeRef,
    arg_vals: &[TaggedValue],
) -> Result<(), VmError> {
    // The top frame's code word and base alone: a view of the whole frame
    // reads its five header words, each behind a range check, where the
    // tail call needs none of them (GC stage 4d.7b, #908).
    let top_code = state
        .execution
        .top_desc()
        .expect("tail call with empty frame stack");
    if top_code.raw() == new_code.desc.raw() {
        let base = state.execution.top_base();
        return self_tail_call(state, base, &new_code, func_val, arg_vals);
    }
    tail_call_other_closure(state, func_val, new_code, arg_vals)
}

/// [`tail_call_closure_resolved`] for a callee that is not the top frame's
/// own code, which the `TailCall` instruction has already told from the
/// code it is running: the window is given to the callee's code.
///
/// # State contract
///
/// As `tail_call_closure_resolved`'s, and `new_code_id` is not the id of the
/// top frame's code.
pub(super) fn tail_call_other_closure(
    state: &mut VmState,
    func_val: TaggedValue,
    new_code: CodeRef,
    arg_vals: &[TaggedValue],
) -> Result<(), VmError> {
    check_arity(new_code.arity, arg_vals.len())?;

    let arity = new_code.arity;
    let base = match state.execution.tail_replace(new_code, func_val) {
        Ok(base) => base,
        Err(refused) => return Err(state.no_stack_room(refused)),
    };
    store_args_in_window(state, base, arity, arg_vals);
    // The callee's entry, in the reused window (§12, #700).
    super::vm_state::poll(state)?;
    Ok(())
}

/// Tail call whose callee is the current frame's own code object — the
/// `(define (loop …) … (loop …))` shape. No store lookup, no `Rc` churn,
/// no window grow: the window is already sized for this code. The closure
/// field still updates — a different instance of the same code (different
/// captures) tail-calls itself under the same code id.
///
/// # State contract
///
/// Requires base and code from the current frame and a callee with that
/// same code id. Updates its argument window, pc and closure; preserves
/// frame count, code and all three dynamic-context stacks.
pub(super) fn self_tail_call(
    state: &mut VmState,
    base: usize,
    code: &CodeBody,
    func_val: TaggedValue,
    arg_vals: &[TaggedValue],
) -> Result<(), VmError> {
    check_arity(code.arity, arg_vals.len())?;
    store_args_in_window(state, base, code.arity, arg_vals);
    state.execution.restart_closure(func_val, code);
    // The frame's entry again: the poll every loop passes (§12, #700).
    super::vm_state::poll(state)?;
    Ok(())
}

/// Execute a compile-time-resolved primitive call: the shared back end of
/// `CallPrimitive` and every inline opcode's slow path. Checks the shadow
/// bit — a rebound name deoptimizes to name-lookup dispatch, preserving
/// redefinition semantics — otherwise dispatches through the registry by
/// index. Returns `Some(value)` when the tail deopt path completes this
/// driver's frame, as [`tail_call_value`] specifies. Transfers propagate as
/// errors with a parked value on both paths.
///
/// # State contract
///
/// Requires the current base, registry id, the site's link index, valid
/// argument values and dst; pc is already past the instruction, whose frame
/// is the top one. A rebound callee can change all five dynamic components.
/// Some finishes the driver normally, None continues; Err may carry a parked
/// escape and must be propagated before any result write.
#[allow(clippy::too_many_arguments)]
pub(super) fn exec_call_primitive(
    state: &mut VmState,
    base: usize,
    func_id: PrimitiveFnId,
    link: LinkIdx,
    arg_vals: &[TaggedValue],
    dst: u16,
    exit_depth: Depth,
) -> Result<Option<TaggedValue>, VmError> {
    if state.is_primitive_shadowed(func_id.0 as usize) {
        // The site's operand is read only here, through the table of the
        // frame running it, the instruction's own unit, linked where it was
        // compiled (#836), so the unshadowed path passes a `u32` and reads no
        // table.
        let frame = state.execution.top_frame().expect("no active frame");
        // The top frame's code, which its frame roots.
        let code = state.code_ref(frame.desc)?;
        debug_assert_eq!(
            frame
                .pc
                .checked_sub(1)
                .and_then(|pc| code.instructions.get(pc))
                .and_then(Instruction::link),
            Some(link),
            "the top frame is not running the primitive site"
        );
        // The frame's unit's table, its descriptor's (#946): a count, on
        // the deopt path alone.
        let links = (state.heap().borrow().vm_code_links(frame.desc))
            .expect("a running descriptor holds its unit's table");
        let func_val = {
            let heap = state.heap().borrow();
            links.get(&heap, link)
        };
        let func_val = match func_val {
            Some(func_val) => func_val,
            None => load_global_cold(state, &links, link)?,
        };
        // Tail-shape detection (PRD P8.2): pass 5 lowers a tail-position
        // primitive site to `<prim-op> dst; Return dst`. When the deopt
        // replaces the primitive with a closure call, that shape must stay a
        // proper tail call (R7RS §3.5), or mutual tail recursion through the
        // rebound site grows the frame stack. The check reads the actual
        // next instruction — it cannot go stale, and a coincidental match is
        // semantically a tail call anyway. On the tail path the callee
        // returns directly to this frame's caller; the `Return` is never
        // executed.
        let is_tail_site = matches!(
            code.instructions.get(frame.pc),
            Some(Instruction::Return { val }) if *val == dst
        );
        // Either call is a generic call, so its return is a poll site (§12,
        // #700): a continuation the name was rebound to lands at a pc no
        // entry poll sees.
        if is_tail_site {
            let exit = tail_call_value(state, func_val, arg_vals, exit_depth)?;
            if exit.is_none() {
                super::vm_state::poll(state)?;
            }
            return Ok(exit);
        }
        call_value(state, func_val, arg_vals, dst)?;
        super::vm_state::poll(state)?;
        return Ok(None);
    }
    exec_call_primitive_direct(state, base, func_id, arg_vals, dst)
}

/// The slow path of an arithmetic opcode, whose operands are not both
/// fixnums: `op`'s answer for two flonums, and [`exec_call_primitive`]'s for
/// any others, `op` answering `None`, and where the name is rebound (5f.2,
/// #1058). `op` is what the registry's handler answers two flonums by
/// (`Heap::flonum_add` and the rest), so the two answer alike. It is a
/// function of its own because the dispatch loop holds no more than fixnums
/// need: with the flonums' code in it, `tak` took 3% more instructions.
///
/// # State contract
///
/// [`exec_call_primitive`]'s.
#[allow(clippy::too_many_arguments)]
#[inline(never)]
pub(super) fn exec_flonum_op(
    state: &mut VmState,
    base: usize,
    func_id: PrimitiveFnId,
    link: LinkIdx,
    arg_vals: &[TaggedValue],
    dst: u16,
    exit_depth: Depth,
    op: impl FnOnce(&Heap, TaggedValue, TaggedValue) -> Option<TaggedValue>,
) -> Result<Option<TaggedValue>, VmError> {
    if let &[x, y] = arg_vals
        && !state.is_primitive_shadowed(func_id.0 as usize)
    {
        let result = op(&state.heap().borrow(), x, y);
        if let Some(result) = result {
            state.execution.set_top(base, dst, result);
            return Ok(None);
        }
    }
    exec_call_primitive(state, base, func_id, link, arg_vals, dst, exit_depth)
}

/// Dispatch to the registry primitive at `func_id` by index, with no
/// shadow check: the `CallPrimitiveDirect` site names the procedure itself,
/// not a global that could since have been rebound, so there is nothing to
/// deoptimize to. Also the tail of [`exec_call_primitive`] once it has
/// established the site is not shadowed.
///
/// # State contract
///
/// Requires a valid immutable registry id and current base/dst. A callback
/// can change every dynamic component. Normal completion writes dst and
/// returns None, or for a resumable primitive's call pushes `resume_stub`'s
/// frame, which writes dst when it returns; an escape propagates before that
/// write, with landing intact.
pub(super) fn exec_call_primitive_direct(
    state: &mut VmState,
    base: usize,
    func_id: PrimitiveFnId,
    arg_vals: &[TaggedValue],
    dst: u16,
) -> Result<Option<TaggedValue>, VmError> {
    let index = func_id.0 as usize;
    // A primitive that takes the context is called here, with no
    // `ApplyContext` and no `Step` between: it cannot call back (#706), and
    // only a read about to wait asks for anything (`cx_call_failed`).
    if let Some(handler) = state.primitive_registry().cx_handler(index) {
        state
            .primitive_registry()
            .check_arity(index, arg_vals.len())
            .map_err(eval_to_vm_error)?;
        return match state.call_cx(handler, arg_vals) {
            Ok(value) => {
                state.execution.set_top(base, dst, value);
                Ok(None)
            }
            Err(error) => cx_call_failed(state, base, dst, error),
        };
    }
    let registry = Rc::clone(state.primitive_registry());
    let ctx = VmApplyContext {
        state: state as *mut VmState,
    };
    // The calling frame awaits the primitive's value, which may come after
    // a callback's frames ran above it (#904).
    state.execution.mark_awaiting();
    let step = vm_step(state, registry.start(index, arg_vals, &ctx))?;
    // No frame check here: a continuation escaping out of a re-entrant
    // primitive is signalled at the boundary (`across_reentry`) and unwinds
    // through the `?` above, so by this point the frames are the ones this
    // call started with. An earlier fix guarded it here instead, which caught
    // only primitives in call position.
    match step {
        // Into the frame the call started in: a callback's frames may have
        // run above it, and returned.
        VmStep::Done(result) => {
            state
                .execution
                .return_into(ReturnFrame::TopAt(base), dst, result)?
        }
        // A resumable primitive's call or collection runs in `resume_stub`'s
        // frame, which returns the primitive's value to `dst` (#477, #478,
        // #639).
        VmStep::Suspend(suspension) => push_resume_frame(state, index, suspension, dst)?,
    }
    Ok(None)
}

/// The rest of [`exec_call_primitive_direct`] for a primitive that takes the
/// context and answered `error`. It may say that a collection should come
/// first, before a read's wait (5e.6, #1057) or for the room of something
/// large (5e.8): the call is suspended, and `collect_stub`'s frame runs one,
/// then makes the call again. Any other is the call's error.
///
/// The two are told apart here, and the primitive and its arguments taken
/// from the instruction again, so that a call that succeeds pays for neither:
/// telling them apart where the call is made cost `fibfp` 0.8% of its
/// instructions.
///
/// # State contract
///
/// Requires the calling frame on top, at the pc past the call, its registers
/// as the call read them, and its dst valid. Allocates the argument list and
/// pushes one frame returning to dst; calls no Scheme.
#[cold]
#[inline(never)]
fn cx_call_failed(
    state: &mut VmState,
    base: usize,
    dst: u16,
    error: patina_primitives::EvalError,
) -> Result<Option<TaggedValue>, VmError> {
    let patina_primitives::EvalError::ContinuationEscape = error else {
        return Err(eval_to_vm_error(error));
    };
    let (index, args) = {
        let frame = state.execution.top_frame().expect("no active frame");
        // The top frame's code, which its frame roots.
        let code = state.code_ref(frame.desc)?;
        match (frame.pc.checked_sub(1)).and_then(|pc| code.instructions.get(pc)) {
            Some(
                Instruction::CallPrimitive { func_id, args, .. }
                | Instruction::CallPrimitiveDirect { func_id, args, .. },
            ) => {
                let args: Vec<_> = args.iter().map(|&r| state.reg_at(base, r)).collect();
                (func_id.0 as usize, args)
            }
            other => unreachable!("a primitive is called by {other:?}"),
        }
    };
    let ctx = VmApplyContext {
        state: state as *mut VmState,
    };
    // The calling frame awaits the value, as below (#904).
    state.execution.mark_awaiting();
    match vm_step(state, patina_primitives::call_again_step(&ctx, &args))? {
        VmStep::Suspend(suspension) => push_resume_frame(state, index, suspension, dst)?,
        VmStep::Done(_) => unreachable!("a call made again suspends"),
    }
    Ok(None)
}

/// Call a primitive procedure (as returned by `primitive_procedure`).
/// Arguments are borrowed: a primitive that takes the context reads them in
/// place; only the higher-order tier copies them into an owned Vec at the
/// registry boundary.
///
/// # State contract
///
/// Requires a registry primitive and a live calling frame. Invokes the
/// callback bridge, which may change every dynamic component. Normal return
/// is a result; on error, inspect parked transfer state before error routing.
fn call_primitive_proc(
    state: &mut VmState,
    proc: &Procedure,
    args: &[TaggedValue],
) -> Result<TaggedValue, VmError> {
    let Procedure::Primitive {
        qualified_name,
        registry_index,
        ..
    } = proc;
    let ctx = VmApplyContext {
        state: state as *mut VmState,
    };
    state
        .primitive_registry()
        .apply_cached(qualified_name, registry_index, args, &ctx)
        .map_err(eval_to_vm_error)
}

#[cfg(test)]
mod stub_map_tests {
    use super::*;

    /// Every kind of stub keeps every register of its frame at every pc,
    /// the pc past its end included (#905): a frame of one is never
    /// retired, as it was not while stubs had no maps at all.
    #[test]
    fn every_stub_keeps_every_register_at_every_pc() {
        let mut state = VmState::on_a_fresh_heap();
        let mut stubs = vec![
            wind_jump_stub(&mut state),
            value_wind_stub(&mut state),
            value_cwv_stub(&mut state),
            collect_stub(&mut state, AtCall::Asked(CollectKind::Major)),
            collect_stub(&mut state, AtCall::Idle),
            collect_stub(&mut state, AtCall::Room),
            capture_stub(&mut state),
            force_stub(&mut state),
            raise_step_stub(&mut state),
            invoke_step_stub(&mut state),
            abort_handler_stub(&mut state, abort_step::ONE),
            abort_handler_stub(&mut state, abort_step::TWO),
            abort_handler_stub(&mut state, abort_step::LIST),
            load_stub(&mut state),
        ];
        stubs.extend((0..=resume_step::INLINE_ARGS + 1).map(|argc| resume_stub(&mut state, argc)));
        for code in stubs {
            let code = code.expect("the stub is built");
            let maps = code.register_roots.as_ref().expect("a stub has maps");
            let len = code.instructions.len();
            for pc in 0..=len {
                assert_eq!(
                    maps.at(pc),
                    Some(&[u64::MAX][..]),
                    "{:?}, pc {pc}",
                    code.name
                );
            }
            assert_eq!(maps.at(len + 1), None, "{:?}, past its index", code.name);
            assert!(code.num_regs <= 64, "{:?}", code.name);
        }
    }
}
