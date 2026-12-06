//! Continuation handling for CPS evaluation
//!
//! This module contains functions for:
//! - Continuation invocation and dispatch
//! - Continuation reification (converting to first-class values)
//! - Decoding a reified continuation for re-entry (`continuation_cont_value`)

use super::CpsEvaluator;
use super::types::{
    ContEnv, ContValue, ExceptionHandler, PromptFrame, StepResult, current_trampoline,
    is_outermost_trampoline,
};
use crate::eval::error::EvalError;
use patina_core::cps_expr::{CpsExpr, CpsExprKind};
use patina_core::tagged_value::TaggedValue;
use patina_core::{CpsContinuation, DynamicWindRecord};
use patina_core::{Environment, ScopeSet};
use std::rc::Rc;

/// The `ContValue` a reified `CpsContinuation` stands for: the stored
/// effect-carrying wrapper when present, else a `Local` rebuilt from the
/// flattened fields.
///
/// The single decoder for both re-entry paths — the escape handler in `mod.rs`
/// and the `Captured` arm of `invoke_continuation_step` — so the two cannot
/// drift apart.
/// The step that resumes a full continuation with `value`: its chain, under
/// the dynamic environment it names — winds, handlers and prompts restored
/// from it, since R7RS 6.11 puts all three in the dynamic environment. The
/// one place this is spelled, for the in-place arrival in `wind.rs` and the
/// escape arm in `mod.rs` alike.
pub(super) fn resume_step(k: &CpsContinuation, value: TaggedValue) -> StepResult {
    StepResult::InvokeContinuation {
        cont: continuation_cont_value(k),
        value,
        env: k.env.clone(),
        cont_env: k.captured_cont_env.clone(),
        prompt_stack: k.prompt_stack.clone(),
        dynamic_winds: k.dynamic_winds.clone(),
        exception_handlers: k.exception_handlers.clone(),
    }
}

pub(super) fn continuation_cont_value(k: &CpsContinuation) -> ContValue {
    match &k.resume {
        Some(cont) => cont.clone(),
        None => ContValue::Local {
            param: k.param.clone(),
            body: k.body.clone(),
            env: k.env.clone(),
            cont_env: k.captured_cont_env.clone(),
        },
    }
}

impl<'a> CpsEvaluator<'a> {
    /// Reify `cont` as a *full* continuation: the chain plus the whole
    /// dynamic environment — winds, handlers and prompts — at the capture.
    pub(super) fn reify_continuation(
        &self,
        cont: &ContValue,
        cont_env: &ContEnv,
        dynamic_winds: &[DynamicWindRecord],
        exception_handlers: &[ExceptionHandler],
        prompt_stack: &[PromptFrame],
    ) -> Rc<CpsContinuation> {
        match cont {
            // Already reified, including its dynamic state: re-reifying is
            // the identity, so the stacks are deliberately unread here. The
            // continuation names the environment it was *captured* in, not
            // the one it is being handed around in.
            ContValue::Captured(k) => k.clone(),

            // An outermost Halt ends the program; nothing runs after it, so
            // it names no dynamic state rather than the caller's. A nested
            // one returns to the primitive whose callback this is, which
            // continues under the caller's stacks — so those are what the
            // continuation names, and what a jump back to it must not
            // "leave": with empty stacks recorded here, a callback's
            // tail-position `call/cc` re-entered in place would run the
            // after-thunk of every extent the primitive was called under.
            ContValue::Halt if is_outermost_trampoline() => self.capture(
                cont,
                cont_env,
                None,
                current_trampoline(),
                false,
                &[],
                &[],
                &[],
            ),

            _ => self.capture(
                cont,
                cont_env,
                None,
                current_trampoline(),
                false,
                dynamic_winds,
                exception_handlers,
                prompt_stack,
            ),
        }
    }

    /// Build the continuation object for `cont` carrying exactly the dynamic
    /// state given: a full continuation when `boundary` is `None`, a
    /// composable one delimited by that boundary otherwise (`prompts.rs`).
    /// `trampoline` is the one the chain ends in — the current one for a
    /// capture, the prompt's own for an abort's landing. `crosses_callback`
    /// is set only for a delimited capture whose prompt is in another
    /// trampoline (`CpsContinuation::crosses_callback`).
    ///
    /// The one encoder, as `continuation_cont_value` is the one decoder. The
    /// chain is stored one of two ways: a `Local` is flattened into the
    /// `body`/`param`/`env` triple, and every other variant is stored whole in
    /// `resume`. Flattening the effect-carrying wrappers would be wrong —
    /// re-entering a `DynamicWindCleanup` has to re-establish the cleanup so
    /// the after thunk still runs, not just jump past it. That is what the
    /// `__dw_after__` / `__dw_wind_id__` / `__dw_original__` sentinel
    /// encoding existed to preserve, in ~90 lines across three files, because
    /// the storage type could not hold a ContValue. It can now.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn capture(
        &self,
        cont: &ContValue,
        cont_env: &ContEnv,
        boundary: Option<u64>,
        trampoline: u64,
        crosses_callback: bool,
        dynamic_winds: &[DynamicWindRecord],
        exception_handlers: &[ExceptionHandler],
        prompt_stack: &[PromptFrame],
    ) -> Rc<CpsContinuation> {
        let sentinel = |name: &str| -> (Rc<CpsExpr>, Rc<str>) {
            let body = CpsExpr::rc(CpsExprKind::Halt(CpsExpr::rc(CpsExprKind::var(
                Rc::from(name),
                ScopeSet::new(),
            ))));
            (body, Rc::from(name))
        };
        let (body, param, env, captured_cont_env, resume) = match cont {
            ContValue::Local {
                param,
                body,
                env,
                cont_env: local_cont_env,
            } => (
                body.clone(),
                param.clone(),
                env.clone(),
                local_cont_env.clone(),
                None,
            ),
            ContValue::Halt => {
                let (body, param) = sentinel("__halt_value__");
                (
                    body,
                    param,
                    self.evaluator.global_env.clone(),
                    cont_env.clone(),
                    None,
                )
            }
            other => {
                let (body, param) = sentinel("__resume_value__");
                (
                    body,
                    param,
                    self.evaluator.global_env.clone(),
                    cont_env.clone(),
                    Some(other.clone()),
                )
            }
        };
        Rc::new(CpsContinuation {
            body,
            param,
            env,
            boundary,
            trampoline,
            crosses_callback,
            dynamic_winds: dynamic_winds.to_vec(),
            prompt_stack: prompt_stack.to_vec(),
            exception_handlers: exception_handlers.to_vec(),
            captured_cont_env,
            resume,
        })
    }

    pub(super) fn reify_continuation_tagged(
        &self,
        cont: &ContValue,
        cont_env: &ContEnv,
        dynamic_winds: &[DynamicWindRecord],
        exception_handlers: &[ExceptionHandler],
        prompt_stack: &[PromptFrame],
    ) -> TaggedValue {
        let k = self.reify_continuation(
            cont,
            cont_env,
            dynamic_winds,
            exception_handlers,
            prompt_stack,
        );
        self.evaluator.heap.borrow_mut().alloc_continuation(k)
    }

    /// Invoke a continuation with a value, returning the next trampoline step
    ///
    /// Takes TaggedValue for efficiency - converts to Value only where needed.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn invoke_continuation_step(
        &self,
        cont: ContValue,
        value: TaggedValue,
        _env: Rc<Environment>,
        cont_env: ContEnv,
        mut prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        match cont {
            ContValue::Local {
                param,
                body,
                env: captured_env,
                cont_env: captured_cont_env,
            } => {
                // The body's step binds the parameter, where a `LetVal`
                // temporary binds (`eval_one_step`). It was defined into the
                // captured environment itself, which at a top level is the
                // program's own: each form's value stayed bound there under
                // the name the CPS transform made for it (`v_1`), over any
                // binding of the program's by that name, readable by it, and
                // kept alive until a later form bound the name again. And a
                // frame the continuation shared with others captured in its
                // body changed under them when it was entered again (#680).
                //
                // Return Continue step instead of recursive call
                // IMPORTANT: Use the continuation's captured cont_env, not the current one!
                // This ensures the continuation body can look up continuations that were
                // in scope when the continuation was defined.
                Ok(StepResult::Continue {
                    expr: body,
                    env: captured_env,
                    param: Some((param, value)),
                    cont_env: captured_cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                })
            }

            ContValue::Captured(k) => {
                // Delivering to a captured continuation is a jump to it: the
                // same wind travel and the same re-entry (the escape handler
                // in `mod.rs`, which decodes through `continuation_cont_value`
                // and restores the environment the continuation names) as
                // applying it. Before this delegation the arm evaluated
                // `k.body` with the *caller's* cont_env and ignored `resume`
                // entirely — a resume-carrying continuation would have
                // evaluated its sentinel Halt body and died on
                // `__resume_value__`. Unreachable today (nothing constructs
                // `Captured`), load-bearing for Q2's first-class continuation
                // work.
                //
                // A composable continuation cannot stand here: delivering to
                // it means resuming its chain *and returning somewhere* when
                // the chain reaches its boundary, and a `ContValue` used as
                // the continuation of a step has no somewhere. `(k v)` goes
                // through `apply_cps_step`, which has the call's own
                // continuation to return to.
                if k.boundary.is_some() {
                    return Err(EvalError::InternalError(
                        "a composable continuation was delivered to as a step's continuation"
                            .to_string(),
                    ));
                }
                self.jump_to_continuation(value, k, cont_env, prompt_stack, dynamic_winds)
            }

            ContValue::Halt => {
                // Program termination - return final value as TaggedValue
                Ok(StepResult::Done(value))
            }

            ContValue::CallWithValuesConsumer {
                consumer,
                original_cont,
            } => {
                // Producer has returned a value - unpack multiple values and call consumer
                // Use heap methods to check and extract Values type without full conversion
                let heap = &self.evaluator.heap;
                let consumer_args_tagged: Vec<TaggedValue> =
                    if let Some(vals) = heap.borrow_mut().get_values_as_tagged(value) {
                        vals
                    } else {
                        vec![value] // Not a Values type - use single value directly
                    };

                // Consumer is already TaggedValue - use directly for ApplyProc.proc
                // Call consumer with the unpacked values
                Ok(StepResult::ApplyProc {
                    proc: consumer,
                    args: consumer_args_tagged,
                    cont: *original_cont,
                    env: self.evaluator.global_env.clone(),
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                })
            }

            ContValue::ResumePrimitive {
                index,
                state,
                original_cont,
            } => {
                // A resumable primitive's call has returned: resume it, with
                // the step's own dynamic environment for anything it calls.
                let step = {
                    let ctx = super::callback::CallbackContext {
                        cps: self,
                        prompt_stack: &prompt_stack,
                        dynamic_winds: &dynamic_winds,
                        exception_handlers: &exception_handlers,
                    };
                    self.evaluator
                        .primitive_registry
                        .resume(index, state, value, &ctx)
                };
                self.resumable_step(
                    index,
                    step,
                    *original_cont,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                )
            }

            ContValue::ForceCache {
                promise,
                original_cont,
            } => {
                // Thunk has returned a value. The promise's box is looked up
                // now, by object — see the variant's doc comment.
                let heap = &self.evaluator.heap;
                let now = heap
                    .borrow()
                    .promise_state(promise)
                    .expect("still a promise");

                // The thunk may have forced this very promise re-entrantly;
                // R7RS 7.3 keeps the value it left ("unless (promise-done?
                // promise)") and discards the thunk's result.
                if let patina_core::PromiseState::Forced(cached) = now {
                    return Ok(StepResult::InvokeContinuation {
                        cont: *original_cont,
                        value: cached,
                        env: self.evaluator.global_env.clone(),
                        cont_env,
                        prompt_stack,
                        dynamic_winds,
                        exception_handlers,
                    });
                }

                // A `delay-force` thunk yields another promise: this promise
                // takes over the inner's state, the inner is re-pointed at
                // this box (`promise_update`), and forcing goes round again
                // *with the same continuation* — not a new ForceCache wrapped
                // around the old one per link, which made a chain of a
                // hundred thousand a hundred-thousand-deep continuation.
                if heap.borrow().is_promise(value) {
                    heap.borrow_mut().promise_update(promise, value);
                    return self.force_promise_cps(
                        promise,
                        *original_cont,
                        cont_env,
                        prompt_stack,
                        dynamic_winds,
                        exception_handlers,
                    );
                }

                // Cache the result (non-promise value), through the funnel,
                // counted as the VM's own `force` is (#708).
                // SAFETY: the promise this continuation holds and the value
                // the thunk answered: live words of this heap, and nothing
                // collects inside this step.
                let (box_of, forced) = unsafe {
                    (
                        patina_core::Value::from_tagged(promise),
                        patina_core::Value::from_tagged(value),
                    )
                };
                heap.borrow_mut()
                    .store(patina_core::MachinePromiseBox(box_of), forced);

                // Continue with the forced value
                Ok(StepResult::InvokeContinuation {
                    cont: *original_cont,
                    value,
                    env: self.evaluator.global_env.clone(),
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                })
            }

            // Note: ParameterizeCleanup has been removed.
            // Parameterize is now a macro using dynamic-wind (lib/scheme/base/parameters.scm)
            ContValue::DynamicWindSetup {
                wind_record,
                body,
                cleanup_cont,
            } => {
                // "Before" thunk has returned (value is ignored)
                // Now push the wind record and call the body

                // Push the wind record
                let mut new_winds = dynamic_winds;
                new_winds.push(wind_record);

                // Body is already TaggedValue - use directly for ApplyProc.proc
                // Call the body thunk with the cleanup continuation
                Ok(StepResult::ApplyProc {
                    proc: body,
                    args: vec![],
                    cont: *cleanup_cont,
                    env: self.evaluator.global_env.clone(),
                    cont_env,
                    prompt_stack,
                    dynamic_winds: new_winds,
                    exception_handlers,
                })
            }

            ContValue::DynamicWindCleanup {
                after,
                wind_id,
                original_cont,
            } => {
                // Body has returned - pop wind record and call after thunk
                let mut new_winds = dynamic_winds;

                // Verify and pop the expected wind record
                // If IDs don't match, the wind was already unwound by a continuation jump
                if new_winds.last().is_some_and(|last| last.id == wind_id) {
                    new_winds.pop();
                }

                // Call the after thunk, then continue with the original value
                // We need another continuation to pass value through after the after thunk
                let after_done_cont = ContValue::DynamicWindAfterDone {
                    result_value: value,
                    original_cont,
                };

                // After is already TaggedValue - use directly for ApplyProc.proc
                Ok(StepResult::ApplyProc {
                    proc: after,
                    args: vec![],
                    cont: after_done_cont,
                    env: self.evaluator.global_env.clone(),
                    cont_env,
                    prompt_stack,
                    dynamic_winds: new_winds,
                    exception_handlers,
                })
            }

            ContValue::DynamicWindAfterDone {
                result_value,
                original_cont,
            } => {
                // "After" thunk has returned (value is ignored)
                // Continue with the saved body result
                Ok(StepResult::InvokeContinuation {
                    cont: *original_cont,
                    value: result_value,
                    env: self.evaluator.global_env.clone(),
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                })
            }

            ContValue::Jump {
                entered,
                value: jump_value,
                target,
            } => {
                // A wind thunk on the way to `target` has returned (its value
                // is ignored). A before-thunk's extent is entered now that the
                // thunk is done, so a raise inside it did not put the record
                // on the stack the raise's escape unwinds. Then travel on from
                // the live stack: the thunk ran with the stack below its
                // record, and anything it did to the stack is balanced.
                //
                // `exception_handlers` is dropped on purpose. It is the stack
                // the thunk just ran under — its own record's, installed by
                // `jump_to_continuation` — and it belongs to no one else: the
                // next thunk gets *its* record's stack, and arrival restores
                // `target`'s from the continuation (`mod.rs`). Carrying it
                // forward would leak one `dynamic-wind` call's handlers into
                // the next thunk on the path.
                let mut new_winds = dynamic_winds;
                if let Some(record) = entered {
                    new_winds.push(record);
                }
                self.jump_to_continuation(jump_value, target, cont_env, prompt_stack, new_winds)
            }

            ContValue::ExceptionHandlerCleanup { original_cont } => {
                // Thunk completed normally - pop the exception handler and continue
                // Note: The handler was already pushed when we installed this continuation,
                // so it should already be popped from exception_handlers when the thunk ran.
                // Just continue with the value.
                let mut new_handlers = exception_handlers;
                new_handlers.pop(); // Pop the handler that was installed

                Ok(StepResult::InvokeContinuation {
                    cont: *original_cont,
                    value,
                    env: self.evaluator.global_env.clone(),
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers: new_handlers,
                })
            }

            ContValue::RaiseHandlerReturn {
                continuable,
                original_exception,
                original_cont,
                popped_handler,
            } => {
                if continuable {
                    // Handler returned from raise-continuable
                    // Re-push the handler so it remains active for the rest of the
                    // thunk's dynamic extent (R7RS §6.11)
                    let mut restored_handlers = exception_handlers;
                    if let Some(handler) = popped_handler {
                        restored_handlers.push(handler);
                    }
                    // Use handler's return value as result
                    Ok(StepResult::InvokeContinuation {
                        cont: *original_cont,
                        value,
                        env: self.evaluator.global_env.clone(),
                        cont_env,
                        prompt_stack,
                        dynamic_winds,
                        exception_handlers: restored_handlers,
                    })
                } else {
                    // Handler returned from non-continuable raise
                    // This is an error - raise secondary exception through CPS
                    // Create secondary exception directly as TaggedValue
                    let irritants: Vec<TaggedValue> = original_exception.into_iter().collect();
                    let secondary_exception_tagged =
                        self.evaluator.heap.borrow_mut().alloc_exception(
                            patina_core::ExceptionKind::Error,
                            "exception handler returned from non-continuable exception".to_string(),
                            irritants,
                        );

                    // Try to raise through the exception handler stack
                    if let Some(handler_entry) = exception_handlers.last().cloned() {
                        // Pop this handler (one-shot semantics)
                        let mut new_handlers = exception_handlers;
                        new_handlers.pop();

                        // Create continuation for when handler returns (recursively)
                        let handler_return_cont = ContValue::RaiseHandlerReturn {
                            continuable: false,
                            original_exception: Some(secondary_exception_tagged),
                            original_cont,
                            popped_handler: None,
                        };

                        // Handler is already TaggedValue - use directly for ApplyProc.proc
                        // Call handler with secondary exception
                        Ok(StepResult::ApplyProc {
                            proc: handler_entry.handler,
                            args: vec![secondary_exception_tagged],
                            cont: handler_return_cont,
                            env: self.evaluator.global_env.clone(),
                            cont_env,
                            prompt_stack,
                            dynamic_winds,
                            exception_handlers: new_handlers,
                        })
                    } else {
                        // No handler - propagate to Rust level
                        use patina_core::ExceptionKind;
                        let err = EvalError::SchemeException {
                            kind: ExceptionKind::Error,
                            message: "exception handler returned from non-continuable exception"
                                .to_string(),
                            irritants_display: String::new(),
                        };
                        Err(super::exceptions::unhandled(
                            err,
                            &original_cont,
                            &cont_env,
                            &prompt_stack,
                        ))
                    }
                }
            }

            ContValue::PromptBoundary { id } => {
                // The prompt body has returned, or a resumed chain has come
                // back to its boundary. Pop the frame and deliver to what is
                // below it. By id rather than blindly the top, so that an
                // inconsistency is an internal error here and not a delivery
                // to the wrong continuation; see the variant's doc for why
                // the top is what it finds.
                let Some(idx) = prompt_stack.iter().rposition(|frame| frame.id == id) else {
                    return Err(EvalError::InternalError(format!(
                        "prompt boundary {id} reached with no frame for it on the prompt stack"
                    )));
                };
                debug_assert_eq!(
                    idx + 1,
                    prompt_stack.len(),
                    "a prompt boundary is reached with its own frame on top"
                );
                let frame = prompt_stack.split_off(idx).swap_remove(0);

                // Leaving the region closes anything installed inside it that
                // did not close itself. Normally there is nothing to do: a
                // handler installed in the body is popped by its own
                // `ExceptionHandlerCleanup` before the body's value gets
                // here, so the stack is already back to `handler_depth`.
                //
                // The exception is a handler *re-pushed* by
                // `RaiseHandlerReturn` after a continuable raise, which has no
                // cleanup pending — its `with-exception-handler` returned long
                // ago. When that re-push is replayed by resuming a composable
                // continuation, and the handler was installed *outside* this
                // prompt, the entry belongs to an extent this region does not
                // contain and nothing else would ever remove it: a later raise
                // then reaches a handler whose thunk is over. The VM has the
                // same rule by another route — its entries carry a depth, and
                // `pop_exception_handlers` sweeps them (`vm_state.rs`).
                let mut exception_handlers = exception_handlers;
                exception_handlers.truncate(frame.handler_depth.min(exception_handlers.len()));

                Ok(StepResult::InvokeContinuation {
                    cont: frame.cont,
                    value,
                    env: self.evaluator.global_env.clone(),
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                })
            }

            ContValue::AbortLanding {
                handler,
                tag,
                one,
                cont,
            } => {
                // The abort has arrived, with every stack cut back to its
                // prompt: the handler is called with the abort's values, in
                // tail position, and its value goes where the prompt's would
                // have (#1029).
                let values = if one {
                    vec![value]
                } else {
                    let listed = self.evaluator.heap.borrow().list_to_vec(value);
                    listed.expect("an abort's values travel as a proper list")
                };
                if handler == TaggedValue::FALSE {
                    // The default handler, Racket's and SRFI 226's: one
                    // thunk, called under a prompt of the same tag whose
                    // handler is the default again. Any other count is its
                    // arity error, raised here, where the handler runs.
                    let [thunk] = values[..] else {
                        return self.maybe_route_error_through_cps(
                            EvalError::WrongArity {
                                expected: "1".to_string(),
                                actual: values.len(),
                            },
                            *cont,
                            cont_env,
                            prompt_stack,
                            dynamic_winds,
                            exception_handlers,
                        );
                    };
                    return self.apply_call_with_prompt(
                        vec![thunk, tag, TaggedValue::FALSE],
                        *cont,
                        cont_env,
                        prompt_stack,
                        dynamic_winds,
                        exception_handlers,
                    );
                }
                Ok(StepResult::ApplyProc {
                    proc: handler,
                    args: values,
                    cont: *cont,
                    env: self.evaluator.global_env.clone(),
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                })
            }

            ContValue::ExitLanding { status } => {
                // Reached only by arriving, which `jump_to_continuation` ends
                // the process at; ended here too, so no path runs on past an
                // exit.
                patina_runtime::exit_status::end_process(status)
            }

            ContValue::ComposableInvokeStep {
                target,
                value: resume_value,
                index,
                cont,
            } => {
                // The `before` thunk of the captured extent at `index` has
                // returned (its value is ignored), so the extent is entered
                // now — after the thunk, as `DynamicWindSetup` and `Jump` do,
                // so that a raise inside it did not run under a record that
                // was not yet on the stack. Then on to the next extent, or to
                // the chain itself.
                let mut new_winds = dynamic_winds;
                new_winds.push(target.dynamic_winds[index].clone());
                self.resume_composable(
                    target,
                    resume_value,
                    index + 1,
                    *cont,
                    cont_env,
                    prompt_stack,
                    new_winds,
                    exception_handlers,
                )
            }
        }
    }
}
