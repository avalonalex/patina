//! Dynamic-wind and promise handling for CPS evaluation
//!
//! This module contains functions for:
//! - Jumping to a captured continuation, running the wind thunks on the way
//! - Forcing promises in CPS mode

use super::CpsEvaluator;
use super::types::{
    ContEnv, ContValue, HandlerChain, PromptFrame, SharedCont, StepResult, TrampolineGuard,
    TrampolineKind,
};
use crate::eval::error::EvalError;
use patina_core::continuation::{WindStep, next_wind_step};
use patina_core::tagged_value::TaggedValue;
use patina_core::{CpsContinuation, DynamicWindRecord};
use std::rc::Rc;

impl<'a> CpsEvaluator<'a> {
    /// Take the next step of a jump to `target`: run one wind thunk between
    /// the live wind stack and the target's, or, with none left, park the
    /// escape and unwind the Rust stack to the trampoline that resumes it.
    ///
    /// `target` is a full continuation or an abort's landing (`prompts.rs`),
    /// never a composable one: those *return* to their invoker, so they are
    /// entered by `resume_composable` rather than jumped to. `prompt_stack`
    /// rides along — a thunk on the way may itself abort, and it needs the
    /// prompt it aborts to still findable; arrival replaces the stack with the
    /// target's. Only the prompts made inside an extent go with it (#1273).
    ///
    /// This is chibi's "travel to point", one thunk per step: leave the
    /// innermost extent not shared with the target (pop its record, run its
    /// `after`), until the live stack is a prefix of the target's; then enter
    /// the target's remaining extents outermost first (run `before`, push the
    /// record). The step after each thunk is `ContValue::Jump`, which comes
    /// back here.
    ///
    /// Each thunk runs in the dynamic environment of its own `dynamic-wind`
    /// call (R7RS §6.10): the wind stack below its record, and the handlers the
    /// record holds. So a raise in an after-thunk reaches the `guard` whose
    /// escape is running it, the guard's handler fires a second time, and its
    /// second jump — starting from the stack this one had got to — abandons this
    /// jump and runs the after-thunks still outstanding.
    /// That is the `finally` rule Track L §6 asked for: the after-thunk's
    /// exception replaces the one in flight, and unwinding continues.
    ///
    /// Popping the record *before* running its after-thunk is what makes the
    /// second jump terminate: the thunk is not on the stack it jumps from.
    pub(super) fn jump_to_continuation(
        &self,
        value: TaggedValue,
        target: Rc<CpsContinuation>,
        cont_env: ContEnv,
        mut prompt_stack: Vec<PromptFrame>,
        mut dynamic_winds: Vec<DynamicWindRecord>,
    ) -> Result<StepResult, EvalError> {
        let step = next_wind_step(&dynamic_winds, &target.dynamic_winds, |r| r.id);

        if step == WindStep::Exit {
            let record = dynamic_winds.pop().expect("longer than its prefix");
            prompt_stack.truncate(record.prompts);
            return Ok(StepResult::ApplyProc {
                proc: record.after,
                args: vec![],
                cont: ContValue::Jump {
                    entered: None,
                    value,
                    target,
                },
                env: self.evaluator.global_env.clone(),
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers: record.handlers,
            });
        }

        if let WindStep::Enter(index) = step {
            let record = target.dynamic_winds[index];
            return Ok(StepResult::ApplyProc {
                proc: record.before,
                args: vec![],
                cont: ContValue::Jump {
                    entered: Some(record),
                    value,
                    target,
                },
                env: self.evaluator.global_env.clone(),
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers: record.handlers,
            });
        }

        // Arrived. A continuation of this trampoline (`CpsContinuation::
        // trampoline`) is resumed in place, as a step; for any other, the
        // escape is parked and the Rust stack unwound — through every primitive
        // whose callback this is, each abandoned by the `?` on its loop — to the
        // loop that resumes it (`run_trampoline`). Before this test
        // every arrival parked, so a continuation captured *inside* a
        // callback and invoked there escaped the primitive too, and the
        // outermost loop then ran the rest of the callback as the rest of
        // the program: the callback's value became the form's, and the
        // `define` around the primitive never bound anything.
        // At `exit`'s landing (`apply_exit`) every extent has been left, and
        // there is nothing to resume. In a form an error has abandoned, that
        // error is still to be reported, so the outermost run is ended first.
        if let Some(ContValue::ExitLanding { status }) = &target.resume
            && !self.evaluator.form_abandoned.get()
        {
            patina_runtime::exit_status::end_process(*status);
        }
        if super::types::is_current_trampoline(&target.trampoline) {
            return Ok(super::continuation::resume_step(&target, value));
        }
        self.evaluator.set_pending_escape(value, target);
        Err(EvalError::ContinuationEscape)
    }

    /// `(exit [status])`: run the after thunk of every outstanding
    /// `dynamic-wind`, then end the process (R7RS 6.14, #336).
    ///
    /// That is a jump to a continuation outside every extent — chibi's `exit`
    /// is exactly that, followed by `emergency-exit` — so it is one. The travel
    /// runs each after thunk innermost first, as a step whose continuation is
    /// the jump and under the handlers of its own `dynamic-wind` call, and
    /// arriving at the [`ContValue::ExitLanding`] ends the process. An after
    /// thunk that escapes abandons the exit as it would any jump, and one that
    /// calls `exit` starts a new travel from where this one had got to.
    pub(super) fn apply_exit(
        &self,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: HandlerChain,
    ) -> Result<StepResult, EvalError> {
        let status = match patina_runtime::exit_status::requested_status(&args) {
            Ok(status) => status,
            Err(err) => {
                return self.maybe_route_error_through_cps(
                    err,
                    cont,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                );
            }
        };
        let landing = self.capture(
            &ContValue::ExitLanding { status },
            &cont_env,
            None,
            super::types::outermost_trampoline(),
            false,
            &[],
            HandlerChain::EMPTY,
            &[],
        );
        self.jump_to_continuation(
            TaggedValue::UNSPECIFIED,
            landing,
            cont_env,
            prompt_stack,
            dynamic_winds,
        )
    }

    /// Force a promise in CPS mode
    ///
    /// If the promise is already forced, return the cached value.
    /// Otherwise, call the thunk (which may be a CPS lambda) and cache the result.
    pub(super) fn force_promise_cps(
        &self,
        value_tagged: TaggedValue,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: HandlerChain,
    ) -> Result<StepResult, EvalError> {
        let heap = &self.evaluator.heap;

        // The promise's state, read by value (#708)
        let promise_opt = heap.borrow().promise_state(value_tagged);

        if let Some(state) = promise_opt {
            match state {
                patina_core::PromiseState::Forced(v_tagged) => {
                    // Already forced - return cached TaggedValue directly
                    Ok(StepResult::InvokeContinuation {
                        cont,
                        value: v_tagged,
                        env: self.evaluator.global_env.clone(),
                        cont_env,
                        prompt_stack,
                        dynamic_winds,
                        exception_handlers,
                    })
                }
                patina_core::PromiseState::Delayed(thunk_tagged) => {
                    // Need to force - call the thunk.
                    // Create a continuation that will cache the result
                    let force_cont = ContValue::ForceCache {
                        promise: value_tagged,
                        original_cont: SharedCont::new(cont),
                    };

                    // Thunk is already TaggedValue - use directly
                    Ok(StepResult::ApplyProc {
                        proc: thunk_tagged,
                        args: vec![],
                        cont: force_cont,
                        env: self.evaluator.global_env.clone(),
                        cont_env,
                        prompt_stack,
                        dynamic_winds,
                        exception_handlers,
                    })
                }
            }
        } else {
            // If not a promise, just return the value as-is
            // (make-promise can wrap non-promises)
            Ok(StepResult::InvokeContinuation {
                cont,
                value: value_tagged,
                env: self.evaluator.global_env.clone(),
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            })
        }
    }

    /// Apply a procedure from outside any step — `Backend::apply`, and the
    /// direct-mode `Evaluator::apply`. The run starts with every stack empty
    /// because there is no caller's dynamic environment to inherit; a
    /// primitive's callback goes through [`Self::apply_from_direct_with`]
    /// instead, which inherits the step's.
    #[expect(
        clippy::disallowed_methods,
        reason = "[wrapper] a wrapper over `apply_from_direct_with` with empty stacks: holds \
                  nothing"
    )]
    pub fn apply_from_direct_tagged(
        &self,
        proc: TaggedValue,
        args: Vec<TaggedValue>,
    ) -> Result<TaggedValue, EvalError> {
        self.apply_from_direct_with(
            TrampolineGuard::enter(TrampolineKind::Callback, self.evaluator)?,
            proc,
            args,
            Vec::new(),
            Vec::new(),
            HandlerChain::EMPTY,
        )
    }

    /// Run `proc` on `trampoline`, a nested one, under the given dynamic environment
    /// — the three stacks of the step that is calling the primitive whose
    /// callback this is — and return what it returns.
    ///
    /// Inheriting the stacks is what lets a `raise` inside the callback find
    /// the handlers installed around the primitive, a `dynamic-wind` inside
    /// it sit on the right records, and an abort inside it find a prompt
    /// outside. Until 2026-09-10 the run fabricated empty stacks, and every
    /// one of those found nothing (PRD §6's "primitive's callback" entry).
    ///
    /// The call returns to this run by name (`ContValue::ReturnToRust`), so a
    /// continuation captured in the callback returns here while the primitive
    /// waits and is refused once it does not (#1517). An outer continuation
    /// invoked in the callback escapes through the primitive, which is abandoned
    /// by the `?` on the step that made the call. A callback's run is nested: it
    /// has no driver and runs under a `NoGcScope` (`run_trampoline`, #702).
    #[expect(
        clippy::disallowed_methods,
        reason = "[holds-nothing] holds nothing: `proc`, `args` and the stacks move into the first \
                  step, which the trampoline roots at its safe point"
    )]
    pub(super) fn apply_from_direct_with(
        &self,
        trampoline: TrampolineGuard,
        proc: TaggedValue,
        args: Vec<TaggedValue>,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: HandlerChain,
    ) -> Result<TaggedValue, EvalError> {
        let env = self.evaluator.global_env.clone();
        let initial = StepResult::ApplyProc {
            proc,
            args,
            cont: trampoline.return_to_rust(),
            env,
            cont_env: ContEnv::new(),
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        };
        self.run_trampoline(initial, None, trampoline)
    }
}
