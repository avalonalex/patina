//! Procedure application for CPS evaluation
//!
//! This module contains `apply_cps_step` which handles CPS-mode procedure
//! application, including special handling for CPS-sensitive primitives like
//! `call-with-values`, `force`, `dynamic-wind`, the prompt API, and
//! exception handling.
//!
//! The short-name match below is where this backend claims its control
//! primitives, and it claims them at *apply* time: the match sees the
//! primitive whatever name reached it, so `(define dw dynamic-wind)` and
//! `(dw …)` work. `call/cc` is claimed here too since #441; the CPS
//! transform used to claim it syntactically, by the spelling of the call's
//! operator, so the value did not work as a procedure and a variable of that
//! spelling was taken for it (Track Q §1.2). The VM claims the same names,
//! less `force` and plus `values`, by qualified name in
//! `vm_control_primitive`.

use super::CpsEvaluator;
use super::types::{ContEnv, ContValue, ExceptionHandler, PromptFrame, StepResult};
use crate::eval::error::EvalError;
use patina_core::Environment;
use patina_core::cps_expr::{CpsParam, CpsPrimitive, LambdaShape};
use patina_core::tagged_value::TaggedValue;
use patina_core::{DynamicWindRecord, Procedure};
use std::rc::Rc;

/// The continuation variable a `Step::Eval`'s expression delivers its value
/// to, bound to the primitive's `ResumePrimitive` continuation. Not a name
/// the transform's gensyms (`k_N`) can take.
const EVAL_K: &str = "%eval-k";

impl<'a> CpsEvaluator<'a> {
    /// Apply a CPS procedure (returns StepResult for trampolining)
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_cps_step(
        &self,
        proc_tagged: TaggedValue,
        args: Vec<TaggedValue>,
        cont: ContValue,
        _env: Rc<Environment>,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        let heap = &self.evaluator.heap;

        // Extract all type checks upfront to ensure borrows are released before nested heap access
        // This avoids RefCell borrow conflicts when primitives need to borrow the heap.
        //
        // One borrow rather than three, and the two rarer questions are asked
        // only when the first says no: every procedure call comes through
        // here, and a continuation or a parameter object in operator position
        // is the exception.
        let (proc_opt, cont_opt, param_opt) = {
            let heap_ref = heap.borrow();
            match heap_ref.get_procedure(proc_tagged) {
                Some(p) => (Some(p), None, None),
                None => match heap_ref.get_continuation(proc_tagged) {
                    Some(k) => (None, Some(k), None),
                    None => (None, None, heap_ref.parameter_parts(proc_tagged)),
                },
            }
        };

        // Dispatch based on extracted types
        if let Some(p) = proc_opt {
            match p.as_ref() {
                // CPS lambda: evaluate the CPS body with continuation bound
                Procedure::CpsLambda {
                    shape,
                    env: lambda_env,
                } => {
                    let LambdaShape {
                        params,
                        variadic,
                        cont_param,
                        body,
                        binding_scopes,
                    } = &**shape;
                    // Create new environment for the lambda
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "[machine] the frame of a lambda's call, in the machine: the \
                                  arguments are bound in it and it goes into the step this \
                                  function returns, which the trampoline roots at its safe point. \
                                  A step polls no safe point of its own, and binding the arguments \
                                  calls nothing"
                    )]
                    let new_env = Rc::new(Environment::child_frame(lambda_env.clone()));

                    // Check arity - route through exception handlers
                    let min_args = params.len();
                    if variadic.is_none() && args.len() != min_args {
                        return self.maybe_route_error_through_cps(
                            EvalError::WrongArity {
                                expected: min_args.to_string(),
                                actual: args.len(),
                            },
                            cont,
                            cont_env,
                            prompt_stack,
                            dynamic_winds,
                            exception_handlers,
                        );
                    }
                    if args.len() < min_args {
                        return self.maybe_route_error_through_cps(
                            EvalError::WrongArity {
                                expected: format!("at least {}", min_args),
                                actual: args.len(),
                            },
                            cont,
                            cont_env,
                            prompt_stack,
                            dynamic_winds,
                            exception_handlers,
                        );
                    }

                    // One rule for every parameter, fixed or variadic. A
                    // parameter a macro introduced binds at its own scopes,
                    // which already say where it was written. One written in
                    // source binds by name, for the source references that
                    // reach it that way, and at the scopes it stands in, for
                    // the macro-introduced ones that resolve by scope.
                    //
                    // A frame's own bindings, made with no heap and no kind
                    // test (#834).
                    let bind = |param: &CpsParam, value: TaggedValue| {
                        if !param.scopes.is_empty() {
                            new_env.bind_with_scopes(
                                Rc::clone(&param.name),
                                param.scopes.clone(),
                                value,
                            );
                        } else if binding_scopes.is_empty() {
                            new_env.bind(Rc::clone(&param.name), value);
                        } else {
                            // One cell, reachable both ways: by name for the
                            // references written in source, and under the
                            // scopes it stands in for the macro-introduced
                            // ones. Two cells — a `define` *and* a
                            // `define_with_scopes` — is the freeze
                            // `define_scoped_definition`'s own doc warns
                            // about, where a `set!` through one path leaves
                            // the other stale. That is Larceny triage family
                            // 38's obstacle, and this is what removes it.
                            new_env.bind_scoped_definition(
                                Rc::clone(&param.name),
                                (**binding_scopes).clone(),
                                value,
                            );
                        }
                    };

                    for (param, arg) in params.iter().zip(args.iter()) {
                        bind(param, *arg);
                    }

                    if let Some(variadic_param) = variadic {
                        // Build rest list directly as TaggedValue (no conversion needed)
                        let heap = &self.evaluator.heap;
                        let rest_list = heap
                            .borrow_mut()
                            .list_from_iter(args[params.len()..].iter().copied());
                        bind(variadic_param, rest_list);
                    }

                    // CRITICAL: Start with a FRESH continuation environment for the lambda body!
                    // Only bind the continuation parameter - don't carry over stale continuations
                    // from the caller. The lambda body's let-cont expressions will create new
                    // local continuations as needed.
                    let new_cont_env = ContEnv::new().insert(cont_param.clone(), cont);

                    // Return Continue step instead of recursive call
                    Ok(StepResult::Continue {
                        expr: Rc::clone(body),
                        env: new_env,
                        param: None,
                        cont_env: new_cont_env,
                        prompt_stack,
                        dynamic_winds,
                        exception_handlers,
                    })
                }

                Procedure::Primitive {
                    name,
                    qualified_name,
                    ..
                } => {
                    // The CPS-sensitive primitives, picked by the binding
                    // they came from, never the name alone: a host's
                    // primitive of the same name in a library of its own is
                    // an ordinary primitive (#710). The VM picks the same by
                    // the same names (`VM_INTERCEPTED_PRIMITIVES`). The short
                    // name is matched first, which rejects every other
                    // primitive as cheaply as before; the qualified name
                    // confirms the binding.
                    let bound = |q: &str| &**qualified_name == q;
                    match *name {
                        "call-with-values" if bound("patina.internal.control/call-with-values") => {
                            self.apply_call_with_values(
                                args,
                                cont,
                                cont_env,
                                prompt_stack,
                                dynamic_winds,
                                exception_handlers,
                            )
                        }

                        "call-with-current-continuation" | "call/cc"
                            if bound("patina.internal.control/call-with-current-continuation")
                                || bound("patina.internal.control/call/cc") =>
                        {
                            self.apply_call_cc(
                                args,
                                cont,
                                cont_env,
                                prompt_stack,
                                dynamic_winds,
                                exception_handlers,
                            )
                        }

                        "force" if bound("patina.internal.lazy/force") => self.apply_force(
                            args,
                            cont,
                            cont_env,
                            prompt_stack,
                            dynamic_winds,
                            exception_handlers,
                        ),

                        "dynamic-wind" if bound("patina.internal.control/dynamic-wind") => self
                            .apply_dynamic_wind(
                                args,
                                cont,
                                cont_env,
                                prompt_stack,
                                dynamic_winds,
                                exception_handlers,
                            ),

                        "exit" if bound("patina.internal.system/exit") => self.apply_exit(
                            args,
                            cont,
                            cont_env,
                            prompt_stack,
                            dynamic_winds,
                            exception_handlers,
                        ),

                        "with-exception-handler"
                            if bound("patina.internal.errors/with-exception-handler") =>
                        {
                            self.apply_with_exception_handler(
                                args,
                                cont,
                                cont_env,
                                prompt_stack,
                                dynamic_winds,
                                exception_handlers,
                            )
                        }

                        "raise" if bound("patina.internal.errors/raise") => self.apply_raise(
                            args,
                            cont,
                            cont_env,
                            prompt_stack,
                            dynamic_winds,
                            exception_handlers,
                            false,
                        ),

                        "raise-continuable"
                            if bound("patina.internal.errors/raise-continuable") =>
                        {
                            self.apply_raise(
                                args,
                                cont,
                                cont_env,
                                prompt_stack,
                                dynamic_winds,
                                exception_handlers,
                                true,
                            )
                        }

                        "error" if bound("patina.internal.errors/error") => self.apply_error(
                            args,
                            cont,
                            cont_env,
                            prompt_stack,
                            dynamic_winds,
                            exception_handlers,
                        ),

                        "apply" if bound("patina.internal.control/apply") => self.apply_apply(
                            args,
                            cont,
                            cont_env,
                            prompt_stack,
                            dynamic_winds,
                            exception_handlers,
                        ),

                        "call-with-continuation-prompt"
                            if bound("patina.internal.control/call-with-continuation-prompt") =>
                        {
                            self.apply_call_with_prompt(
                                args,
                                cont,
                                cont_env,
                                prompt_stack,
                                dynamic_winds,
                                exception_handlers,
                            )
                        }

                        "abort-current-continuation"
                            if bound("patina.internal.control/abort-current-continuation") =>
                        {
                            self.apply_abort_current_continuation(
                                args,
                                cont,
                                cont_env,
                                prompt_stack,
                                dynamic_winds,
                                exception_handlers,
                            )
                        }

                        _ => {
                            // For other primitives, delegate to direct evaluator
                            self.apply_other_primitive(
                                p.clone(),
                                args,
                                cont,
                                cont_env,
                                prompt_stack,
                                dynamic_winds,
                                exception_handlers,
                            )
                        }
                    }
                }
            }
        } else if let Some(k) = cont_opt {
            // Invoking a captured continuation - non-local control transfer.
            //
            // `(k v)` delivers v; `(k)` and `(k v1 v2 …)` deliver a #<values>
            // object, through the same `values_from` the `values` primitive
            // itself uses, so a `call-with-values` around the capture unpacks
            // them and a plain continuation receives the object. Refusing anything but one
            // argument — which this did until 2026-08-25 — is not an arity
            // rule R7RS has: §6.10 lets a continuation accept as many values
            // as the context it was captured in. SRFI 1 relies on it, and the
            // whole n-ary half of `(scheme list)` was unusable here because
            // `%cars+cdrs` bails out with `(abort '() '())`.
            let val_tagged = heap.borrow_mut().values_from(args);

            // A composable continuation *returns* to its invoker — it extends
            // the machine rather than replacing it — so it is entered as a
            // step, with `cont` as where its chain comes back to
            // (`prompts.rs`). A full one is a jump: travel from the live
            // winds to the captured ones, one thunk per step, then park the
            // escape (`wind.rs`).
            if k.boundary.is_some() {
                return self.invoke_composable(
                    k,
                    val_tagged,
                    cont,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                );
            }
            self.jump_to_continuation(val_tagged, k, cont_env, prompt_stack, dynamic_winds)
        } else if let Some((current, _converter)) = param_opt {
            // Setting one, `(p v)`, is `%parameter-set!`, whose converter is a
            // call this machine makes rather than one from Rust (#478).
            let set_index = (args.len() == 1)
                .then(|| {
                    self.evaluator
                        .primitive_registry
                        .resolve_index("scheme.base/%parameter-set!")
                })
                .flatten();
            if let Some(index) = set_index {
                return self.start_resumable(
                    index,
                    &[proc_tagged, args[0]],
                    cont,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                );
            }
            // Parameters are callable - pass TaggedValue args directly
            self.apply_parameter(
                current,
                args,
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            )
        } else {
            // Not a procedure - generate error with type name from heap
            let type_name = heap.borrow().type_name(proc_tagged);
            self.maybe_route_error_through_cps(
                EvalError::NotAProcedure(format!("#<{}>", type_name)),
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            )
        }
    }

    // Helper methods for specific primitive applications

    fn apply_call_with_values(
        &self,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        // (call-with-values producer consumer)
        // In CPS: call producer with a continuation that will call consumer
        if args.len() != 2 {
            return self.maybe_route_error_through_cps(
                EvalError::WrongArity {
                    expected: "2".to_string(),
                    actual: args.len(),
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }
        // Both producer and consumer stay as TaggedValue
        let producer = args[0];
        let consumer = args[1];

        // We create a special "CallWithValuesConsumer" continuation that:
        // 1. Unpacks the values from producer
        // 2. Calls consumer with those values
        // 3. Passes result to the original continuation
        let values_cont = ContValue::CallWithValuesConsumer {
            consumer,
            original_cont: Box::new(cont),
        };

        // Call producer with the values continuation
        Ok(StepResult::ApplyProc {
            proc: producer,
            args: vec![],
            cont: values_cont,
            env: self.evaluator.global_env.clone(),
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        })
    }

    fn apply_force(
        &self,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        // (force promise)
        // In CPS: if promise is forced, return value; else call thunk in CPS mode
        if args.len() != 1 {
            return self.maybe_route_error_through_cps(
                EvalError::WrongArity {
                    expected: "1".to_string(),
                    actual: args.len(),
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }
        // Pass TaggedValue directly - force_promise_cps handles extraction
        self.force_promise_cps(
            args[0],
            cont,
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        )
    }

    /// `(call/cc proc)`: capture the continuation this call returns to, with
    /// the machine state it carries, and apply `proc` to it.
    ///
    /// The whole of this backend's `call/cc` since #441. It was a `CallCC`
    /// node the CPS transform made of any call *spelled* `call/cc`, which
    /// left the value itself unimplemented and took a variable of that
    /// spelling for the procedure. Here it is claimed by the value, like
    /// every other control primitive in the match above.
    fn apply_call_cc(
        &self,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        if args.len() != 1 {
            return self.maybe_route_error_through_cps(
                EvalError::WrongArity {
                    expected: "1".to_string(),
                    actual: args.len(),
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }
        let captured = self.reify_continuation_tagged(
            &cont,
            &cont_env,
            &dynamic_winds,
            &exception_handlers,
            &prompt_stack,
        );
        Ok(StepResult::ApplyProc {
            proc: args[0],
            args: vec![captured],
            cont,
            env: self.evaluator.global_env.clone(),
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        })
    }

    fn apply_dynamic_wind(
        &self,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        // (dynamic-wind before body after)
        // Sets up handlers to be called when entering/leaving this dynamic extent
        if args.len() != 3 {
            return self.maybe_route_error_through_cps(
                EvalError::WrongArity {
                    expected: "3".to_string(),
                    actual: args.len(),
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }
        // Keep all thunks as TaggedValue for ApplyProc
        let before = args[0]; // Keep as TaggedValue
        let body = args[1]; // Keep as TaggedValue
        let after = args[2]; // Keep as TaggedValue

        // The record remembers the handler stack of this call: a thunk a
        // continuation jump runs later gets this stack, not the jump's
        // (R7RS §6.10 — see the field's doc).
        let wind_record =
            DynamicWindRecord::new(before, after, Rc::from(exception_handlers.as_slice()));
        let wind_id = wind_record.id;

        // Create cleanup continuation that will:
        // 1. Pop the wind record
        // 2. Call the after thunk
        // 3. Continue with the original continuation
        let cleanup_cont = ContValue::DynamicWindCleanup {
            after, // TaggedValue
            wind_id,
            original_cont: Box::new(cont),
        };

        // Create a continuation for after the "before" thunk completes
        let setup_cont = ContValue::DynamicWindSetup {
            wind_record,
            body, // TaggedValue
            cleanup_cont: Box::new(cleanup_cont),
        };

        // Call the before thunk - result is ignored
        Ok(StepResult::ApplyProc {
            proc: before,
            args: vec![],
            cont: setup_cont,
            env: self.evaluator.global_env.clone(),
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        })
    }

    fn apply_with_exception_handler(
        &self,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        // (with-exception-handler handler thunk)
        // Installs handler for duration of thunk's dynamic extent
        if args.len() != 2 {
            return self.maybe_route_error_through_cps(
                EvalError::WrongArity {
                    expected: "2".to_string(),
                    actual: args.len(),
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }
        // Both handler and thunk stay as TaggedValue
        let heap = &self.evaluator.heap;
        let handler = args[0]; // Keep as TaggedValue
        let thunk = args[1]; // Keep as TaggedValue

        // Verify both are procedures. Decide inside the borrow, route outside
        // it: `maybe_route_error_through_cps` allocates the exception object,
        // so it takes `borrow_mut()` and would panic against a live `borrow()`.
        let bad_argument = {
            let heap_ref = heap.borrow();
            if !heap_ref.is_callable(handler) {
                Some("with-exception-handler: first argument must be a procedure")
            } else if !heap_ref.is_callable(thunk) {
                Some("with-exception-handler: second argument must be a procedure")
            } else {
                None
            }
        };
        if let Some(message) = bad_argument {
            return self.maybe_route_error_through_cps(
                EvalError::TypeError(message.to_string()),
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }

        // Create cleanup continuation that pops the handler when thunk completes
        let cleanup_cont = ContValue::ExceptionHandlerCleanup {
            original_cont: Box::new(cont),
        };

        // Push the exception handler onto the stack. It records no wind depth:
        // a raise does not unwind, so there is nothing to unwind *to*.
        let new_handler = ExceptionHandler { handler };
        let mut new_exception_handlers = exception_handlers;
        new_exception_handlers.push(new_handler);

        // Call the thunk with cleanup continuation
        Ok(StepResult::ApplyProc {
            proc: thunk,
            args: vec![],
            cont: cleanup_cont,
            env: self.evaluator.global_env.clone(),
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers: new_exception_handlers,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_raise(
        &self,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
        continuable: bool,
    ) -> Result<StepResult, EvalError> {
        // (raise obj) or (raise-continuable obj)
        if args.len() != 1 {
            return self.maybe_route_error_through_cps(
                EvalError::WrongArity {
                    expected: "1".to_string(),
                    actual: args.len(),
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }
        // Exception already comes as TaggedValue - no conversion needed!
        let exception_tagged = args[0];

        if let Some(handler_entry) = exception_handlers.last().cloned() {
            // Pop this handler (one-shot semantics for handler invocation)
            let mut new_handlers = exception_handlers;
            new_handlers.pop();

            // The wind stack is left as the raise found it. R7RS 6.11 calls
            // the handler in the dynamic environment of the `raise`, and a
            // raise crosses no dynamic extent, so no after-thunk is due here.
            // The unwind belongs to `guard`, whose `guard-k` jump runs the
            // after-thunks through the ordinary wind machinery (Track L
            // triage families 22 and 28).

            // Create continuation for when handler returns
            let handler_return_cont = ContValue::RaiseHandlerReturn {
                continuable,
                original_exception: if continuable {
                    None
                } else {
                    Some(exception_tagged)
                },
                original_cont: Box::new(cont),
                popped_handler: if continuable {
                    Some(handler_entry.clone())
                } else {
                    None
                },
            };

            // Handler is already TaggedValue - use directly for ApplyProc.proc
            // Call the handler in the raise's own dynamic extent
            Ok(StepResult::ApplyProc {
                proc: handler_entry.handler,
                args: vec![exception_tagged],
                cont: handler_return_cont,
                env: self.evaluator.global_env.clone(),
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers: new_handlers,
            })
        } else {
            // No handler - propagate to Rust level
            use crate::eval::format_display_tagged;
            use patina_core::ExceptionKind;
            let heap = &self.evaluator.heap;
            // An interrupt no handler took, raised again by a declining
            // `guard`, leaves as the interrupt it is, for the runner that
            // ends a script on one (#701).
            let interrupt = heap
                .borrow()
                .get_exception(exception_tagged)
                .is_some_and(|(kind, _, _)| *kind == ExceptionKind::Interrupt);
            let err = if interrupt {
                EvalError::Interrupt
            } else {
                // One wording for both — see the VM's `vm_raise_value` for
                // why: `guard` re-raises with `raise-continuable`, so
                // "continuable" here described the expansion rather than the
                // user's code.
                EvalError::SchemeException {
                    kind: ExceptionKind::Error,
                    message: format_display_tagged(exception_tagged, heap),
                    irritants_display: String::new(),
                }
            };
            Err(super::exceptions::unhandled(
                err,
                &cont,
                &cont_env,
                &prompt_stack,
            ))
        }
    }

    fn apply_error(
        &self,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        // (error message obj ...) - Create error object and raise it
        if args.is_empty() {
            return self.maybe_route_error_through_cps(
                EvalError::WrongArity {
                    expected: "at least 1".to_string(),
                    actual: args.len(),
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }

        // R7RS 6.11 says the message *should* be a string — advice, not a
        // requirement. A non-string is displayed instead of refused; see the
        // `error` primitive in patina-primitives for why. Extracted before
        // anything else takes `borrow_mut()` to allocate the exception.
        let heap = &self.evaluator.heap;
        let message_opt = heap.borrow().get_string_contents(args[0]);
        let message = match message_opt {
            Some(m) => m,
            None => crate::eval::format_display_tagged(args[0], heap),
        };

        // Remaining arguments are irritants - already TaggedValue!
        let irritants_tagged: Vec<TaggedValue> = args[1..].to_vec();

        // Create exception object directly as TaggedValue
        let exception_tagged = heap.borrow_mut().alloc_exception(
            patina_core::ExceptionKind::Error,
            message,
            irritants_tagged,
        );

        self.apply_raise(
            vec![exception_tagged],
            cont,
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers,
            false,
        )
    }

    fn apply_apply(
        &self,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        // (apply proc arg1 ... args)
        // The last argument must be a list
        if args.len() < 2 {
            let err = EvalError::WrongArity {
                expected: "at least 2".to_string(),
                actual: args.len(),
            };
            return self.maybe_route_error_through_cps(
                err,
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }

        let heap = &self.evaluator.heap;
        let proc = args[0]; // Keep as TaggedValue for ApplyProc.proc
        let last_idx = args.len() - 1;

        // Flatten: take args[1..last] (already TaggedValue) and append the list in args[last]
        let mut flat_args_tagged: Vec<TaggedValue> = args[1..last_idx].to_vec();

        // Append the list - use heap's native methods for TaggedValue pairs
        let last_arg = args[last_idx];
        let mut current = last_arg;

        loop {
            if current.is_null() {
                break;
            }
            // Extract car and cdr using heap helper
            if let Some((car, cdr)) = heap.borrow().try_pair(current) {
                flat_args_tagged.push(car);
                current = cdr;
            } else {
                let err = EvalError::TypeError(format!(
                    "apply: last argument must be a list, got {}",
                    heap.borrow().type_name(last_arg)
                ));
                return self.maybe_route_error_through_cps(
                    err,
                    cont,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                );
            }
        }

        // Now apply the procedure with the flattened arguments
        Ok(StepResult::ApplyProc {
            proc,
            args: flat_args_tagged,
            cont,
            env: self.evaluator.global_env.clone(),
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_other_primitive(
        &self,
        p: Rc<Procedure>,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        // For other primitives, use the primitive registry with TaggedValue args directly.
        // Higher-order primitives like map/for-each should be implemented
        // in Scheme (lib/scheme/base/) for proper CPS compatibility.
        //
        // IMPORTANT: Wrap primitive calls to catch I/O and read errors
        // and route them through the CPS exception handler stack.
        //
        // Extract pre-computed qualified name and index cache from the primitive
        let (qualified_name, registry_index) = match p.as_ref() {
            Procedure::Primitive {
                qualified_name,
                registry_index,
                ..
            } => (qualified_name.as_ref(), registry_index),
            _ => {
                // Unreachable: the only caller matches `Procedure::Primitive`
                // first. `InternalError`, not `TypeError`, because
                // `is_catchable()` treats the latter as a user condition — a
                // future routing sweep would otherwise let Scheme code catch
                // an interpreter bug.
                return Err(EvalError::InternalError(
                    "apply_other_primitive called with non-primitive procedure".to_string(),
                ));
            }
        };

        // A resumable primitive hands its calls to this machine rather than
        // making them from Rust (`patina_primitives::Step`, #477, #478).
        let resumable = self
            .evaluator
            .primitive_registry
            .resolve_index_cached(qualified_name, registry_index)
            .filter(|&index| self.evaluator.primitive_registry.is_resumable(index));
        if let Some(index) = resumable {
            return self.start_resumable(
                index,
                &args,
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }

        // Dispatch through the cached registry index — no name hashing. The
        // owned entry point moves `args` straight into higher-order handlers
        // instead of re-copying them at the registry boundary. The context
        // carries this step's dynamic environment, so a callback the
        // primitive makes runs under it (`callback.rs`).
        let prim_result = {
            let ctx = super::callback::CallbackContext {
                cps: self,
                prompt_stack: &prompt_stack,
                dynamic_winds: &dynamic_winds,
                exception_handlers: &exception_handlers,
            };
            self.evaluator.primitive_registry.apply_cached_owned(
                qualified_name,
                registry_index,
                args,
                &ctx,
            )
        };
        // Taken whatever the result, so it can never describe a later call.
        let declined_by_every_handler = super::types::take_unhandled_in_callback();

        match prim_result {
            Err(err) if declined_by_every_handler => Err(super::exceptions::unhandled(
                err,
                &cont,
                &cont_env,
                &prompt_stack,
            )),
            Ok(result_tagged) => {
                // Return InvokeContinuation step instead of recursive call
                Ok(StepResult::InvokeContinuation {
                    cont,
                    value: result_tagged,
                    env: self.evaluator.global_env.clone(),
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                })
            }
            Err(err) => {
                // Check if this error should be routed through CPS handlers
                self.maybe_route_error_through_cps(
                    err,
                    cont,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                )
            }
        }
    }

    /// Start the resumable primitive at registry `index` on `args`, and act on
    /// the [`Step`](patina_primitives::Step) it returns, as words.
    #[allow(clippy::too_many_arguments)]
    fn start_resumable(
        &self,
        index: usize,
        args: &[TaggedValue],
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        let step = {
            let ctx = super::callback::CallbackContext {
                cps: self,
                prompt_stack: &prompt_stack,
                dynamic_winds: &dynamic_winds,
                exception_handlers: &exception_handlers,
            };
            self.evaluator.primitive_registry.start(index, args, &ctx)
        };
        self.resumable_step(
            index,
            step,
            cont,
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        )
    }

    /// A built-in primitive's load at its call (`StepResult::LoadAtCall`,
    /// #947), at the top of the trampoline: load the library `name` names
    /// under the step's own dynamic environment, as the primitive loaded it
    /// from Rust until #947, and resume the primitive, whose
    /// `ResumePrimitive` continuation `cont` is, with the library or the
    /// error its load failed with. What the resume answers is a step like any
    /// other ([`Self::resumable_step`]).
    ///
    /// The load still defers collection as it did beneath the primitive's
    /// context: the guard this takes (`GcDeferGuard::holding`, for the
    /// primitive's state, continuation and stacks it holds in locals) keeps
    /// the depth above 0 for the whole load and until the primitive has taken
    /// its state back (`resume_loaded`), so a `Form` trampoline the load
    /// starts collects nothing whether or not it finds the driver held.
    /// It stays so for good: 4e.8b lends the driver only to the VM's load
    /// stub, whose state is in a frame of the machine, and leaves this load
    /// deferred, its locals unrooted (the owner's ruling of 2026-12-01 on
    /// #977's Q3, #948). The trampoline collects between the loads of one
    /// call, not inside a load.
    ///
    /// The step itself is run at the top of the trampoline's loop, after its
    /// poll, so a collection can run before each load of a call, between the
    /// primitive's start or resume and the load it asks for, with the step
    /// rooted (`StepRoots`). The VM has no safe point there (`docs/GC_DESIGN.md`,
    /// "Loads at a call").
    #[allow(clippy::too_many_arguments)]
    pub(super) fn load_at_call(
        &self,
        name: TaggedValue,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        let ContValue::ResumePrimitive {
            index,
            state,
            original_cont,
        } = cont
        else {
            return Err(EvalError::InternalError(
                "a load step lost its primitive".into(),
            ));
        };
        let evaluator = self.evaluator;
        let name = patina_primitives::library_name_of(&evaluator.heap.borrow(), name)
            .ok_or_else(|| EvalError::InternalError("a load step lost its name".into()))?;
        let step = {
            let context = super::callback::CallbackContext {
                cps: self,
                prompt_stack: &prompt_stack,
                dynamic_winds: &dynamic_winds,
                exception_handlers: &exception_handlers,
            };
            let deferred = patina_core::GcDeferGuard::holding(&evaluator.heap);
            #[expect(
                clippy::disallowed_methods,
                reason = "[guarded] holds the primitive's `state`, `original_cont`, `cont_env` \
                          and the step's three stacks across the load, which runs library \
                          bodies, under `deferred`, this frame's own `GcDeferGuard::holding`, \
                          which keeps the depth above 0 for the whole load and until \
                          `resume_loaded` has taken `state` into a context, and panics in a \
                          check build if a collection ran inside it. That guard is the whole \
                          deferral: this loader hands each body to its registry entry \
                          (`ParsedLibrary::hand_to`, which drops the parsed library's guard \
                          before the body runs), and a `Form` trampoline the load starts takes \
                          the driver where it finds it free, as under a `Callback` trampoline. \
                          A stub frame's own load is the one nested loop Q3 lets collect, and \
                          4e.8b lends the driver only to the VM's: this load collects nothing, \
                          for good (the owner's ruling of 2026-12-01 on #977's Q3, #948)"
            )]
            let outcome = evaluator
                .load_library_with(&name, &context)
                .map_err(patina_runtime::LibraryError::into_eval_error);
            // Held until the primitive has taken its state: until then the
            // word is only in this frame's locals.
            let step = evaluator
                .primitive_registry
                .resume_loaded(index, state, outcome, &context);
            drop(deferred);
            step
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

    /// What a resumable primitive's step means for this machine: its value
    /// delivered to `cont`, or the call it asks for made with a
    /// `ResumePrimitive` continuation that brings the result back to it —
    /// so nothing of the primitive is on the Rust stack while the call runs.
    /// A collection it asks for is a step of its own under the same
    /// continuation, which the trampoline runs before anything else
    /// (`StepResult::CollectAtCall`, #639). An error goes where any
    /// primitive's does.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resumable_step(
        &self,
        index: usize,
        step: Result<patina_primitives::TaggedBuiltinStep, EvalError>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        // Taken whatever the result, so it can never describe a later call.
        let declined_by_every_handler = super::types::take_unhandled_in_callback();
        match step {
            Ok(patina_primitives::TaggedBuiltinStep::Done(value)) => {
                Ok(StepResult::InvokeContinuation {
                    cont,
                    value,
                    env: self.evaluator.global_env.clone(),
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                })
            }
            Ok(patina_primitives::TaggedBuiltinStep::Call {
                callee,
                args,
                state,
            }) => Ok(StepResult::ApplyProc {
                proc: callee,
                args: args.into_vec(),
                cont: ContValue::ResumePrimitive {
                    index,
                    state,
                    original_cont: Box::new(cont),
                },
                env: self.evaluator.global_env.clone(),
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            }),
            Ok(patina_primitives::TaggedBuiltinStep::LoadLibrary { name, state }) => {
                Ok(StepResult::LoadAtCall {
                    name,
                    cont: ContValue::ResumePrimitive {
                        index,
                        state,
                        original_cont: Box::new(cont),
                    },
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                })
            }
            Ok(patina_primitives::TaggedBuiltinStep::Collect { kind, state }) => {
                Ok(StepResult::CollectAtCall {
                    kind,
                    cont: ContValue::ResumePrimitive {
                        index,
                        state,
                        original_cont: Box::new(cont),
                    },
                    env: self.evaluator.global_env.clone(),
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                })
            }
            Ok(patina_primitives::TaggedBuiltinStep::Eval { expr, env, state }) => {
                let resume = |cont| ContValue::ResumePrimitive {
                    index,
                    state,
                    original_cont: Box::new(cont),
                };
                let context = super::callback::CallbackContext {
                    cps: self,
                    prompt_stack: &prompt_stack,
                    dynamic_winds: &dynamic_winds,
                    exception_handlers: &exception_handlers,
                };
                #[expect(
                    clippy::disallowed_methods,
                    reason = "[cx] holds the primitive's `state` (in `resume`), `cont`, \
                              `cont_env`, `env` and the step's three stacks across the datum's \
                              expansion, which loads libraries and runs their bodies. Guarded on \
                              the data: the whole expansion, its loads included, runs in a context \
                              (`NoGcScope::cross`), beneath which nothing collects: the depth is \
                              above 0 throughout, so a `Form` trampoline the load starts \
                              collects nothing whether it finds the driver held or takes it, as \
                              it does beneath a `Callback` run under the detached `ApplyContext`, \
                              whose own scope and guard defer it besides (point C, which \
                              PRD/GC_PRD.md §11.3 keeps under `NoGcScope` for good; 8b leaves it \
                              so)"
                )]
                let evaluated = self.eval_step(expr, &env, &context);
                let declined = super::types::take_unhandled_in_callback();
                match evaluated {
                    // On this trampoline, under a continuation environment
                    // of its own that binds only where its value goes.
                    Ok(expr) => Ok(StepResult::Continue {
                        expr,
                        env,
                        param: None,
                        cont_env: ContEnv::new().insert(EVAL_K.into(), resume(cont)),
                        prompt_stack,
                        dynamic_winds,
                        exception_handlers,
                    }),
                    Err(err) if declined => Err(super::exceptions::unhandled(
                        err,
                        &cont,
                        &cont_env,
                        &prompt_stack,
                    )),
                    Err(err) => self.maybe_route_error_through_cps(
                        err,
                        cont,
                        cont_env,
                        prompt_stack,
                        dynamic_winds,
                        exception_handlers,
                    ),
                }
            }
            Err(err) if declined_by_every_handler => Err(super::exceptions::unhandled(
                err,
                &cont,
                &cont_env,
                &prompt_stack,
            )),
            Err(err) => self.maybe_route_error_through_cps(
                err,
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            ),
        }
    }

    /// A `Step::Eval`'s datum made ready for this trampoline: imports installed
    /// during expansion, then transformed to deliver its value to [`EVAL_K`].
    ///
    /// The tree it answers holds the datum's literals' words, and is a Rust
    /// local until the trampoline takes it as its next step, whose next safe
    /// point roots it. So the pool that roots those words outlives this
    /// call: it is retired to the evaluator (`Evaluator::retire_pool`,
    /// #869), which releases it once nothing can find the step unrooted.
    fn eval_step(
        &self,
        expr: TaggedValue,
        env: &Rc<Environment>,
        context: &super::callback::CallbackContext<'_, '_, '_>,
    ) -> Result<Rc<patina_core::CpsExpr>, EvalError> {
        #[expect(
            clippy::disallowed_methods,
            reason = "[holds-nothing] holds nothing of its own: the datum moves into the \
                      expansion; the caller, `resumable_step`, gives what it holds across this"
        )]
        let (core, literals) =
            super::callback::expand_for_eval(self.evaluator, expr, env, context)?;
        let cps = patina_ir::CpsTransformer::new(&literals).transform(&core, &EVAL_K.into());
        self.evaluator.retire_pool(literals);
        Ok(Rc::new(cps))
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_parameter(
        &self,
        current: Option<TaggedValue>,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        // Parameters can be called with 0 or 1 arguments:
        // (param)      => get current value (top of stack)
        // (param val)  => `%parameter-set!`, dispatched before this is reached
        let result_tagged = match args.len() {
            0 => {
                // The current value (top of stack), read by value (#708)
                current.ok_or_else(|| {
                    EvalError::InvalidSyntax("parameter stack is empty".to_string())
                })?
            }
            // Setting it, `(p v)`, never reaches here: `apply_cps_step` sends
            // that to `%parameter-set!` first, whose converter is a call this
            // machine makes (#478). It ran the converter from Rust here, on a
            // nested trampoline.
            _ => {
                return self.maybe_route_error_through_cps(
                    EvalError::WrongArity {
                        expected: "0 or 1".to_string(),
                        actual: args.len(),
                    },
                    cont,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                );
            }
        };

        Ok(StepResult::InvokeContinuation {
            cont,
            value: result_tagged,
            env: self.evaluator.global_env.clone(),
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        })
    }

    /// Evaluate a CPS primitive operation
    ///
    /// Takes TaggedValue args directly and returns TaggedValue for efficiency.
    pub(super) fn eval_primop(
        &self,
        op: &CpsPrimitive,
        args: Vec<TaggedValue>,
        prompt_stack: &[PromptFrame],
        dynamic_winds: &[DynamicWindRecord],
        exception_handlers: &[ExceptionHandler],
    ) -> Result<TaggedValue, EvalError> {
        let heap = &self.evaluator.heap;

        // Special handling for primitives that don't go through the registry
        match op {
            CpsPrimitive::IsContinuation => {
                if args.len() != 1 {
                    return Err(EvalError::WrongArity {
                        expected: "1".to_string(),
                        actual: args.len(),
                    });
                }
                return Ok(TaggedValue::boolean(heap.borrow().is_continuation(args[0])));
            }
            CpsPrimitive::IsPromptTag => {
                if args.len() != 1 {
                    return Err(EvalError::WrongArity {
                        expected: "1".to_string(),
                        actual: args.len(),
                    });
                }
                return Ok(TaggedValue::boolean(heap.borrow().is_prompt_tag(args[0])));
            }
            _ => {}
        }

        // Use pre-computed static qualified name — zero allocation. None of
        // these ops calls back today; the context carries the step's stacks
        // anyway, so that one which does is not the callback that starts
        // with nothing.
        let qualified_name = op.qualified_name().unwrap();
        let ctx = super::callback::CallbackContext {
            cps: self,
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        };
        self.evaluator
            .primitive_registry
            .apply_tagged(qualified_name, &args, &ctx)
    }
}
