//! What a primitive's call back into the program leaves behind when it fails.

use super::VmState;
use crate::error::VmError;
use crate::runtime::control::{interrupted_exit, run_apply_proc};
use crate::types::Depth;
use crate::types::continuation::{DynamicWindRecord, PromptFrame};
use patina_core::handler_chain::HandlerChain;
use patina_core::{GcDeferGuard, GcDriver, TaggedValue};
use patina_runtime::abandoned_form::AbandonedForm;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::thread;

/// What is in effect where a primitive that calls back from Rust was called, and is
/// again where it goes on after a call back that failed (#1607).
///
/// The prompts and the extents are kept themselves, and not how many there were: a
/// callback that jumps past the primitive leaves the ones on its way first, and may
/// fail in the `after` thunk of one (#1610).
///
/// They are held only here, beneath the primitive's context, where nothing collects,
/// as the guard says.
pub(in crate::runtime) struct PrimitiveCall {
    handlers: HandlerChain,
    prompts: Vec<PromptFrame>,
    winds: Vec<DynamicWindRecord>,
    _holding: GcDeferGuard,
}

impl PrimitiveCall {
    pub(in crate::runtime) fn of(state: &VmState) -> Self {
        let execution = &state.execution;
        PrimitiveCall {
            handlers: execution.handlers(),
            prompts: execution.prompts().to_vec(),
            winds: execution.winds().to_vec(),
            _holding: GcDeferGuard::holding(&state.heap),
        }
    }

    /// The primitive has gone on from a call back that failed. An `exit` that the
    /// error interrupted is off with it.
    #[cold]
    #[inline(never)]
    pub(in crate::runtime) fn goes_on(&self, state: &mut VmState) {
        (state.execution).put_back(self.handlers, &self.prompts, &self.winds);
        patina_runtime::exit_status::forget_interrupted_exit();
    }

    /// How many of the extents that are open now are the primitive's. A jump that
    /// failed may have left some of those, and entered others in their place.
    fn extents_outside(&self, state: &VmState) -> usize {
        let open = state.execution.winds().iter();
        (open.zip(&self.winds))
            .take_while(|(open, outside)| open.id == outside.id)
            .count()
    }
}

/// The machine where the primitive of `call` makes a call back: above the frame that
/// stands for it (`control::above_callback_frame`).
///
/// An error that no handler takes leaves the call back, and so does a panic. The
/// host's primitive may keep either to itself, and goes on then. So what the call back
/// had opened is left first, as `guard` leaves it in a program (#1608).
struct CallBack<'c> {
    call: &'c PrimitiveCall,
    depth: Depth,
    /// The register base of the frame on top.
    base: usize,
    boundaries: usize,
    /// Held only here, as what `call` holds is.
    running: TaggedValue,
    /// Whether the dispatching loop has the collector's driver.
    drives: bool,
}

impl<'c> CallBack<'c> {
    fn of(call: &'c PrimitiveCall, state: &VmState) -> Self {
        let execution = &state.execution;
        CallBack {
            call,
            depth: execution.depth(),
            base: execution.top_base(),
            boundaries: state.reentry.len(),
            running: execution.running(),
            drives: state.driver.is_some(),
        }
    }

    /// Drop the frames that the call left, with the handlers and prompts in effect in
    /// them, and keep the wind records. Nothing of it can be resumed, and its thunks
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
        (state.execution).drop_frames_above(self.depth, self.call.handlers);
        state.rearm_stack_limit();
    }

    /// Leave the extents that the call had open, innermost first, by the rules that
    /// `patina_runtime::abandoned_form` states for both backends, and answer what the
    /// primitive gets: the first error, or the first panic. A thunk that jumps out of
    /// the call takes its place.
    ///
    /// Extents of the primitive's own that a jump of the call's had left stay left, as
    /// the error may be passed on, until the primitive goes on ([`PrimitiveCall::goes_on`]).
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
            let outside = self.call.extents_outside(state);
            if stopped {
                state.execution.drop_winds(outside);
            }
            if state.execution.winds().len() == outside {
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
/// primitive to answer it with.
pub(in crate::runtime) fn leaving_on_failure<T>(
    state: &mut VmState,
    call: &PrimitiveCall,
    body: impl FnOnce(&mut VmState) -> Result<T, VmError>,
) -> Result<thread::Result<T>, VmError> {
    let back = CallBack::of(call, state);
    match catch_unwind(AssertUnwindSafe(|| body(state))) {
        Ok(Ok(value)) => Ok(Ok(value)),
        Ok(Err(error)) => back.leave(state, Ok(error)),
        Err(panic) => back.leave(state, Err(panic)),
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
            let back = CallBack::of(&call, state);
            state.reentry.push(Boundary {
                id: 0,
                outside: Depth::BASE,
            });
            state.execution.set_running(callee);
            back.drop_frames(state);
            assert_eq!(state.execution.running(), caller);
            assert!(state.reentry.is_empty());
            Ok(())
        })
        .unwrap();
    }
}
