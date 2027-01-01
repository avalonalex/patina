//! The [`ApplyContext`] a step hands a primitive: the evaluator, plus the
//! step's own dynamic environment.
//!
//! `environment` and evaluated imports can initialize a Scheme library.
//! That body must inherit the caller's handlers, winds and prompts, including
//! when a dependency is loaded (#425). This context carries those stacks by
//! reference; a nested run clones them only when evaluation is needed.
//! Calls from outside a running step use `detached`, with empty stacks.
//! `apply_proc` and `eval_expr` remain available to embedding callers; the
//! resumable primitives hand their calls and datums to the machine itself.

use super::CpsEvaluator;
use super::application::EVAL_K;
use super::types::{
    ContEnv, HandlerChain, Outside, PromptFrame, StepResult, TrampolineGuard, TrampolineKind,
};
use crate::eval::error::EvalError;
use patina_core::{DynamicWindRecord, Environment, Library, TaggedValue};
use patina_primitives::ApplyContext;
use patina_runtime::HasDiagnostic;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

pub(crate) struct CallbackContext<'c, 'a, 's> {
    pub cps: &'c CpsEvaluator<'a>,
    pub prompt_stack: &'s [PromptFrame],
    pub dynamic_winds: &'s [DynamicWindRecord],
    pub exception_handlers: HandlerChain,
}

impl<'a> CallbackContext<'_, 'a, '_> {
    /// A library body, evaluated under the caller's handlers, winds and
    /// prompts. Only an error that actually leaves a nested run has already
    /// been offered to those handlers; import/expansion failures have not.
    pub(crate) fn eval_core(
        &self,
        expr: &patina_core::CoreExpr,
        literals: patina_core::LiteralPool,
        env: &Rc<Environment>,
    ) -> Result<TaggedValue, EvalError> {
        if let patina_core::CoreExprKind::Import { .. } = &expr.kind {
            #[expect(
                clippy::disallowed_methods,
                reason = "[may-collect][holds-nothing] its loads may collect when this body form \
                          runs outermost (#677). Holds nothing of its own: `expr` is the caller's, \
                          and `eval_import` gives the reason for what it holds across each load"
            )]
            return self.eval_import(expr, &literals, env);
        }
        let expr = super::lower_quasiquotes_for(expr, self.cps.evaluator, &literals)?;
        // Here, not in the call: no handler has been offered a refusal (#1520).
        let trampoline = TrampolineGuard::enter(TrampolineKind::Form, self.cps.evaluator)?;
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][holds-nothing] holds the lowered `expr`, not read after the \
                      call: the run roots the CPS tree it is entered with, and copies of the \
                      caller's stacks move into its first step"
        )]
        let value = super::eval_cps_with(
            trampoline,
            &expr,
            literals,
            env.clone(),
            self.cps.evaluator,
            self.prompt_stack.to_vec(),
            self.dynamic_winds.to_vec(),
            self.exception_handlers,
        );
        unhandled_is_final(value)
    }

    pub(crate) fn eval_import(
        &self,
        expr: &patina_core::CoreExpr,
        literals: &patina_core::LiteralPool,
        env: &Rc<Environment>,
    ) -> Result<TaggedValue, EvalError> {
        let patina_core::CoreExprKind::Import { import_sets } = &expr.kind else {
            unreachable!("eval_import requires an import")
        };
        // Every set is read through the pool, which roots it (#705), and
        // before any loads.
        let import_sets = import_sets
            .iter()
            .map(|&set| {
                patina_core::NoGcScope::with_cx(&self.cps.evaluator.heap, |cx| {
                    let set = literals.value(cx, set);
                    patina_frontend::LibraryDefinition::parse_import_set_tagged(set, cx)
                })
                .map_err(|e| {
                    EvalError::InvalidSyntax(format!("Invalid import set: {e}"))
                        .with_diagnostic(e.diagnostic())
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        for import_set in &import_sets {
            #[expect(
                clippy::disallowed_methods,
                reason = "[may-collect][rooted] holds the parsed import sets, which hold no value, \
                          and `env`, the caller's: the load may collect (#677)"
            )]
            self.cps
                .evaluator
                .process_import_for_eval_with(import_set, env, self)?;
        }
        Ok(TaggedValue::UNSPECIFIED)
    }

    /// `body`, a primitive's evaluation or load, which leaves the extents that it had
    /// open when it fails, as a callback does ([`CpsEvaluator::leave_what_failed`]).
    /// The forms of a library's body have passed them on to here.
    ///
    /// The run that leaves them is around `body`, so a thunk that jumps back into one of
    /// those forms is followed there ([`TrampolineGuard::resumes`]).
    fn leaving<T>(&self, body: impl FnOnce() -> Result<T, EvalError>) -> Result<T, EvalError> {
        if !super::types::on_a_trampoline() {
            // No primitive asked for it, and each of its runs is the outermost.
            return body();
        }
        self.goes_on();
        let trampoline = TrampolineGuard::enter(TrampolineKind::Callback, self.cps.evaluator)?;
        match catch_unwind(AssertUnwindSafe(body)) {
            Ok(Ok(value)) => Ok(value),
            failed => (self.cps).leave_what_failed(failed, None, &trampoline, self.outside()),
        }
    }

    /// The primitive calls back, so it may have kept to itself how an earlier call
    /// failed, and nothing noted of that is still on its way out.
    fn goes_on(&self) {
        self.cps.declined_in_callback(false);
        self.cps.evaluator.abandoned_winds.take();
        self.cps.evaluator.panic_noted.set(false);
    }

    /// What is open around a run that is made in this context.
    fn outside(&self) -> Outside<'_> {
        Outside {
            prompts: self.prompt_stack,
            winds: self.dynamic_winds,
            handlers: self.exception_handlers,
        }
    }

    /// The context for a call from outside any step: nothing to inherit.
    pub(crate) fn detached(cps: &'a CpsEvaluator<'a>) -> CallbackContext<'a, 'a, 'static> {
        CallbackContext {
            cps,
            prompt_stack: &[],
            dynamic_winds: &[],
            exception_handlers: HandlerChain::EMPTY,
        }
    }
}

/// A step makes a context for whatever it runs that is not its own: a primitive,
/// an expansion, a load. So a panic of a host's primitive unwinds through one, and
/// here the extents open at the call are noted for the run to leave
/// ([`CpsEvaluator::leave_what_failed`], #1459). They are the step's Rust locals,
/// which the panic drops. The innermost notes them, where a library's form passes a
/// panic on, and a callback's run does where a jump had left some of them.
///
/// A context that no panic drops says that the one noted went no further: a primitive
/// caught it.
impl Drop for CallbackContext<'_, '_, '_> {
    fn drop(&mut self) {
        let evaluator = self.cps.evaluator;
        let panicking = std::thread::panicking();
        if !evaluator.panic_noted.replace(panicking) && panicking {
            (evaluator.abandoned_winds).replace(Some(self.dynamic_winds.to_vec()));
        }
    }
}

/// A catchable error leaving the nested run was offered to every handler the
/// run inherited — the calling step's own — and declined by all of them.
/// Marking it is what stops the call site from routing it through the same
/// handlers a second time (`types::mark_unhandled_in_callback`).
fn unhandled_is_final(result: Result<TaggedValue, EvalError>) -> Result<TaggedValue, EvalError> {
    // A detached load has no primitive caller to consume the flag. Leaving
    // one set would make a later, unrelated call bypass its own handlers.
    if super::types::on_a_trampoline() && result.as_ref().is_err_and(|e| e.is_catchable()) {
        super::types::mark_unhandled_in_callback();
    }
    result
}

impl ApplyContext for CallbackContext<'_, '_, '_> {
    /// The evaluator's own: a step's call, inside the step (#706).
    fn call_cx(
        &self,
        handler: patina_primitives::CxHandler,
        args: &[TaggedValue],
    ) -> Result<TaggedValue, EvalError> {
        self.cps.evaluator.call_cx_in_step(handler, args)
    }

    /// A higher-order primitive's call back (#706): this context's
    /// [`Self::apply_proc`], with its value branded in the primitive's
    /// context.
    fn apply_in<'gc>(
        &self,
        _cx: &mut patina_core::Cx<'gc>,
        proc: patina_core::Value<'gc>,
        args: &[patina_core::Value<'gc>],
    ) -> Result<patina_core::Value<'gc>, EvalError> {
        let args = patina_core::Value::tagged_slice(args).to_vec();
        #[expect(
            clippy::disallowed_methods,
            reason = "[cx][no-driver] the call back `apply_in` is for: what the primitive holds \
                      across it are values of its `Cx`, and the call runs on a `Callback` \
                      trampoline, which takes no driver and opens a `NoGcScope` (`run_steps`), as \
                      `apply_proc`'s own reason says; each of its callers gives what it holds \
                      across it, at its call"
        )]
        let result = self.apply_proc(proc.tagged(), args)?;
        // SAFETY: the call ran on a nested trampoline, which cannot collect,
        // and the word it answered stays live until the primitive's context,
        // whose brand `'gc` is, closes.
        Ok(unsafe { patina_core::Value::from_tagged(result) })
    }

    /// The evaluator's own: a step's resumable primitive, inside the step
    /// (#706).
    fn step_cx(
        &self,
        args: &[TaggedValue],
        step: patina_primitives::StepFn<'_>,
    ) -> Result<patina_primitives::TaggedStep, EvalError> {
        self.cps.evaluator.step_cx_in_step(args, step)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "[holds-nothing][no-driver] holds nothing: `proc`, `args` and copies of the \
                  step's stacks move into the run. The step that dispatched the primitive holds \
                  its own stacks in Rust (docs/GC_DESIGN.md §5.1), safe because this run is a \
                  `Callback` trampoline, which takes no driver and opens a `NoGcScope` \
                  (`run_steps`); the tree-walker keeps every nested trampoline deferred \
                  (PRD/GC_PRD.md §11.3)"
    )]
    fn apply_proc(
        &self,
        proc: TaggedValue,
        args: Vec<TaggedValue>,
    ) -> Result<TaggedValue, EvalError> {
        // As in `leaving`: the run leaves the extents itself.
        self.goes_on();
        let trampoline = TrampolineGuard::enter(TrampolineKind::Callback, self.cps.evaluator)?;
        unhandled_is_final(self.cps.apply_from_direct_with(
            trampoline,
            proc,
            args,
            self.outside(),
            self.exception_handlers,
        ))
    }

    fn eval_expr(
        &self,
        expr: TaggedValue,
        env: &Rc<Environment>,
    ) -> Result<TaggedValue, EvalError> {
        // One after the other, as on the VM: what the expansion loads, and the run.
        let evaluator = self.cps.evaluator;
        #[expect(
            clippy::disallowed_methods,
            reason = "[holds-nothing][cx] holds nothing of its own: the datum moves into the \
                      expansion, whose imports load beneath the context the expansion runs in"
        )]
        let (core_expr, literals) = self.leaving(|| expand_for_eval(evaluator, expr, env, self))?;

        if let patina_core::CoreExprKind::Import { .. } = &core_expr.kind {
            #[expect(
                clippy::disallowed_methods,
                reason = "[holds-nothing][no-driver] holds the expanded datum, not read after the \
                          call, and its literals' pool, which roots itself; its loads run as \
                          `load_scheme_library`'s below do"
            )]
            return self.eval_import(&core_expr, &literals, env);
        }

        // On a run of its own that ends as `apply_proc`'s does: the primitive
        // waits for the value in Rust.
        let tree = patina_ir::CpsTransformer::new(&literals).transform(&core_expr, &EVAL_K.into());
        let trampoline = TrampolineGuard::enter(TrampolineKind::Callback, self.cps.evaluator)?;
        let initial = StepResult::Continue {
            expr: Rc::new(tree),
            env: Rc::clone(env),
            param: None,
            cont_env: ContEnv::new().insert(EVAL_K.into(), trampoline.return_to_rust()),
            prompt_stack: self.prompt_stack.to_vec(),
            dynamic_winds: self.dynamic_winds.to_vec(),
            exception_handlers: self.exception_handlers,
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "[holds-nothing][no-driver] holds the expanded datum, not read after the \
                      call, and its literals' pool, which roots itself: the tree and copies of the \
                      step's stacks move into the run, a `Callback` trampoline as `apply_proc`'s \
                      is, which takes no driver and opens a `NoGcScope` (`run_steps`)"
        )]
        let value = (self.cps).run_trampoline(initial, None, trampoline, self.outside());
        drop(literals);
        unhandled_is_final(value)
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "[holds-nothing][cx][no-driver] holds nothing: the library comes back by value. A \
                  primitive that called back holds its values across the load, beneath its `Cx`, \
                  in a step of a running trampoline: one that holds the driver, so the load's \
                  `Form` trampolines take none and each opens a `NoGcScope` (`run_steps`, #677), \
                  or one under a `NoGcScope` of its own, which keeps the depth above 0 through the \
                  load. A collection needs the driver and depth 0, and the tree-walker keeps every \
                  nested trampoline deferred (PRD/GC_PRD.md §11.3)"
    )]
    fn load_scheme_library(
        &self,
        _cx: &mut patina_core::Cx<'_>,
        name: &[String],
    ) -> Result<Rc<Library>, EvalError> {
        self.leaving(|| {
            (self.cps.evaluator)
                .load_library_with(name, self)
                .map_err(patina_runtime::LibraryError::into_eval_error)
        })
    }

    fn interaction_environment(&self) -> Rc<Environment> {
        self.cps.evaluator.interaction_environment()
    }
}

/// Expand the datum `expr` in `env` and lower its quasiquotes, as `eval`
/// does before running it — on a run of its own ([`CallbackContext`]'s
/// `eval_expr`) or on the running trampoline (a resumable primitive's
/// `Step::Eval`, #477).
///
/// Bad syntax handed to `eval` is the caller's error, raised while the
/// program runs — catchable, like the VM's path. Lowered here rather than
/// inside the run: below `unhandled_is_final` a catchable error is
/// marked as having escaped a callback, and a `guard` around `eval` stops
/// seeing it. A malformed template is refused by the desugar now (#445), so
/// all that can fail in the lowering is a constructor missing from the
/// registry.
pub(super) fn expand_for_eval(
    evaluator: &crate::eval::Evaluator,
    expr: TaggedValue,
    env: &Rc<Environment>,
    context: &CallbackContext<'_, '_, '_>,
) -> Result<(patina_core::CoreExpr, patina_core::LiteralPool), EvalError> {
    let desugarer = patina_frontend::Desugarer::with_env(env.clone()).with_fs(evaluator.fs.clone());
    // The datum's literals, answered with the tree for the caller to keep
    // until the run holding its CPS tree roots it: to the run's end on a run
    // of its own (`eval_expr`), and retired to the evaluator for a
    // `Step::Eval` (`eval_step`; #705, #869).
    let literals = patina_core::LiteralPool::new(&evaluator.heap.borrow());
    #[expect(
        clippy::disallowed_methods,
        reason = "[cx] the import callback loads libraries during the expansion, which holds the \
                  datum and the partial expansion: values of the context the expansion runs in \
                  (`NoGcScope::cross`), beneath which nothing collects"
    )]
    let core_expr = patina_core::NoGcScope::cross(&evaluator.heap, [expr], |cx, [form]| {
        desugarer.desugar_with_imports(
            form,
            cx,
            &literals,
            |set, env| evaluator.process_import_for_eval_with(set, env, context),
            |e| {
                EvalError::InvalidSyntax(format!("eval: desugar error: {e}"))
                    .with_diagnostic(e.diagnostic())
                    .at_opt(e.source_location().cloned())
            },
        )
    })?;
    let lowered = super::lower_quasiquotes_for(&core_expr, evaluator, &literals)?;
    Ok((lowered, literals))
}
