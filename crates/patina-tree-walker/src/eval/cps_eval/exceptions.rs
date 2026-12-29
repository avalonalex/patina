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
use super::types::{ContEnv, ContValue, HandlerChain, PromptFrame, StepResult};
use crate::eval::error::EvalError;
use patina_core::{DynamicWindRecord, TaggedValue};
use std::collections::HashSet;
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
            return Err(err);
        }

        // Convert EvalError to exception kind and message, as the VM does a
        // primitive's (#744).
        let (exception_kind, message) = err.to_exception();

        // If there are exception handlers, route through them
        let raised = exception_handlers.raise(&self.evaluator.heap.borrow());
        if let Some((handler, running)) = raised {
            let heap = self.evaluator.heap.borrow();
            let full = err.heap_full();
            let irritants = full.map_or_else(Vec::new, |full| full.irritants(&heap));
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
            Err(unhandled(err, &cont, &cont_env, &prompt_stack))
        }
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
                original_cont: Box::new(cont),
            },
            env: self.evaluator.global_env.clone(),
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers: running,
        }
    }
}

/// `err`, which no handler takes, on its way out to be reported: noting the
/// `exit` it interrupted, when it was raised by an after thunk that `exit` is
/// running or by something that thunk called, so that the runner reporting it
/// still ends the process (`patina_runtime::exit_status`).
///
/// Called wherever an error leaves the evaluator unhandled, with the
/// continuation it was raised in.
pub(super) fn unhandled(
    err: EvalError,
    cont: &ContValue,
    cont_env: &ContEnv,
    prompt_stack: &[PromptFrame],
) -> EvalError {
    if let Some(status) = exit_in_progress(cont, cont_env, prompt_stack) {
        patina_runtime::exit_status::note_interrupted_exit(status);
    }
    err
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
