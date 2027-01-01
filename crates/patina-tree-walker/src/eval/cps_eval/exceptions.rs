//! Exception routing for CPS evaluation
//!
//! This module contains functions for routing errors through the CPS
//! exception handlers instead of propagating them as Rust errors.
//!
//! ## Error Routing Strategy
//!
//! All "catchable" errors are routed through Scheme exception handlers when
//! handlers are installed. Only truly non-catchable errors (internal bugs,
//! continuation escapes) bypass them.
//!
//! This provides R7RS-compliant behavior where user code can catch and handle
//! runtime errors using `guard` or `with-exception-handler`.

use super::CpsEvaluator;
use super::types::{
    ContEnv, ContValue, HandlerChain, Outside, PromptFrame, SharedCont, StepResult, TrampolineGuard,
};
use crate::eval::error::EvalError;
use patina_core::error::ErrorKind;
use patina_core::{CpsExpr, DynamicWindRecord, TaggedValue};
use patina_runtime::abandoned_form::AbandonedForm;
use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;
use std::thread;

impl<'a> CpsEvaluator<'a> {
    /// Route catchable errors through CPS exception handlers
    ///
    /// All errors except `InternalError` and `ContinuationEscape` are catchable
    /// and will be routed through any installed exception handlers. This enables
    /// Scheme code to catch runtime errors using `guard` or `with-exception-handler`.
    ///
    /// If no exception handlers are installed, the error propagates as a Rust Err.
    pub(super) fn maybe_route_error_through_cps(
        &self,
        err: EvalError,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: HandlerChain,
    ) -> Result<StepResult, EvalError> {
        // Non-catchable errors always propagate as Rust errors
        if !err.is_catchable() {
            if !matches!(err.to_error_kind(), ErrorKind::ControlFlow) {
                self.abandon(&cont, &cont_env, &prompt_stack, dynamic_winds);
            }
            return Err(err);
        }

        // Convert EvalError to exception kind and message, as the VM does a
        // primitive's (#744).
        let (exception_kind, message) = err.to_exception();

        // If there are exception handlers, route through them
        let raised = exception_handlers.raise(&self.evaluator.heap.borrow());
        if let Some((handler, running)) = raised {
            // One that a host's primitive answers after a run of its own failed
            // is caught here, and that run's extents went with it.
            self.evaluator.abandoned_winds.take();
            let heap = self.evaluator.heap.borrow();
            let irritants = err.limit_irritants(&heap);
            let exception_tagged = heap.alloc_exception(exception_kind, message, irritants);
            drop(heap);

            // Runtime errors are non-continuable (only user-raised exceptions
            // can be continuable).
            Ok(self.call_handler(
                handler,
                exception_tagged,
                false,
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                running,
            ))
        } else {
            // No handlers - propagate the error as-is
            self.abandon(&cont, &cont_env, &prompt_stack, dynamic_winds);
            Err(err)
        }
    }

    /// Note what an error that no handler takes leaves behind, as it starts its
    /// way out to be reported from the continuation it was raised in:
    ///
    /// - The extents open there, for the run to leave
    ///   ([`Self::leave_what_failed`]).
    /// - The `exit` it interrupted, when an after thunk that `exit` is running
    ///   raised it, or something that thunk called, so that the runner reporting
    ///   it still ends the process (`patina_runtime::exit_status`).
    ///
    /// An error that a primitive passes on from a run inside its step passes this step
    /// too ([`Self::pass_on`]).
    pub(super) fn abandon(
        &self,
        cont: &ContValue,
        cont_env: &ContEnv,
        prompt_stack: &[PromptFrame],
        dynamic_winds: Vec<DynamicWindRecord>,
    ) {
        self.evaluator.abandoned_winds.replace(Some(dynamic_winds));
        if let Some(status) = exit_in_progress(cont, cont_env, prompt_stack) {
            patina_runtime::exit_status::note_interrupted_exit(status);
        }
    }

    /// [`Self::abandon`] where the error comes from a run inside this step. A callback
    /// has left its extents, and the step's own are next: those that are noted, where a
    /// jump of the callback's had left some (#1610). A library's form has not left its
    /// own (`run_trampoline`), and those that are noted were opened in the step's.
    pub(super) fn pass_on(
        &self,
        cont: &ContValue,
        cont_env: &ContEnv,
        prompt_stack: &[PromptFrame],
        dynamic_winds: Vec<DynamicWindRecord>,
    ) {
        let noted = self.evaluator.abandoned_winds.take();
        let winds = noted.unwrap_or(dynamic_winds);
        self.abandon(cont, cont_env, prompt_stack, winds);
    }

    /// Whether the error a primitive answered was declined by every handler, in a
    /// run inside its step (`types::take_unhandled_in_callback`). `failed` says that
    /// the primitive did answer one: it may have kept that run's to itself. Then
    /// nothing of it is left to leave, and an `exit` that it interrupted is off.
    pub(super) fn declined_in_callback(&self, failed: bool) -> bool {
        let declined = super::types::take_unhandled_in_callback();
        if declined && !failed {
            self.evaluator.abandoned_winds.take();
            patina_runtime::exit_status::forget_interrupted_exit();
        }
        declined
    }

    /// Leave the extents that were open where a run `failed`, innermost first, down to
    /// those `outside` it, and answer what the run does: the first error, with those
    /// raised since, or the first panic, which goes on. The rules are
    /// `patina_runtime::abandoned_form`'s, for both backends (#776, #1459, #1608).
    ///
    /// They are left by the jump that an `exit` makes ([`Self::apply_exit`]), on
    /// `trampoline`, the run that failed, so a thunk that jumps back into it is
    /// followed there. One that jumps out of it takes the place of what failed.
    ///
    /// A jump that failed may have left some of those outside already, and entered
    /// others, which are the run's to leave. They are noted where the failure goes on,
    /// so that they are not left twice, also where the primitive turns an error into a
    /// panic. One that keeps the failure goes on in its own step, which has them all
    /// (#1610).
    pub(super) fn leave_what_failed<T>(
        &self,
        failed: thread::Result<Result<T, EvalError>>,
        expr: Option<&CpsExpr>,
        trampoline: &TrampolineGuard,
        outside: Outside<'_>,
    ) -> Result<T, EvalError> {
        let evaluator = self.evaluator;
        // Said of the error that the run answers, whatever runs until then.
        let declined = super::types::take_unhandled_in_callback();
        let mut abandoned = None;
        let mut panicked = None;
        let mut ended = failed.map(|answer| answer.map(drop));
        // How many of those outside the run are still to be left.
        let mut outer = outside.winds.len();
        loop {
            let stopped = match ended {
                Ok(Ok(())) => break,
                Ok(Err(escape)) if super::is_continuation_escape(&escape) => return Err(escape),
                Ok(Err(error)) => {
                    let exit = patina_runtime::exit_status::take_interrupted_exit();
                    AbandonedForm::record(&mut abandoned, error, exit).stopped()
                }
                Err(panic) => {
                    if !evaluator.panic_noted.take() {
                        evaluator.abandoned_winds.take();
                    }
                    let again = panicked.is_some();
                    panicked.get_or_insert(panic);
                    again
                }
            };
            // Where no step was there to note them, they are not known.
            let Some(winds) = evaluator.abandoned_winds.take() else {
                break;
            };
            outer = (winds.iter().zip(outside.winds))
                .take_while(|(open, outside)| open.id == outside.id)
                .count();
            if stopped || winds.len() == outer {
                break;
            }
            if trampoline.is_outermost() {
                evaluator.form_abandoned.set(true);
            }
            ended = catch_unwind(AssertUnwindSafe(|| {
                let outside = Outside {
                    winds: &outside.winds[..outer],
                    ..outside
                };
                let step = self.leave_extents(winds, trampoline, outside)?;
                self.run_steps(step, expr, trampoline).map(drop)
            }));
        }
        if outer < outside.winds.len() {
            (evaluator.abandoned_winds).replace(Some(outside.winds[..outer].to_vec()));
            evaluator.panic_noted.set(true);
        }
        if let Some(panic) = panicked {
            resume_unwind(panic);
        }
        if declined {
            super::types::mark_unhandled_in_callback();
        }
        Err(reported(abandoned.expect("the run failed")))
    }

    /// The step that leaves the extents `winds` down to those `outside`, innermost
    /// first, and ends the run of `trampoline`.
    ///
    /// A thunk can capture what is left of this, and a later form resume it. Where the
    /// run was the form's own, that form ends there. Where it was a callback's, its
    /// primitive is not there to return to.
    fn leave_extents(
        &self,
        winds: Vec<DynamicWindRecord>,
        trampoline: &TrampolineGuard,
        outside: Outside<'_>,
    ) -> Result<StepResult, EvalError> {
        let end = if trampoline.is_outermost() {
            ContValue::Halt
        } else {
            trampoline.return_to_rust()
        };
        let end = self.capture(
            &end,
            &ContEnv::new(),
            None,
            super::types::current_trampoline(),
            false,
            outside.winds,
            HandlerChain::EMPTY,
            &[],
        );
        self.jump_to_continuation(
            TaggedValue::UNSPECIFIED,
            end,
            ContEnv::new(),
            outside.prompts.to_vec(),
            winds,
        )
    }

    /// The step that calls `handler` with `exception`, for a raise that found it
    /// ([`HandlerChain::raise`]) and has it run under `running`.
    ///
    /// The handler is called in the dynamic environment of the raise (R7RS
    /// 6.11), which crosses no dynamic extent: no after-thunk is due here, and the
    /// wind stack is left as the raise found it. The unwind belongs to `guard`,
    /// whose `guard-k` jump runs the after-thunks through the ordinary wind
    /// machinery (Track L triage families 22 and 28). An error of the evaluator's
    /// comes through here too, so that `(error "x")` and `(raise 'x)` agree about
    /// where the handler runs.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn call_handler(
        &self,
        handler: TaggedValue,
        exception: TaggedValue,
        continuable: bool,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        running: HandlerChain,
    ) -> StepResult {
        StepResult::ApplyProc {
            proc: handler,
            args: vec![exception],
            cont: ContValue::RaiseHandlerReturn {
                continuable,
                original_exception: (!continuable).then_some(exception),
                original_cont: SharedCont::new(cont),
            },
            env: self.evaluator.global_env.clone(),
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers: running,
        }
    }
}

/// The error a run answers that errors abandoned.
fn reported(form: AbandonedForm<EvalError>) -> EvalError {
    match form.into_report() {
        (error, Some(diagnostic)) => error.with_diagnostic(diagnostic),
        (error, None) => error,
    }
}

/// The status of the `exit` whose travel `cont` runs on into, if any.
///
/// An error raised where `cont` is the continuation was raised inside that
/// travel exactly when the chain from `cont` reaches the jump to an exit's
/// landing (`apply_exit`): a travel something abandoned is no longer on any
/// chain, and a continuation captured inside one of its thunks carries the jump
/// back when it is re-entered. It is the tree-walker's answer to the VM's
/// frame scan (`interrupted_exit` in `patina-vm`), for a continuation that is a
/// chain rather than a stack. The rest of a `Local` is named in its
/// continuation environment, the rest of a prompt body waits on the prompt
/// stack, and a jump runs on into its target, so the walk follows all three,
/// and memoises the environments and continuations chains share.
fn exit_in_progress(
    cont: &ContValue,
    cont_env: &ContEnv,
    prompt_stack: &[PromptFrame],
) -> Option<i32> {
    let mut conts: Vec<&ContValue> = vec![cont];
    conts.extend(prompt_stack.iter().map(|frame| &frame.cont));
    let mut envs: Vec<&ContEnv> = vec![cont_env];
    let mut seen_envs = HashSet::new();
    let mut seen_targets = HashSet::new();
    loop {
        if let Some(env) = envs.pop() {
            if seen_envs.insert(env.gc_identity()) {
                conts.extend(env.iter().map(|(_, value)| value));
            }
            continue;
        }
        let mut targets = Vec::new();
        match conts.pop()? {
            ContValue::ExitLanding { status } => return Some(*status),
            ContValue::Local { cont_env, .. } => envs.push(cont_env),
            ContValue::Captured(target) | ContValue::Jump { target, .. } => targets.push(target),
            ContValue::ComposableInvokeStep { target, cont, .. } => {
                conts.push(cont);
                targets.push(target);
            }
            ContValue::CallWithValuesConsumer { original_cont, .. }
            | ContValue::ForceCache { original_cont, .. }
            | ContValue::ResumePrimitive { original_cont, .. }
            | ContValue::DynamicWindSetup { original_cont, .. }
            | ContValue::DynamicWindCleanup { original_cont, .. }
            | ContValue::DynamicWindAfterDone { original_cont, .. }
            | ContValue::ExceptionHandlerCleanup { original_cont }
            | ContValue::RaiseHandlerReturn { original_cont, .. } => conts.push(original_cont),
            ContValue::AbortLanding { cont, .. } => conts.push(cont),
            ContValue::Halt | ContValue::ReturnToRust { .. } | ContValue::PromptBoundary { .. } => {
            }
        }
        for target in targets {
            if seen_targets.insert(Rc::as_ptr(target)) {
                conts.extend(target.resume.as_ref());
                envs.push(&target.captured_cont_env);
            }
        }
    }
}
