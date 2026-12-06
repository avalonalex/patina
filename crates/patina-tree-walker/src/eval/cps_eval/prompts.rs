//! The prompt API on the tree-walker: `call-with-continuation-prompt`,
//! `abort-current-continuation`, `call-with-composable-continuation`, and
//! invoking the composable continuation it captures. Issue #169; the
//! handler protocol is Racket's and SRFI 226's since #1029.
//!
//! # A prompt is a boundary in the continuation
//!
//! The VM's continuation is a stack, so its prompt is a depth in three stacks
//! and its delimited continuation a copied slice that has to be relocated on
//! invoke (`docs/VM_RUNTIME.md` §5.5). Here the continuation is a value, and
//! the prompt is a value in it: the prompt body runs with
//! [`ContValue::PromptBoundary`] as its continuation, and the caller's
//! continuation waits in a [`PromptFrame`] on the prompt stack. Everything
//! else follows from that one choice:
//!
//! - **Normal return.** The body's value reaches the boundary, which pops the
//!   frame and delivers to the caller. Winds and handlers installed inside
//!   the body have already popped themselves through their own cleanup
//!   continuations, so there is no depth sweep and nothing to get wrong.
//! - **Capture.** The delimited continuation is the capturing call's own
//!   continuation chain — it ends at the boundary — plus the winds, handlers
//!   and prompts *above* the frame (`call-with-composable-continuation`).
//! - **Abort.** The abort *jumps* to a landing whose stacks are cut back to
//!   the frame and whose `resume` calls the handler with the abort's values:
//!   the jump's travel runs every after-thunk between here and the prompt
//!   under its own record's handler stack, which is what the VM arrived at in
//!   #165 and what A1 in §5.6 measures.
//! - **Composable invoke.** Re-enter the captured extents outermost first —
//!   each `before` thunk a step under the *invoke site's* handler stack
//!   (`tests/scheme/control/prompts.scm` pins why not the record's) — then push a frame with
//!   the invoke site's continuation in it, append the captured prompts and
//!   handlers, and deliver the value into the chain. When the chain reaches
//!   its boundary it pops that frame and returns to the invoker. The frame
//!   carries no tag: a delimited continuation does not include its prompt,
//!   so an abort inside the resumed computation finds the invoke site's
//!   enclosing prompt or none (Racket, Guile and the VM agree).
//!
//! The one invariant all of this rests on is that **the prompt stack and the
//! continuation move together**: a full invoke restores its snapshot, an
//! abort cuts back to below its prompt, an invoke pushes, a boundary pops.
//! That is why `CpsContinuation` now carries `prompt_stack` — it always
//! should have (§5.6, row one) — and why the escape arrival in `mod.rs`
//! restores it instead of emptying it.
//!
//! # Where the VM's lessons land here
//!
//! Every one of the VM's prompt defects (#160–#167) was about one of five
//! pieces of dynamic state being carried by some transfers and not others.
//! The table in §5.6 lists them; on this backend the rows read:
//!
//! - a capture saves all three stacks, an arrival restores all three;
//! - an abort's landing carries each stack cut to the frame's recorded depth
//!   — recorded, because a `with-exception-handler` in tail position of the
//!   body and one whose thunk tail-called the prompt are the same depth by
//!   any other measure (§5.6's last paragraph);
//! - a composable continuation's carried prompts store depths relative to
//!   the region's base and the invoke adds the site's lengths back (#164);
//! - `raise` still touches nothing but the handler stack.
//!
//! # What is shared with `call/cc`
//!
//! A nested trampoline — the one a Rust primitive's callback runs on — used
//! to start every stack empty, so an abort from inside such a callback to a
//! prompt outside it reported no matching prompt; winds and handlers had the
//! same gap (the "primitive's callback" entry in the triage doc, closed
//! 2026-09-10). The callback now runs under the caller's stacks
//! (`callback.rs`), and a `PromptFrame` records the trampoline it was pushed
//! in, so an abort's landing belongs to the prompt's trampoline and unwinds
//! through the primitive to reach it — the same escape a full continuation
//! takes.

use super::CpsEvaluator;
use super::continuation::continuation_cont_value;
use super::types::{
    ContEnv, ContValue, ExceptionHandler, PromptFrame, StepResult, current_trampoline,
};
use crate::eval::error::EvalError;
use patina_core::tagged_value::TaggedValue;
use patina_core::{CpsContinuation, DynamicWindRecord, ExceptionKind, next_prompt_id};
use std::rc::Rc;

impl<'a> CpsEvaluator<'a> {
    /// `(call-with-continuation-prompt body [tag [handler] arg ...])`
    ///
    /// Push a frame and run `body` with the boundary as its continuation.
    /// The same defaults as the VM: the heap's default tag when none is
    /// given, which `(default-continuation-prompt-tag)` answers (#957), as
    /// Racket's does — and `#f` for a missing handler, the default handler,
    /// which an abort to the prompt calls instead (#1029). Any
    /// further arguments are passed to `body`, as Racket's are; until the
    /// review of #175 this backend rejected them and the VM dropped them.
    pub(super) fn apply_call_with_prompt(
        &self,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        mut prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        if args.is_empty() {
            return self.maybe_route_error_through_cps(
                EvalError::WrongArity {
                    expected: "at least 1".to_string(),
                    actual: 0,
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }
        let body = args[0];
        let handler = args.get(2).copied().unwrap_or(TaggedValue::FALSE);

        // Decide inside the borrow, route outside it:
        // `maybe_route_error_through_cps` allocates the exception object, so
        // it takes `borrow_mut()` and would panic against a live `borrow()`.
        let heap = &self.evaluator.heap;
        let checked: Result<Option<TaggedValue>, &'static str> = {
            let heap_ref = heap.borrow();
            if !heap_ref.is_callable(body) {
                Err("call-with-continuation-prompt: first argument must be a procedure")
            } else {
                match args.get(1) {
                    Some(&tag) if heap_ref.is_prompt_tag(tag) => Ok(Some(tag)),
                    Some(_) => {
                        Err("call-with-continuation-prompt: second argument must be a prompt tag")
                    }
                    None => Ok(None),
                }
            }
        };
        let tag = match checked {
            Ok(Some(tag)) => tag,
            // No tag: the heap's default tag, which
            // `(default-continuation-prompt-tag)` answers too (#957). Made
            // once the borrow above has ended.
            Ok(None) => heap.borrow_mut().default_prompt_tag(),
            Err(message) => {
                return self.maybe_route_error_through_cps(
                    EvalError::TypeError(message.to_string()),
                    cont,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                );
            }
        };

        let id = next_prompt_id();
        prompt_stack.push(PromptFrame {
            id,
            tag: Some(tag),
            handler,
            cont,
            wind_depth: dynamic_winds.len(),
            handler_depth: exception_handlers.len(),
            trampoline: current_trampoline(),
        });
        Ok(StepResult::ApplyProc {
            proc: body,
            args: args.get(3..).unwrap_or(&[]).to_vec(),
            cont: ContValue::PromptBoundary { id },
            env: self.evaluator.global_env.clone(),
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        })
    }

    /// `(abort-current-continuation tag value ...)`
    ///
    /// Jump to the prompt: the travel leaves every extent between here and
    /// it, and the arrival calls the handler with the values under the
    /// prompt's own dynamic environment, in tail position (#1029). Nothing is
    /// captured: a handler that wants the continuation is handed it by an
    /// abort made inside `call-with-composable-continuation`, as Racket's and
    /// SRFI 226's are. Never returns normally to this step's caller — the
    /// result is the travel's first thunk step, or the parked escape.
    pub(super) fn apply_abort_current_continuation(
        &self,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        if args.is_empty() {
            return self.maybe_route_error_through_cps(
                EvalError::WrongArity {
                    expected: "at least 1".to_string(),
                    actual: 0,
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }
        let heap = &self.evaluator.heap;
        let tag = args[0];
        let is_tag = heap.borrow().is_prompt_tag(tag);
        if !is_tag {
            return self.maybe_route_error_through_cps(
                EvalError::TypeError(
                    "abort-current-continuation: first argument must be a prompt tag".to_string(),
                ),
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }
        // The values travel as the jump's value: the one value itself, the
        // common case, which makes no list; otherwise a list of them.
        let (value, one) = match &args[1..] {
            [one] => (*one, true),
            values => {
                let list = heap.borrow_mut().list_from_iter(values.iter().copied());
                (list, false)
            }
        };

        // The innermost prompt carrying `tag`, by its word. An invoke's frame
        // carries none and so is passed over, as it should be.
        let matching = |frame: &PromptFrame| frame.tag == Some(tag);
        let Some(idx) = prompt_stack.iter().rposition(matching) else {
            return self.maybe_route_error_through_cps(
                EvalError::SchemeException {
                    kind: ExceptionKind::Error,
                    message: "abort-current-continuation: no matching prompt tag for abort"
                        .to_string(),
                    irritants_display: String::new(),
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        };
        let frame = prompt_stack[idx].clone();

        // Clamp rather than slice, as the VM does: a `raise` pops the handler
        // entry it is running *before* calling it, so a handler that aborts to
        // a prompt established under itself arrives with a shorter stack than
        // the prompt recorded.
        let wind_depth = frame.wind_depth.min(dynamic_winds.len());
        let handler_depth = frame.handler_depth.min(exception_handlers.len());

        // The landing: the machine as it will be once the abort has arrived —
        // every stack cut back to the prompt — with the handler call as what
        // it resumes into. Travelling there is what runs the after-thunks of
        // every extent being left, each in its own `dynamic-wind` call's
        // environment (`wind.rs`); `prompt_stack` goes along uncut so that a
        // thunk on the way can itself abort. The landing belongs to the
        // trampoline the prompt was pushed in, not to this one: an abort from
        // inside a primitive's callback to a prompt outside it has to unwind
        // through the primitive, and that is what the jump's arrival decides
        // from this id.
        let landing = self.capture(
            &ContValue::AbortLanding {
                handler: frame.handler,
                tag,
                one,
                cont: Box::new(frame.cont),
            },
            &cont_env,
            None,
            frame.trampoline,
            false,
            &dynamic_winds[..wind_depth],
            &exception_handlers[..handler_depth],
            &prompt_stack[..idx],
        );
        self.jump_to_continuation(value, landing, cont_env, prompt_stack, dynamic_winds)
    }

    /// `(call-with-composable-continuation proc [tag])`, Racket's and SRFI
    /// 226's (#1029): the delimited continuation to the innermost prompt
    /// carrying `tag` (the default tag when none is given), handed to `proc`
    /// in this call's own continuation. Nothing is left: the body goes on.
    pub(super) fn apply_call_with_composable_continuation(
        &self,
        args: Vec<TaggedValue>,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        if args.is_empty() || args.len() > 2 {
            return self.maybe_route_error_through_cps(
                EvalError::WrongArity {
                    expected: "1 to 2".to_string(),
                    actual: args.len(),
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }
        let heap = &self.evaluator.heap;
        let tag = match args.get(1) {
            Some(&tag) => tag,
            None => heap.borrow_mut().default_prompt_tag(),
        };
        let is_tag = heap.borrow().is_prompt_tag(tag);
        if !is_tag {
            return self.maybe_route_error_through_cps(
                EvalError::TypeError(
                    "call-with-composable-continuation: second argument must be a prompt tag"
                        .to_string(),
                ),
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }
        let Some(idx) = prompt_stack
            .iter()
            .rposition(|frame| frame.tag == Some(tag))
        else {
            return self.maybe_route_error_through_cps(
                EvalError::SchemeException {
                    kind: ExceptionKind::Error,
                    message: "call-with-composable-continuation: no matching prompt tag"
                        .to_string(),
                    irritants_display: String::new(),
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        };
        let captured = self.capture_delimited(
            idx,
            &cont,
            &cont_env,
            &prompt_stack,
            &dynamic_winds,
            &exception_handlers,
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

    /// The delimited continuation from `cont` to the prompt at `idx`: the
    /// whole of `call-with-composable-continuation` (#1029), and until then
    /// the capture every abort made before it travelled. Nothing is left or
    /// cut.
    fn capture_delimited(
        &self,
        idx: usize,
        cont: &ContValue,
        cont_env: &ContEnv,
        prompt_stack: &[PromptFrame],
        dynamic_winds: &[DynamicWindRecord],
        exception_handlers: &[ExceptionHandler],
    ) -> TaggedValue {
        let frame = &prompt_stack[idx];
        // Clamped, as the abort's are (see there).
        let wind_depth = frame.wind_depth.min(dynamic_winds.len());
        let handler_depth = frame.handler_depth.min(exception_handlers.len());
        // The delimited continuation: this call's own continuation, which
        // ends at the frame's boundary, with the dynamic state above the
        // frame. The carried prompts' depths become relative to that base, so
        // that an invoke can put them on stacks of any length.
        let inner_prompts: Vec<PromptFrame> = prompt_stack[idx + 1..]
            .iter()
            .map(|inner| PromptFrame {
                wind_depth: inner.wind_depth.saturating_sub(wind_depth),
                handler_depth: inner.handler_depth.saturating_sub(handler_depth),
                ..inner.clone()
            })
            .collect();
        // A prompt in another trampoline means the region between here and
        // it crosses a primitive's callback, and the chain cannot reach the
        // boundary (`CpsContinuation::crosses_callback`).
        let delimited = self.capture(
            cont,
            cont_env,
            Some(frame.id),
            current_trampoline(),
            frame.trampoline != current_trampoline(),
            &dynamic_winds[wind_depth..],
            &exception_handlers[handler_depth..],
            &inner_prompts,
        );
        self.evaluator
            .heap
            .borrow_mut()
            .alloc_continuation(delimited)
    }

    /// `(k value)` for a composable continuation `k`.
    ///
    /// Not a jump. The captured computation is appended to the invoke site's
    /// — its extents re-entered, its prompts and handlers stacked on top of
    /// the site's — and returns to `cont` when it reaches its boundary. Every
    /// re-entered extent has a `before` thunk to run first, one step each,
    /// through [`ContValue::ComposableInvokeStep`].
    #[allow(clippy::too_many_arguments)]
    pub(super) fn invoke_composable(
        &self,
        target: Rc<CpsContinuation>,
        value: TaggedValue,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        if target.crosses_callback {
            return self.maybe_route_error_through_cps(
                EvalError::SchemeException {
                    kind: ExceptionKind::Error,
                    message: "cannot resume a delimited continuation captured across a \
                              primitive's callback: the tree-walker runs a callback on a \
                              nested trampoline, and the region between the abort and its \
                              prompt includes the primitive's own return"
                        .to_string(),
                    irritants_display: String::new(),
                },
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            );
        }
        self.resume_composable(
            target,
            value,
            0,
            cont,
            cont_env,
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        )
    }

    /// Continue a composable invoke from the captured extent at `index`: run
    /// its `before` thunk if there is one, else every extent is entered and
    /// the chain itself is resumed with `value`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resume_composable(
        &self,
        target: Rc<CpsContinuation>,
        value: TaggedValue,
        index: usize,
        cont: ContValue,
        cont_env: ContEnv,
        mut prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        mut exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        if let Some(record) = target.dynamic_winds.get(index) {
            // Under the invoke site's handler stack — `exception_handlers` as
            // it stands — and not the record's own, which is the difference
            // between this and a jump's `push_wind_step`: a jump's target
            // replaces the machine, so the record's stack is the only
            // candidate; this one extends it, so the site's stack is a prefix
            // of the right answer, and installing the record's would lose the
            // site's handlers and resurrect capture-site ones whose extent is
            // over.
            let before = record.before;
            return Ok(StepResult::ApplyProc {
                proc: before,
                args: vec![],
                cont: ContValue::ComposableInvokeStep {
                    target,
                    value,
                    index,
                    cont: Box::new(cont),
                },
                env: self.evaluator.global_env.clone(),
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            });
        }

        // Every extent is entered: the captured records now sit on top of the
        // invoke site's, and that base is what the carried prompts' relative
        // depths are added to.
        let boundary = target
            .boundary
            .expect("resume_composable is only reached for a composable continuation");
        let wind_base = dynamic_winds
            .len()
            .saturating_sub(target.dynamic_winds.len());
        let handler_base = exception_handlers.len();
        prompt_stack.push(PromptFrame {
            id: boundary,
            tag: None,
            handler: TaggedValue::FALSE,
            cont,
            wind_depth: wind_base,
            handler_depth: handler_base,
            trampoline: current_trampoline(),
        });
        // Relocated in trampoline as well as in depth: the frames are live
        // on *this* run's stack now, so an abort to one of them is a jump
        // here, whatever run captured them.
        prompt_stack.extend(target.prompt_stack.iter().map(|inner| PromptFrame {
            wind_depth: inner.wind_depth + wind_base,
            handler_depth: inner.handler_depth + handler_base,
            trampoline: current_trampoline(),
            ..inner.clone()
        }));
        exception_handlers.extend(target.exception_handlers.iter().cloned());

        Ok(StepResult::InvokeContinuation {
            cont: continuation_cont_value(&target),
            value,
            env: target.env.clone(),
            cont_env: target.captured_cont_env.clone(),
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        })
    }
}
