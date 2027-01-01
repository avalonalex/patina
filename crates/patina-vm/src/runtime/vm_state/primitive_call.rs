//! What a primitive's call back into the program leaves behind when it fails.

use super::VmState;
use crate::error::VmError;
use crate::runtime::control::{interrupted_exit, run_apply_proc};
use crate::types::Depth;
use patina_core::handler_chain::HandlerChain;
use patina_core::{GcDriver, TaggedValue};
use patina_runtime::abandoned_form::AbandonedForm;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::thread;

/// The machine where a primitive that calls back from Rust makes the call: above
/// the frame that stands for it (`control::above_callback_frame`).
///
/// An error that no handler takes leaves the call, and so does a panic. The host's
/// primitive may keep either to itself, and goes on then where it made the call. So
/// what the call had opened is left first, as `guard` leaves it in a program, and
/// the machine is this again (#1607, #1608).
///
/// The two words among these are held only here, beneath the primitive's context,
/// where nothing collects.
pub(in crate::runtime) struct PrimitiveCall {
    depth: Depth,
    /// The register base of the frame on top.
    base: usize,
    handlers: HandlerChain,
    prompts: usize,
    winds: usize,
    boundaries: usize,
    running: TaggedValue,
    /// Whether the dispatching loop has the collector's driver.
    drives: bool,
}

impl PrimitiveCall {
    fn of(state: &VmState) -> Self {
        let execution = &state.execution;
        PrimitiveCall {
            depth: execution.depth(),
            base: execution.top_base(),
            handlers: execution.handlers(),
            prompts: execution.prompts().len(),
            winds: execution.winds().len(),
            boundaries: state.reentry.len(),
            running: execution.running(),
            drives: state.driver.is_some(),
        }
    }

    /// Drop the frames that the call left, with the handlers and prompts in effect in
    /// them, and keep its wind records. Nothing of it can be resumed, and its thunks
    /// find room on a stack that ran out.
    fn drop_frames(&self, state: &mut VmState) {
        state.reentry.truncate(self.boundaries);
        state.pending_escape = None;
        state.reentry_kept = None;
        if self.drives && state.driver.is_none() {
            // A panic unwound the nested loop that had put it aside, and gave it back
            // to the carrier.
            state.driver = GcDriver::acquire(&state.heap);
        }
        state.execution.set_running(self.running);
        (state.execution).restore_heights(self.depth, self.handlers, self.prompts);
        state.rearm_stack_limit();
    }

    /// Leave the extents that the call had open, innermost first, by the rules that
    /// `patina_runtime::abandoned_form` states for both backends, and answer what the
    /// primitive gets: the first error, or the first panic. A thunk that jumps out of
    /// the call takes its place.
    ///
    /// The thunks run in the call's own re-entry boundary, on loops that end where the
    /// call's did, so a jump back into it is followed there.
    #[cold]
    #[inline(never)]
    fn leave<T>(
        &self,
        state: &mut VmState,
        failed: thread::Result<VmError>,
    ) -> Result<thread::Result<T>, VmError> {
        // Every handler there was has declined the error, and is not to be asked again
        // if the primitive answers it. Nor is one asked about the hard cap, which the
        // error that the primitive gets does not tell from others. Where some are left
        // for another error, it was not offered.
        let declined = match &failed {
            Ok(error) => {
                !state.has_handler() || matches!(error.inner(), VmError::StackOverflow { .. })
            }
            Err(_) => false,
        };
        let mut abandoned = None;
        let mut panicked = None;
        let mut ended = failed.map(Err);
        loop {
            let stopped = match ended {
                Ok(Ok(_)) => false,
                Ok(Err(escape)) if state.pending_escape.is_some() => return Err(escape),
                Ok(Err(error)) => {
                    let exit = interrupted_exit(state, self.base);
                    AbandonedForm::record(&mut abandoned, error, exit).stopped()
                }
                Err(panic) => {
                    let again = panicked.is_some();
                    panicked.get_or_insert(panic);
                    again
                }
            };
            self.drop_frames(state);
            if stopped {
                state.execution.drop_winds(self.winds);
            }
            if state.execution.winds().len() <= self.winds {
                break;
            }
            let record = state.execution.pop_wind().expect("the call's");
            state.execution.leave_to_environment(&record);
            ended = catch_unwind(AssertUnwindSafe(|| {
                run_apply_proc(state, record.after, &[])
            }));
        }
        if let Some(panic) = panicked {
            return Ok(Err(panic));
        }
        if declined {
            state.execution.set_handlers(HandlerChain::EMPTY);
        }
        let form = abandoned.expect("the call failed");
        Err(match form.into_report() {
            (error, Some(diagnostic)) => error.with_diagnostic(diagnostic),
            (error, None) => error,
        })
    }
}

/// Run `body`, a primitive's call back into the program. If it fails, leave the
/// extents that it had open. The inner result is a panic's, which goes on once the
/// boundaries around this are behind it.
///
/// An error leaves no handlers in effect where all have declined it, for the
/// primitive to answer it with. One that goes on puts its own back
/// (`VmApplyContext`).
pub(in crate::runtime) fn leaving_on_failure<T>(
    state: &mut VmState,
    body: impl FnOnce(&mut VmState) -> Result<T, VmError>,
) -> Result<thread::Result<T>, VmError> {
    let call = PrimitiveCall::of(state);
    match catch_unwind(AssertUnwindSafe(|| body(state))) {
        Ok(Ok(value)) => Ok(Ok(value)),
        Ok(Err(error)) => call.leave(state, Ok(error)),
        Err(panic) => call.leave(state, Err(panic)),
    }
}

#[cfg(test)]
mod tests {
    use super::super::Boundary;
    use super::*;
    use crate::runtime::control::above_callback_frame;

    /// The rest of the instruction that called the primitive is the caller's code's,
    /// which a collection has to find in the running slot.
    #[test]
    fn the_running_code_is_the_callers_again() {
        let mut state = VmState::on_a_fresh_heap();
        let [caller, callee] = [1, 2].map(TaggedValue::fixnum);
        state.execution.set_running(caller);
        above_callback_frame(&mut state, |state| {
            let call = PrimitiveCall::of(state);
            state.reentry.push(Boundary {
                id: 0,
                outside: Depth::BASE,
            });
            state.execution.set_running(callee);
            call.drop_frames(state);
            assert_eq!(state.execution.running(), caller);
            assert!(state.reentry.is_empty());
            Ok(())
        })
        .unwrap();
    }
}
