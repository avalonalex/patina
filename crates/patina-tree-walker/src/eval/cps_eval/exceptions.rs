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
    ContEnv, ContValue, HandlerChain, PromptFrame, SharedCont, StepResult, TrampolineGuard,
    TrampolineKind,
};
use crate::eval::error::EvalError;
use patina_core::error::ErrorKind;
use patina_core::{DynamicWindRecord, TaggedValue};
use patina_runtime::abandoned_form::AbandonedForm;
use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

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
            self.evaluator.abandoned_winds.borrow_mut().clear();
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
    /// - The extents open there, for the outermost run to leave
    ///   ([`Self::leave_abandoned`]).
    /// - The `exit` it interrupted, when an after thunk that `exit` is running
    ///   raised it, or something that thunk called, so that the runner reporting
    ///   it still ends the process (`patina_runtime::exit_status`).
    ///
    /// An error on its way out of a primitive's callback passes the primitive's
    /// own step too, which calls [`Self::abandon_outside`]: the extents at the
    /// callback are that step's and those opened since.
    pub(super) fn abandon(
        &self,
        cont: &ContValue,
        cont_env: &ContEnv,
        prompt_stack: &[PromptFrame],
        dynamic_winds: Vec<DynamicWindRecord>,
    ) {
        self.evaluator.abandoned_winds.replace(dynamic_winds);
        self.abandon_outside(cont, cont_env, prompt_stack);
    }

    /// [`Self::abandon`] where the error comes from a run inside this step, which
    /// has noted the extents.
    pub(super) fn abandon_outside(
        &self,
        cont: &ContValue,
        cont_env: &ContEnv,
        prompt_stack: &[PromptFrame],
    ) {
        if let Some(status) = exit_in_progress(cont, cont_env, prompt_stack) {
            patina_runtime::exit_status::note_interrupted_exit(status);
        }
    }

    /// Whether the error a primitive answered was declined by every handler, in a
    /// callback of the primitive (`types::take_unhandled_in_callback`). `failed`
    /// says that the primitive did answer one: a host's may have kept the
    /// callback's to itself, and then the extents the callback was in are nobody's
    /// to leave.
    pub(super) fn declined_in_callback(&self, failed: bool) -> bool {
        let declined = super::types::take_unhandled_in_callback();
        if declined && !failed {
            self.evaluator.abandoned_winds.borrow_mut().clear();
        }
        declined
    }

    /// The step an outermost run goes on with once `error` has left it unhandled:
    /// a jump out of every extent the error was raised in, which ends the run
    /// (#776). Or the error itself, with those raised since it abandoned the
    /// form, where no extent is left or the run is not the outermost.
    ///
    /// The jump is what an `exit` makes ([`Self::apply_exit`]). The rules are
    /// `patina_runtime::abandoned_form`'s, for both backends.
    pub(super) fn leave_abandoned(
        &self,
        error: EvalError,
        trampoline: &TrampolineGuard,
        abandoned: &mut Option<AbandonedForm<EvalError>>,
    ) -> Result<StepResult, EvalError> {
        if !trampoline.is_outermost() {
            return Err(error);
        }
        let winds = self.evaluator.abandoned_winds.take();
        let form = AbandonedForm::record(abandoned, error);
        if form.stopped() || winds.is_empty() {
            return Err(reported(abandoned.take().expect("just recorded")));
        }
        self.leave_every_extent(winds)
    }

    /// Leave the extents a panic was in, before the outermost run lets it go on to
    /// the host (#1459): by the same jump, on a run of its own, whose errors have
    /// nobody to be reported to, as the panic is what the host gets. A second panic
    /// stops it, with the extents that are left.
    pub(super) fn leave_after_a_panic(&self) {
        // A primitive that panicked at its callback's error left this.
        super::types::take_unhandled_in_callback();
        let winds = self.evaluator.abandoned_winds.take();
        if !self.evaluator.panic_noted.take() || winds.is_empty() {
            return;
        }
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let trampoline = TrampolineGuard::enter(TrampolineKind::Form, self.evaluator)?;
            let step = self.leave_every_extent(winds)?;
            self.run_steps(step, None, trampoline)
        }));
    }

    /// The step that leaves the extents `winds`, innermost first, and ends the run.
    fn leave_every_extent(&self, winds: Vec<DynamicWindRecord>) -> Result<StepResult, EvalError> {
        self.evaluator.form_abandoned.set(true);
        let end = self.capture(
            &ContValue::Halt,
            &ContEnv::new(),
            None,
            super::types::current_trampoline(),
            false,
            &[],
            HandlerChain::EMPTY,
            &[],
        );
        self.jump_to_continuation(
            TaggedValue::UNSPECIFIED,
            end,
            ContEnv::new(),
            Vec::new(),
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

/// The error a run answers for a form that errors abandoned.
pub(super) fn reported(form: AbandonedForm<EvalError>) -> EvalError {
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
/// frame scan (`exit_in_progress` in `patina-vm`), for a continuation that is a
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
