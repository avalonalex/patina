//! CPS Evaluator - Evaluates CPS (Continuation-Passing Style) expressions
//!
//! This module implements evaluation of CpsExpr, which is the IR used for
//! implementing first-class continuations (call/cc). Delimited continuations
//! — the prompt API — are not IR forms but apply-time control primitives
//! over the same machine; see `prompts.rs`.
//!
//! # Architecture
//!
//! ```text
//! CoreExpr → [CPS Transform] → CpsExpr → [THIS MODULE] → Value
//! ```
//!
//! The CPS evaluator handles the following expression forms:
//!
//! **Trivial expressions** (evaluate immediately):
//! - `Literal` - Self-evaluating values
//! - `Var` - Variable references
//! - `ContRef` - Continuation variable references
//! - `Lambda` - CPS lambda (takes continuation parameter)
//!
//! **Serious expressions** (use continuations):
//! - `LetVal` - Bind trivial value and continue
//! - `LetCont` - Define local continuation
//! - `App` - Application with explicit continuation
//! - `Continue` - Invoke continuation with value
//! - `If` - Conditional
//! - `Set` - Mutation
//! - `Define` - Definition
//!
//! **Other forms**:
//! - `PrimOp` - Primitive operations
//! - `Halt` - Program termination
//!
//! There is no control-operator form: `call/cc`, `dynamic-wind` and the
//! prompt API are primitives claimed when they are applied (`application.rs`).
//!
//! # Continuation Representation
//!
//! Continuations are represented as `Value::Continuation(CpsContinuation)` which
//! stores the continuation body, parameter name, captured environment, and
//! dynamic-wind state.
//!
//! # Trampoline Architecture
//!
//! The evaluator uses a fully-trampolined design to avoid Rust stack overflow:
//! - All evaluation returns a `StepResult` enum indicating either a final value
//!   or the next expression to evaluate
//! - A single loop in `eval()` processes steps iteratively
//! - No recursive Rust calls during normal CPS evaluation
//!
//! # Module Organization
//!
//! - `mod.rs` - CpsEvaluator struct, entry points, trampoline loop
//! - `types.rs` - ContEnv, ContValue, StepResult, PromptFrame, HandlerChain
//! - `environment.rs` - Variable lookup, closure creation
//! - `step.rs` - eval_one_step (main dispatch)
//! - `application.rs` - apply_cps_step (procedure application)
//! - `continuation.rs` - Continuation capture/restore, reification
//! - `wind.rs` - Dynamic-wind handling, promise forcing
//! - `prompts.rs` - The prompt API: prompts, aborts, composable continuations
//! - `exceptions.rs` - Exception routing through CPS handlers
//! - `quasiquote.rs` - Quasiquote template evaluation

mod application;
mod callback;
mod continuation;
pub(crate) use callback::CallbackContext;
mod environment;
mod exceptions;
mod gc_roots;
mod prompts;
mod step;
mod types;
mod wind;

use crate::eval::error::EvalError;
use patina_core::Environment;
use patina_core::TaggedValue;
use patina_core::cps_expr::CpsExpr;
use patina_core::{AssertNoGcCount, AtCall, GcController, GcDriver, NoGcScope};
use patina_runtime::HasDiagnostic;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::rc::Rc;
use tracing::debug;

use types::{ContEnv, StepResult};

/// CPS Evaluator state
///
/// Manages the evaluation of CpsExpr with support for:
/// - Continuation environment (mapping ContVar to ContValue)
/// - Prompt stack for delimited continuations
/// - Dynamic-wind state
pub struct CpsEvaluator<'a> {
    /// The tree-walker evaluator for primitive operations
    evaluator: &'a super::Evaluator,
}

impl<'a> CpsEvaluator<'a> {
    /// Create a new CPS evaluator
    pub fn new(evaluator: &'a super::Evaluator) -> Self {
        Self { evaluator }
    }

    // apply_from_direct is defined in wind.rs

    /// GC safe point: the tree-walker's root set, handed to the shared driver.
    ///
    /// Called at the top of the trampoline loop that holds the carrier's
    /// driver, where the entire live machine state is reachable from `step` +
    /// `expr` and no heap borrow is outstanding (`docs/GC_DESIGN.md` §7). The
    /// protocol itself lives in `GcController::safe_point`; this supplies
    /// only the roots. Answers whether a collection ran.
    #[inline]
    fn maybe_collect(
        &self,
        driver: &mut GcDriver,
        step: &StepResult,
        expr: Option<&CpsExpr>,
    ) -> bool {
        let evaluator = self.evaluator;
        let collected = GcController::safe_point(&evaluator.gc, driver, |collect| {
            // A `Step::Eval`'s retired pool has done its work: its step was
            // taken by its trampoline before anything else ran, this loop,
            // whose state this collection roots through `step`, or a nested
            // one, which has returned (#869). Released before the collection
            // marks, so that it keeps nothing the run has done with.
            evaluator.release_retired_pool();
            // The machine's own state, lent to the collection; the library
            // registry is registered with the heap, which waits while a
            // load holds it (#682).
            let step_roots = gc_roots::StepRoots { step, expr };
            collect(&[evaluator, &step_roots]);
        });
        if collected {
            // Nothing of the machine's own to do after a collection here:
            // its pause is complete (#648). The safe point has drained it
            // already, and the drain's drops of dead captures' payloads may
            // have given external bytes back since the sweep, which the
            // finish reads into L (#987). Classification keeps a dead
            // capture's own bytes out of L, as ruling 6 (iv) on #782 asks:
            // they are its object's, which marking counts only while the
            // object lives. What a payload holds transitively is not: a
            // namespace whose last holder was a dead capture gives its
            // charge back only in the drain, so the drain must come before
            // this finish, or L would count it live and push the next
            // collection out (#836's growth).
            GcController::finish_collection(
                &evaluator.gc,
                &evaluator.heap,
                std::time::Duration::ZERO,
            );
        }
        collected
    }

    /// Raise what a poll found in `step`'s dynamic environment, a posted
    /// interrupt (#701) or a full heap (5e.9, #1057): the step is abandoned
    /// and the innermost handler called with the condition, non-continuably,
    /// as for an error the step met. With no handler, or at the outermost
    /// run's `Done`, whose handlers have gone, the error leaves the run.
    #[cold]
    fn raise_at_poll(&self, error: EvalError, step: StepResult) -> Result<StepResult, EvalError> {
        self.evaluator.heap.borrow().call_given_up();
        match step {
            StepResult::Done(_) => Err(error),
            StepResult::Continue {
                expr,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
                ..
            } => self.maybe_route_error_through_cps(
                error.at_opt(expr.source.clone()),
                types::ContValue::Halt,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            ),
            StepResult::InvokeContinuation {
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
                ..
            }
            | StepResult::ApplyProc {
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
                ..
            }
            | StepResult::CollectAtCall {
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
                ..
            }
            | StepResult::LoadAtCall {
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
                ..
            } => self.maybe_route_error_through_cps(
                error,
                cont,
                cont_env,
                prompt_stack,
                dynamic_winds,
                exception_handlers,
            ),
        }
    }

    /// Point B (#677): the safe point outside any trampoline, where a
    /// library's load ends at the top level. The same root set as
    /// [`Self::maybe_collect`]'s, less a step, since none is running. It
    /// takes the carrier's driver, so it collects only where no trampoline
    /// holds it and no `NoGcScope` is open (#702), and does nothing anywhere
    /// else.
    pub(crate) fn collect_if_pending(&self) {
        let evaluator = self.evaluator;
        let heap = &evaluator.heap;
        // A poll, which stress counts as one (5e.4, #1057).
        GcController::count_poll_outside(heap);
        if !evaluator.mutator.gc_posted() || evaluator.mutator.no_gc_depth() != 0 {
            return;
        }
        let Some(mut driver) = GcDriver::acquire(heap) else {
            return;
        };
        AssertNoGcCount::of(heap).assert_none_open();
        let collected =
            GcController::safe_point(&evaluator.gc, &mut driver, |collect| collect(&[evaluator]));
        if collected {
            GcController::finish_collection(&evaluator.gc, heap, std::time::Duration::ZERO);
        }
    }

    /// The collection a library read that ran out of file descriptors asks
    /// for, before the loader parses again (#783): the same root set as
    /// [`Self::collect_if_pending`]'s, where the load may collect, with the
    /// carrier's driver, no trampoline running and no `NoGcScope` open, but
    /// whether or not one is pending and in every mode, as an open's is
    /// (`GcController::collect_at_call`). A load a running trampoline asks
    /// for finds the driver held, and posts the collection and counts it
    /// (`deferred-collections`), as a load beneath a `NoGcScope` does.
    /// Returns whether a collection ran.
    pub(crate) fn collect_for_loader(&self) -> bool {
        let evaluator = self.evaluator;
        let heap = &evaluator.heap;
        let at = AtCall::Asked(patina_core::CollectKind::Major);
        let Some(mut driver) = GcDriver::acquire(heap) else {
            GcController::post_at_call(heap, at);
            return false;
        };
        self.collect_outside(&mut driver, at)
    }

    /// The idle collection of a wait that begins outside any trampoline, the
    /// REPL's at its prompt (5e.6, #1057): run if one is due
    /// (`heap/idle.rs`), with the carrier's driver. A trampoline in progress
    /// holds the driver, and nothing collects or is posted then. Returns
    /// whether a collection ran.
    pub(crate) fn collect_idle(&self) -> bool {
        GcDriver::acquire(&self.evaluator.heap)
            .is_some_and(|mut driver| self.collect_outside(&mut driver, AtCall::Idle))
    }

    /// A collection with no trampoline running: the evaluator is the root
    /// set. Returns whether it ran.
    fn collect_outside(&self, driver: &mut GcDriver, at: AtCall) -> bool {
        let evaluator = self.evaluator;
        let collected = GcController::collect_at_call(&evaluator.gc, driver, at, |collect| {
            collect(&[evaluator])
        });
        if collected {
            GcController::finish_collection(
                &evaluator.gc,
                &evaluator.heap,
                std::time::Duration::ZERO,
            );
        }
        collected
    }

    /// A collection a resumable primitive asked for at its call
    /// (`StepResult::CollectAtCall`, #639): the same root set as
    /// [`Self::maybe_collect`]'s, with `step` — the suspended call, its
    /// primitive's `ResumePrimitive` continuation and the step's stacks —
    /// as the whole machine, handed with the trampoline's driver to
    /// `GcController::collect_at_call`. It collects only on the trampoline
    /// that holds the carrier's driver, at depth 0, and otherwise posts the
    /// collection for that trampoline's next safe point and counts it: a
    /// nested trampoline has no driver (#702). The idle collection of a read
    /// that is about to wait runs here too, and is not posted. Returns
    /// whether a collection ran.
    fn collect_at_call(
        &self,
        driver: Option<&mut GcDriver>,
        at: AtCall,
        step: &StepResult,
        expr: Option<&CpsExpr>,
    ) -> bool {
        let evaluator = self.evaluator;
        let Some(driver) = driver else {
            GcController::post_at_call(&evaluator.heap, at);
            return false;
        };
        let collected = GcController::collect_at_call(&evaluator.gc, driver, at, |collect| {
            // As at a safe point: the retired pool goes before the
            // collection marks (#869), and the registered registry posts the
            // collection while a load holds it (#682).
            evaluator.release_retired_pool();
            let step_roots = gc_roots::StepRoots { step, expr };
            collect(&[evaluator, &step_roots]);
        });
        if collected {
            GcController::finish_collection(
                &evaluator.gc,
                &evaluator.heap,
                std::time::Duration::ZERO,
            );
        }
        collected
    }

    /// Evaluate a CPS expression to a final value
    ///
    /// This is the main entry point for CPS evaluation. The expression
    /// should be produced by CpsTransformer::transform_toplevel() which
    /// wraps the result in a Halt continuation.
    ///
    /// Uses a trampoline pattern to avoid Rust stack overflow on deep recursion.
    /// All CPS evaluation steps are processed iteratively in a single loop.
    ///
    /// Returns TaggedValue for efficient storage and to avoid Value round-trips.
    #[expect(
        clippy::disallowed_methods,
        reason = "[may-collect][holds-nothing] the run may collect when it is outermost. Holds \
                  nothing: a copy of `expr` moves into the run, which roots it"
    )]
    pub fn eval(&self, expr: &CpsExpr) -> Result<TaggedValue, EvalError> {
        self.eval_in_env(Rc::new(expr.clone()), self.evaluator.global_env.clone())
    }

    /// Evaluate a CPS expression in a specific environment
    ///
    /// Like `eval`, but allows specifying the environment to use.
    /// This is needed for library loading where definitions should
    /// go into the library's environment, not the global environment.
    ///
    /// Returns TaggedValue for efficient storage and to avoid Value round-trips.
    /// Takes the expression by `Rc` because the step loop walks it that way:
    /// descending into a `let`, an `if` branch or a lambda body is then a
    /// refcount bump rather than a deep clone of the subtree. It is also the
    /// node the trampoline's safe point roots, so the collector traces the
    /// tree the loop is actually walking rather than a copy of it.
    ///
    /// For a tree built by hand, whose literals are immediates or rooted by
    /// the caller: it runs with an empty literal pool. A form's tree runs
    /// through [`eval_cps`], with its own.
    #[expect(
        clippy::disallowed_methods,
        reason = "[wrapper] a wrapper over `eval_in_env_with` with empty stacks: holds nothing"
    )]
    pub fn eval_in_env(
        &self,
        expr: Rc<CpsExpr>,
        env: Rc<Environment>,
    ) -> Result<TaggedValue, EvalError> {
        let literals = patina_core::LiteralPool::new(&self.evaluator.heap.borrow());
        self.eval_in_env_with(
            types::TrampolineGuard::enter(types::TrampolineKind::Form, self.evaluator)?,
            expr,
            literals,
            env,
            Vec::new(),
            Vec::new(),
            types::HandlerChain::EMPTY,
        )
    }

    /// Evaluate `expr`, whose literals are `literals`' entries, on
    /// `trampoline`, a form's, which starts under the given dynamic
    /// environment — empty for a top-level form, the calling step's for the
    /// `eval` primitive (`callback.rs`).
    ///
    /// The pool is taken here and dropped once the run has returned (#869):
    /// from the transform to the run's first safe point the tree, which
    /// holds the literals' words, is a value nothing traces, and the pool
    /// roots them there. So no caller can let it go before the run roots
    /// the tree. It keeps nothing the run does not: its entries are the
    /// tree's own words, which the run roots throughout.
    #[expect(
        clippy::disallowed_methods,
        reason = "[may-collect][rooted] the `Form` run may collect when it is outermost. Holds the \
                  pool, which roots itself, and nothing else: the first step carries `expr`, \
                  `env` and the stacks, and the run roots `expr` for its literals at every safe \
                  point"
    )]
    #[allow(clippy::too_many_arguments)]
    fn eval_in_env_with(
        &self,
        trampoline: types::TrampolineGuard,
        expr: Rc<CpsExpr>,
        literals: patina_core::LiteralPool,
        env: Rc<Environment>,
        prompt_stack: Vec<types::PromptFrame>,
        dynamic_winds: Vec<patina_core::DynamicWindRecord>,
        exception_handlers: types::HandlerChain,
    ) -> Result<TaggedValue, EvalError> {
        // Debug: show the CPS expression (enabled via RUST_LOG=patina_tree_walker::eval::cps_eval=debug)
        debug!(target: "patina_tree_walker::eval::cps_eval", input_expr = %expr, "CPS evaluation starting");
        let initial = StepResult::Continue {
            expr: expr.clone(),
            env,
            param: None,
            cont_env: ContEnv::new(),
            prompt_stack,
            dynamic_winds,
            exception_handlers,
        };
        let value = self.run_trampoline(initial, Some(&expr), trampoline);
        drop(literals);
        value
    }

    /// The step loop: run `initial` and every step after it until one
    /// ends this run with a value.
    ///
    /// One loop for every trampoline — a top-level form, a primitive's
    /// callback, code a host's primitive evaluates — because they differ in
    /// only two things, and both are said by its arguments rather than by which
    /// copy of the loop is running: which stacks and which end the first step
    /// carries (the caller's), and which continuations belong to this run
    /// (`trampoline`, which the caller has entered). Until 2026-09-10 the
    /// nested runs had a loop of their own with no escape arm, so the only
    /// continuation they could resume was none, and the outermost loop resumed
    /// everything that reached it — including chains that ended in a nested
    /// run, whose value it then delivered as the program's.
    ///
    /// `expr` is the expression an outermost run was entered with, rooted at
    /// the safe point for its literals; a callback's run has none, and does not
    /// collect.
    ///
    /// Only the run that holds the carrier's driver collects (#702): a
    /// form's, entered from outside any run, takes it. Every other run is
    /// nested — a callback's always, a form's beneath another run — and runs
    /// under a `NoGcScope`, because its caller holds live values in Rust
    /// locals that no root provider can see (`docs/GC_DESIGN.md` §7).
    ///
    /// Where any run returns, nested or not, `Ok` or `Err`, a `Step::Eval`'s
    /// retired pool has done its work, and goes
    /// (`Evaluator::release_retired_pool`, #869): its step was taken by its
    /// trampoline before anything after `eval_step` ran, this return
    /// included. Released here, outside the loop, rather than by a guard
    /// over it, which measured more cycles on the tree-walker's workloads;
    /// so a panic unwinding out of a nested run skips it, and the pool goes
    /// where the outermost one ends.
    ///
    /// The outermost run catches a panic, leaves the extents it was in as an
    /// error's are left, and lets it go on (#1459).
    fn run_trampoline(
        &self,
        initial: StepResult,
        expr: Option<&CpsExpr>,
        trampoline: types::TrampolineGuard,
    ) -> Result<TaggedValue, EvalError> {
        let evaluator = self.evaluator;
        let outermost = trampoline.is_outermost();
        // A run is a Rust call inside the step that asked for it, so runs nest
        // on the native stack (#1520).
        let run = || {
            patina_core::walk::ensure_sufficient_stack(|| self.run_steps(initial, expr, trampoline))
        };
        if !outermost {
            // The primitive may have kept to itself how an earlier callback ended.
            types::take_unhandled_in_callback();
            evaluator.panic_noted.set(false);
            let result = run();
            evaluator.release_retired_pool();
            return result;
        }
        evaluator.form_abandoned.set(false);
        evaluator.panic_noted.set(false);
        evaluator.abandoned_winds.borrow_mut().clear();
        let result = catch_unwind(AssertUnwindSafe(run));
        if result.is_err() {
            self.leave_after_a_panic();
        }
        evaluator.release_retired_pool();
        result.unwrap_or_else(|panic| resume_unwind(panic))
    }

    /// [`Self::run_trampoline`]'s loop.
    fn run_steps(
        &self,
        initial: StepResult,
        expr: Option<&CpsExpr>,
        trampoline: types::TrampolineGuard,
    ) -> Result<TaggedValue, EvalError> {
        let heap = &self.evaluator.heap;
        let mut driver = match trampoline.kind() {
            types::TrampolineKind::Form => GcDriver::acquire(heap),
            types::TrampolineKind::Callback => None,
        };
        let outermost = driver.is_some();
        let _nested = driver.is_none().then(|| NoGcScope::enter(heap));
        // The open `AssertNoGc` windows, checked at every poll (#624).
        let assert_no_gc = AssertNoGcCount::of(heap);

        let mut current_step = initial;
        let mut step_count = 0;
        // The error that has abandoned the form, while the extents it was in
        // are left (`Self::leave_abandoned`).
        let mut abandoned = None;

        loop {
            // GC safe point: all live state is in `current_step` and `expr`,
            // both rooted below. No heap borrow is outstanding here.
            //
            // The poll asserts first that no `AssertNoGc` window is open, on
            // every step of every trampoline, nested or not: the shared safe
            // point returns at once unless a collection is pending and this
            // run holds the driver, so a check inside it would almost never
            // run.
            assert_no_gc.assert_none_open();
            // Stress counts every poll, a nested trampoline's too (5e.4,
            // #1057): before the poll word is read in a check build, and
            // where it reads due in a plain one.
            if self.evaluator.mutator.count_poll() {
                GcController::post_counted(heap);
            }
            if self.evaluator.mutator.poll_due() {
                if self.evaluator.mutator.count_held_poll() {
                    GcController::post_counted(heap);
                }
                // An interrupt is raised at any step, beneath a `NoGcScope`
                // too (#701). At `Done` only where the outermost run
                // returns: an interrupt posted during a form's last returns
                // stops it there rather than stopping the next form (#700),
                // and a nested run's `Done` leaves it for the run outside.
                let raise_here = outermost || !matches!(current_step, StepResult::Done(_));
                if raise_here && self.evaluator.mutator.take_signal() {
                    current_step = match self.raise_at_poll(EvalError::Interrupt, current_step) {
                        Ok(step) => step,
                        Err(e) => self.leave_abandoned(e, &trampoline, &mut abandoned)?,
                    };
                }
                let collected = driver
                    .as_mut()
                    .is_some_and(|driver| self.maybe_collect(driver, &current_step, expr));
                if collected {
                    // Found too much live for the heap's limit (5e.9, #1057).
                    let full = {
                        let heap = heap.borrow();
                        heap.exhausted().map(|_| heap.heap_full())
                    };
                    if let Some(full) = full {
                        let error = EvalError::heap_exhausted(full);
                        current_step = match self.raise_at_poll(error, current_step) {
                            Ok(step) => step,
                            Err(e) => self.leave_abandoned(e, &trampoline, &mut abandoned)?,
                        };
                    }
                } else if self.evaluator.mutator.sweep_posted() {
                    // A slice of the last collection's sweep (5e.5, #1057).
                    GcController::sweep_slice(heap);
                }
            }

            step_count += 1;
            if step_count <= 30 {
                debug!(
                    target: "patina_tree_walker::eval::cps_eval",
                    step = step_count,
                    step_type = ?std::mem::discriminant(&current_step),
                    "CPS step"
                );
            }
            let step_result = match current_step {
                StepResult::Done(value) => {
                    debug!(
                        target: "patina_tree_walker::eval::cps_eval",
                        steps = step_count,
                        result = %value,
                        "CPS evaluation complete"
                    );
                    return match abandoned {
                        None => Ok(value),
                        Some(form) => Err(exceptions::reported(form)),
                    };
                }

                StepResult::Continue {
                    expr,
                    env,
                    param,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                } => self.eval_one_step(
                    &expr,
                    env,
                    param,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                ),

                StepResult::InvokeContinuation {
                    cont,
                    value,
                    env,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                } => self.invoke_continuation_step(
                    cont,
                    value,
                    env,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                ),

                StepResult::ApplyProc {
                    proc,
                    args,
                    cont,
                    env,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                } => self.apply_cps_step(
                    proc,
                    args,
                    cont,
                    env,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                ),

                // A primitive asked for a collection at its call. It runs
                // here, before anything after the call, with this step as
                // the machine: it is checked for an open `AssertNoGc` window
                // like the safe point above, and collects only where that
                // one may (#639).
                StepResult::CollectAtCall { at, .. } => {
                    let collected = self.collect_at_call(driver.as_mut(), at, &current_step, expr);
                    let StepResult::CollectAtCall {
                        at: _,
                        cont,
                        env,
                        cont_env,
                        prompt_stack,
                        dynamic_winds,
                        exception_handlers,
                    } = current_step
                    else {
                        unreachable!("matched as CollectAtCall above")
                    };
                    Ok(StepResult::InvokeContinuation {
                        cont,
                        value: TaggedValue::boolean(collected),
                        env,
                        cont_env,
                        prompt_stack,
                        dynamic_winds,
                        exception_handlers,
                    })
                }

                // A built-in primitive asked for a library to be loaded at
                // its call (#947). It loads here, with this step as the
                // machine and nothing of the primitive on the Rust stack,
                // and resumes the primitive with what the load answered.
                // The poll above ran first, with this step rooted: a safe
                // point before each load of a call, which the VM has not
                // (`docs/GC_DESIGN.md`, "Loads at a call").
                StepResult::LoadAtCall {
                    name,
                    cont,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                } => self.load_at_call(
                    name,
                    cont,
                    cont_env,
                    prompt_stack,
                    dynamic_winds,
                    exception_handlers,
                ),
            };

            match step_result {
                Ok(step) => current_step = step,
                // A location can be stamped on the way out of a step
                // (`try_catchable!`), and a parked escape is control flow
                // whatever it is wrapped in.
                Err(e) if is_continuation_escape(&e) => {
                    // A jump parked its target and unwound to here. Whether
                    // this run resumes it is `TrampolineGuard::resumes`'s
                    // call: its own continuation, or one whose run is over and
                    // whose place this one takes; otherwise that is a run
                    // further out, and the escape keeps unwinding — this loop
                    // is a primitive's callback, and the primitive is abandoned
                    // by the `?` its caller put on this call. A jump inside
                    // its own trampoline never gets here:
                    // `jump_to_continuation` resumes those in place.
                    let Some((value_tagged, k)) = self.evaluator.take_pending_escape() else {
                        return Err(EvalError::InternalError(
                            "ContinuationEscape without pending data".to_string(),
                        ));
                    };
                    if !trampoline.resumes(&k.trampoline) {
                        self.evaluator.set_pending_escape(value_tagged, k);
                        return Err(EvalError::ContinuationEscape);
                    }
                    debug!(
                        target: "patina_tree_walker::eval::cps_eval",
                        escaped_value = ?value_tagged,
                        "Continuation escape"
                    );

                    // An abort lands here too (`prompts.rs`), with a
                    // continuation whose stacks are cut back to its prompt.
                    // The wind thunks between the jump and here have already
                    // run, as steps of the trampoline the jump was made on,
                    // each in its own `dynamic-wind` call's environment
                    // (`wind.rs`).
                    //
                    // As a step rather than invoked here: when `resume` is
                    // itself a `Jump` — the continuation of a wind thunk's
                    // tail call, captured while a jump was running the thunk
                    // — invoking it parks a *second* escape, and a `?` on it
                    // would carry that escape out of the trampoline as an
                    // error. As a step it lands in this same arm on the next
                    // turn.
                    current_step = continuation::resume_step(&k, value_tagged);
                }
                Err(e) => current_step = self.leave_abandoned(e, &trampoline, &mut abandoned)?,
            }
        }
    }
}

/// Whether an error is a parked escape, however many source locations were
/// stamped on it on the way out of a step.
fn is_continuation_escape(e: &EvalError) -> bool {
    match e {
        EvalError::ContinuationEscape => true,
        EvalError::WithLocation { error, .. } | EvalError::WithDiagnostic { error, .. } => {
            is_continuation_escape(error)
        }
        _ => false,
    }
}

/// Evaluate a CoreExpr using CPS transformation
///
/// This is the main entry point for CPS-based evaluation. It:
/// 1. Transforms CoreExpr to CpsExpr using CpsTransformer
/// 2. Evaluates the CpsExpr using CpsEvaluator
///
/// This function should be used when call/cc or delimited continuations
/// are needed. For regular code, use `eval_core` instead for better performance.
///
/// # Arguments
/// * `expr` - The CoreExpr to evaluate
/// * `env` - The environment for variable lookup and definitions
/// * `evaluator` - The evaluator instance (wrapped in Rc for sharing)
///
/// # Returns
/// The result of evaluating the expression as TaggedValue
/// Lower every `Quasiquote` in `expr` before the CPS transform sees it.
///
/// The tree-walker used to evaluate templates with a walker of its own while
/// the VM compiled them, and the two derived "last", "list context" and
/// "tail" independently — so they disagreed on template shapes neither report
/// pins down, this backend refusing where the VM answered (issue #276). One
/// lowering, shared, is what makes them agree by construction.
///
/// It is also faster here than the walker was. Measured over a million
/// iterations of `` `(a ,i b ,acc) ``: 1.47 s through the constructors
/// against 2.50 s building the structure directly, with splicing unchanged.
/// The direct walk looked like the cheaper option and was not.
pub(super) fn lower_quasiquotes_for(
    expr: &patina_core::CoreExpr,
    evaluator: &super::Evaluator,
    literals: &patina_core::LiteralPool,
) -> Result<patina_core::CoreExpr, EvalError> {
    patina_ir::validate_executable(expr).map_err(EvalError::InvalidSyntax)?;
    let heap = &evaluator.heap;
    let registry = evaluator.primitive_registry();
    let constructors = |name: &str| {
        let qualified_name = format!("scheme.base/{name}");
        let index = registry.resolve_index(&qualified_name)?;
        let prim = registry.get_by_index(index)?;
        // The heap's one of the name (5c.5, #1055): a program can lower
        // forms with a quasiquote without end, and a primitive is immortal.
        let word = heap.borrow().shared_primitive(
            prim.name,
            prim.arity.clone(),
            &qualified_name,
            Some(index),
        );
        // SAFETY: a primitive of this heap, which no collection frees.
        Some(unsafe { literals.add_word(word) })
    };
    patina_frontend::lower_quasiquotes(expr, &constructors)
        .map_err(|e| EvalError::InternalError(e.0))
}

/// Does this tree still hold a `Quasiquote`? Debug-only, for the precondition
/// [`eval_cps_with`] relies on and cannot state in its signature.
///
/// Uses the shared `ExprVisitor` rather than a match of its own, so a new
/// `CoreExpr` variant with children cannot quietly hide a template from it.
///
/// Not `#[cfg(debug_assertions)]`: `debug_assert!` still type-checks its
/// expression in a release build, so the function has to exist there. The
/// `if cfg!(debug_assertions)` the macro expands to is what keeps the walk
/// out of a release binary.
fn contains_quasiquote(expr: &patina_core::CoreExpr) -> bool {
    #[derive(Default)]
    struct FindQuasiquote {
        found: bool,
    }
    impl patina_ir::ExprVisitor for FindQuasiquote {
        fn visit_quasiquote(&mut self, _template: &patina_core::QuasiTemplate) {
            self.found = true;
        }
    }
    let mut finder = FindQuasiquote::default();
    patina_ir::ExprVisitor::visit_expr(&mut finder, expr);
    finder.found
}

/// Run `expr`, a form's tree whose literals are `literals`' entries, in
/// `env`. The pool goes with the form's run, once it has returned
/// ([`CpsEvaluator::eval_in_env_with`], which takes it; #705, #869).
pub fn eval_cps(
    expr: &patina_core::CoreExpr,
    literals: patina_core::LiteralPool,
    env: Rc<Environment>,
    evaluator: &super::Evaluator,
) -> Result<TaggedValue, EvalError> {
    use patina_core::CoreExprKind;
    use patina_ir::CpsTransformer;

    // Handle Import specially - it's a side-effect that modifies the environment
    // and doesn't need CPS transformation
    if let CoreExprKind::Import { import_sets } = &expr.kind {
        let heap = &evaluator.heap;
        // Every set is read through the pool, which roots it (#705), and
        // before any loads.
        let import_sets = import_sets
            .iter()
            .map(|&set| {
                patina_core::NoGcScope::with_cx(heap, |cx| {
                    let set = literals.value(cx, set);
                    patina_frontend::LibraryDefinition::parse_import_set_tagged(set, cx)
                })
                .map_err(|e| {
                    EvalError::InvalidSyntax(format!("Invalid import set: {}", e))
                        .with_diagnostic(e.diagnostic())
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        for import_set in &import_sets {
            #[expect(
                clippy::disallowed_methods,
                reason = "[may-collect][rooted] holds the parsed import sets, which hold no value, \
                          and `env`, which the caller roots: the load may collect (#677)"
            )]
            evaluator.process_import_for_eval(import_set, &env)?;
        }
        return Ok(TaggedValue::UNSPECIFIED);
    }

    // Lower quasiquote before the CPS transform, so no `Quasiquote` reaches
    // the evaluator and both backends derive one structure.
    let expr = &lower_quasiquotes_for(expr, evaluator, &literals)?;

    // Transform CoreExpr to CpsExpr, whose literals are words the run
    // traces from its first safe point on: the pool goes with the run (M2).
    let cps_expr = CpsTransformer::new(&literals).transform_toplevel(expr);

    // Create CPS evaluator and evaluate in the specified environment
    let cps_evaluator = CpsEvaluator::new(evaluator);
    #[expect(
        clippy::disallowed_methods,
        reason = "[may-collect][holds-nothing] the run may collect when it is outermost. Holds \
                  `expr`, the caller's tree, not read after the call: the run roots the CPS tree \
                  it is entered with, and the pool moves into it"
    )]
    let value = cps_evaluator.eval_in_env_with(
        types::TrampolineGuard::enter(types::TrampolineKind::Form, evaluator)?,
        Rc::new(cps_expr),
        literals,
        env,
        Vec::new(),
        Vec::new(),
        types::HandlerChain::EMPTY,
    );
    value
}

/// [`eval_cps`], on `trampoline`, which the caller has entered and which starts
/// under the given dynamic environment, for a form of a library's body. The pool
/// goes with the run, as [`eval_cps`]'s does (#869).
#[expect(
    clippy::disallowed_methods,
    reason = "[may-collect][holds-nothing] the run may collect when it is outermost. Holds \
              `expr`, not read after the call: the CPS tree and the pool move into the run, \
              which roots the tree, and the stacks move into its first step"
)]
#[allow(clippy::too_many_arguments)]
fn eval_cps_with(
    trampoline: types::TrampolineGuard,
    expr: &patina_core::CoreExpr,
    literals: patina_core::LiteralPool,
    env: Rc<Environment>,
    evaluator: &super::Evaluator,
    prompt_stack: Vec<types::PromptFrame>,
    dynamic_winds: Vec<patina_core::DynamicWindRecord>,
    exception_handlers: types::HandlerChain,
) -> Result<TaggedValue, EvalError> {
    use patina_ir::CpsTransformer;

    // Not lowered here: CallbackContext lowers before entering the run,
    // so a failure stays the caller's error
    // and catchable. Lowering here instead put the failure through
    // `unhandled_is_final`, which marks a catchable error as having escaped
    // a callback — and a `guard` around `eval` then never saw it. (What
    // failed there then was a malformed template, which the desugarer
    // refuses now; the rule outlives that example.)
    //
    // So this function's caller owes it a lowered tree. The CPS transform
    // panics on a `Quasiquote`, which is a poor way to learn that, so the
    // obligation is asserted here rather than left to the comment.
    debug_assert!(
        !contains_quasiquote(expr),
        "eval_cps_with needs a tree its caller has already lowered"
    );
    let cps_expr = CpsTransformer::new(&literals).transform_toplevel(expr);
    // The CPS tree holds the literals' words now, a Rust local until the
    // run's first safe point: the pool goes into the run, which drops it
    // once it returns (#869).
    CpsEvaluator::new(evaluator).eval_in_env_with(
        trampoline,
        Rc::new(cps_expr),
        literals,
        env,
        prompt_stack,
        dynamic_winds,
        exception_handlers,
    )
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "[test] unit tests run hand-built CPS trees from outside any loop"
)]
mod tests {
    use super::*;
    use patina_core::ScopeSet;
    use patina_core::TaggedValue;
    use patina_core::cps_expr::{CpsExprKind, CpsPrimitive};

    fn make_test_evaluator() -> super::super::Evaluator {
        super::super::Evaluator::new()
    }

    #[test]
    fn test_cps_eval_literal() {
        let evaluator = make_test_evaluator();
        let cps_eval = CpsEvaluator::new(&evaluator);

        // CPS: (halt 42)
        let expr = CpsExpr::new(CpsExprKind::Halt(CpsExpr::rc(CpsExprKind::Literal(
            TaggedValue::fixnum(42),
        ))));
        let result = cps_eval.eval(&expr).unwrap();
        assert_eq!(result.as_fixnum(), Some(42));
    }

    #[test]
    fn test_cps_eval_variable() {
        let evaluator = make_test_evaluator();
        evaluator
            .global_env
            .define(&evaluator.heap, "x".to_string(), TaggedValue::fixnum(10));
        let cps_eval = CpsEvaluator::new(&evaluator);

        // CPS: (halt x)
        let expr = CpsExpr::new(CpsExprKind::Halt(CpsExpr::rc(CpsExprKind::var(
            Rc::from("x"),
            ScopeSet::new(),
        ))));
        let result = cps_eval.eval(&expr).unwrap();
        assert_eq!(result.as_fixnum(), Some(10));
    }

    #[test]
    fn test_cps_eval_primop() {
        let evaluator = make_test_evaluator();
        let cps_eval = CpsEvaluator::new(&evaluator);

        // CPS: (let-cont ((k result) (halt result)) (+ 1 2 k))
        let halt_cont = CpsExpr::new(CpsExprKind::LetCont {
            name: Rc::from("k"),
            param: Some(Rc::from("result")),
            cont_body: CpsExpr::rc(CpsExprKind::Halt(CpsExpr::rc(CpsExprKind::var(
                Rc::from("result"),
                ScopeSet::new(),
            )))),
            body: CpsExpr::rc(CpsExprKind::PrimOp {
                op: CpsPrimitive::Add,
                args: vec![
                    CpsExpr::new(CpsExprKind::Literal(TaggedValue::fixnum(1))),
                    CpsExpr::new(CpsExprKind::Literal(TaggedValue::fixnum(2))),
                ],
                cont: Rc::from("k"),
            }),
        });

        let result = cps_eval.eval(&halt_cont).unwrap();
        assert_eq!(result.as_fixnum(), Some(3));
    }

    /// Closures of one lambda node share its shape (#989): evaluating the
    /// node twice makes two procedures, and neither copies the node's
    /// parameters or body. And a closure of the shared shape still runs:
    /// `((lambda (x) x) 21)` over the same shape answers 21.
    #[test]
    fn closures_of_one_lambda_node_share_its_shape() {
        use patina_core::cps_expr::{CpsParam, LambdaShape};

        let evaluator = make_test_evaluator();
        let cps = CpsEvaluator::new(&evaluator);
        // (lambda (x) x), its continuation `k1`.
        let shape = Rc::new(LambdaShape {
            params: vec![CpsParam::simple("x")],
            variadic: None,
            cont_param: Rc::from("k1"),
            body: CpsExpr::rc(CpsExprKind::Continue {
                cont: Rc::from("k1"),
                value: CpsExpr::rc(CpsExprKind::var(Rc::from("x"), ScopeSet::new())),
            }),
            binding_scopes: Rc::new(ScopeSet::new()),
            charge: Default::default(),
        });
        let node = CpsExpr::rc(CpsExprKind::Lambda(Rc::clone(&shape)));
        let tree = CpsExpr::new(CpsExprKind::Halt(Rc::clone(&node)));
        let first = cps.eval(&tree).expect("a closure");
        let second = cps.eval(&tree).expect("a closure");
        assert_ne!(first, second, "two closures, a slot each (#990)");
        let shape_of = |value| {
            evaluator
                .heap
                .borrow()
                .closure_parts(value)
                .expect("a tree-walker closure")
                .0
        };
        let (a, b) = (shape_of(first), shape_of(second));
        let CpsExprKind::Lambda(in_node) = &node.kind else {
            unreachable!()
        };
        assert!(Rc::ptr_eq(&a, &b) && Rc::ptr_eq(&a, in_node) && Rc::ptr_eq(&a, &shape));
        // The node's, this test's `shape`, and one for each closure; `a`
        // and `b` are the two read back, dropped before the count.
        drop((a, b));
        assert_eq!(Rc::strong_count(&shape), 1 + 1 + 2);

        // (let-cont ((k r) (halt r)) ((lambda (x) x) 21 k))
        let call = CpsExpr::new(CpsExprKind::LetCont {
            name: Rc::from("k"),
            param: Some(Rc::from("r")),
            cont_body: CpsExpr::rc(CpsExprKind::Halt(CpsExpr::rc(CpsExprKind::var(
                Rc::from("r"),
                ScopeSet::new(),
            )))),
            body: CpsExpr::rc(CpsExprKind::App {
                func: Rc::clone(&node),
                args: vec![CpsExpr::new(CpsExprKind::Literal(TaggedValue::fixnum(21)))],
                cont: Rc::from("k"),
            }),
        });
        assert_eq!(cps.eval(&call).expect("runs").as_fixnum(), Some(21));
    }

    /// A linked reference reads, and a linked assignment writes, the record
    /// its link names, not the spelling (#837): here `f` is a library's,
    /// linked through the library namespace's record, while the program's
    /// environment binds `f` to something else, which neither touches. A
    /// link to a cell holding `UNBOUND` answers an undefined variable named
    /// by the written spelling, on the read and on the write, and leaves the
    /// program's `f` alone (that the cell stays `UNBOUND` is
    /// `binding_record.rs`'s test).
    #[test]
    fn a_linked_node_reads_and_writes_its_record_not_its_spelling() {
        use patina_core::{LiteralPool, NamespaceView, NoGcScope};

        let evaluator = make_test_evaluator();
        let heap = &evaluator.heap;
        let program = &evaluator.global_env;
        program.define(heap, "f", TaggedValue::fixnum(100));
        let library = Rc::new(Environment::with_heap(heap));
        library.define(heap, "f", TaggedValue::fixnum(11));
        let literals = LiteralPool::new(&heap.borrow());
        let (link, unbound) = NoGcScope::with_cx(heap, |cx| {
            let (_, linkable) = cx
                .early_link(NamespaceView::of(&library), "f")
                .expect("a record");
            let unbound = cx.unbound_link_for_tests();
            (literals.add_link(linkable), literals.add_link(unbound))
        });
        let (link, unbound) = (literals.link(link), literals.link(unbound));
        let scopes = ScopeSet::from_iter([patina_core::ScopeId(9)]);
        let cps = CpsEvaluator::new(&evaluator);
        // Read both ways a node is read: as a trivial argument
        // (`eval_trivial_tagged`, `Halt`'s) and as the step itself (the step
        // loop's `LinkedVar | LinkedSet` arm, through `step_linked`) (#837).
        let read = |link| {
            let var = || CpsExprKind::linked_var(Rc::from("f"), scopes.clone(), Some(link));
            let as_argument = cps.eval(&CpsExpr::new(CpsExprKind::Halt(CpsExpr::rc(var()))));
            let as_step = cps.eval(&CpsExpr::new(var()));
            match (as_argument, as_step) {
                (Ok(a), Ok(b)) => {
                    assert_eq!(a, b, "as an argument and as the step");
                    Ok(a)
                }
                (Err(e), Err(EvalError::UndefinedVariable(_))) => Err(e),
                (a, b) => panic!("as an argument {a:?}, as the step {b:?}"),
            }
        };
        let write = |link, value| {
            let set = CpsExprKind::linked_set(
                Rc::from("f"),
                scopes.clone(),
                CpsExpr::rc(CpsExprKind::Literal(TaggedValue::fixnum(value))),
                CpsExpr::rc(CpsExprKind::Halt(CpsExpr::rc(CpsExprKind::Literal(
                    TaggedValue::UNSPECIFIED,
                )))),
                Some(link),
            );
            cps.eval(&CpsExpr::new(set))
        };

        assert_eq!(read(link).expect("reads"), TaggedValue::fixnum(11));
        write(link, 12).expect("writes");
        assert_eq!(library.get(heap, "f"), Some(TaggedValue::fixnum(12)));
        assert_eq!(read(link).expect("reads"), TaggedValue::fixnum(12));
        assert_eq!(
            program.get(heap, "f"),
            Some(TaggedValue::fixnum(100)),
            "the spelling's binding is untouched"
        );

        let undefined = |result: Result<TaggedValue, EvalError>| match result {
            Err(EvalError::UndefinedVariable(name)) => name,
            other => panic!("not an undefined variable: {other:?}"),
        };
        assert_eq!(undefined(read(unbound)), "f");
        assert_eq!(undefined(write(unbound, 13)), "f");
        assert_eq!(
            program.get(heap, "f"),
            Some(TaggedValue::fixnum(100)),
            "nor does a refused write fall back to it"
        );
        drop(literals);
    }

    /// A fresh pair `(7)`, which nothing reaches until the caller puts it
    /// somewhere, and a reader that checks it is still that pair: in a debug
    /// or `gc-check` build, a swept pair panics on the read (#621).
    fn fresh_pair(evaluator: &super::super::Evaluator) -> TaggedValue {
        (evaluator.heap.borrow()).alloc_pair(TaggedValue::fixnum(7), TaggedValue::NULL)
    }

    fn assert_still_the_pair(evaluator: &super::super::Evaluator, answer: TaggedValue) {
        let heap = evaluator.heap.borrow();
        assert_eq!(heap.car(answer), TaggedValue::fixnum(7));
        assert_eq!(heap.cdr(answer), TaggedValue::NULL);
    }

    /// A form's literal pool roots the literals' words until the run that
    /// holds the form's CPS tree has returned (#869): from the transform to
    /// the run's first safe point the tree is a Rust local that nothing
    /// traces, and the pool alone keeps its words. So a collection between
    /// `transform_toplevel` and the run, with the evaluator's roots and the
    /// heap's registered ones, keeps a pair that only the tree names, and
    /// the form answers it. `eval_cps` and `eval_cps_with` hand their pool
    /// to `eval_in_env_with` with the tree, as this does, which drops it
    /// once the run returns, so neither can drop it in the window. With the
    /// pool dropped before the collection, as both dropped it until #869,
    /// the pair is swept.
    #[test]
    fn a_forms_pool_keeps_its_literals_until_its_run_returns() {
        use patina_core::heap::gc::collect_for_tests;
        use patina_core::{CoreExpr, CoreExprKind, LiteralPool};

        let evaluator = make_test_evaluator();
        let literals = LiteralPool::new(&evaluator.heap.borrow());
        let pair = fresh_pair(&evaluator);
        // SAFETY: allocated just now, and nothing has collected since.
        let quoted = unsafe { literals.add_word(pair) };
        let expr = CoreExpr::new(CoreExprKind::Quote(quoted));
        let cps = patina_ir::CpsTransformer::new(&literals).transform_toplevel(&expr);

        // The window: transformed, not yet run.
        collect_for_tests(&evaluator.heap, &[&evaluator]);

        let answer = CpsEvaluator::new(&evaluator)
            .eval_in_env_with(
                types::TrampolineGuard::enter(types::TrampolineKind::Form, &evaluator)
                    .expect("outermost"),
                Rc::new(cps),
                literals,
                evaluator.global_env.clone(),
                Vec::new(),
                Vec::new(),
                types::HandlerChain::EMPTY,
            )
            .expect("runs");
        assert_eq!(answer, pair, "the form answers the pair it quoted");
        assert_still_the_pair(&evaluator, answer);
    }

    /// A `Step::Eval`'s pool outlives the step it makes (#869): the eval'd
    /// tree becomes the trampoline's next step, a Rust local from
    /// `eval_step`'s return until the trampoline holds it, where its next
    /// safe point roots it (`StepRoots`). So a collection in that window,
    /// with the evaluator's roots and the heap's registered ones, keeps a
    /// pair that only the eval'd tree names, and the step answers it. Here
    /// the window is opened by hand: `resumable_step` makes the step from
    /// the `eval` primitive's `Step::Eval`, and the step runs after the
    /// collection. With the pool dropped as `eval_step` returns, as it was
    /// until #869, the pair is swept.
    #[test]
    fn a_step_evals_pool_outlives_the_step_it_makes() {
        use patina_core::heap::gc::collect_for_tests;

        let evaluator = make_test_evaluator();
        let cps = CpsEvaluator::new(&evaluator);
        let index = (evaluator.primitive_registry)
            .resolve_index("scheme.eval/eval")
            .expect("`eval` is registered");
        let pair = fresh_pair(&evaluator);
        // `(quote (7))`: its outer pairs are swept once the expansion has
        // read them, which is as it should be.
        let datum = {
            let heap = evaluator.heap.borrow();
            let quote = heap.intern_symbol("quote");
            let rest = heap.alloc_pair(pair, TaggedValue::NULL);
            heap.alloc_pair(quote, rest)
        };
        let step = cps
            .resumable_step(
                index,
                Ok(patina_primitives::TaggedBuiltinStep::Eval {
                    expr: datum,
                    env: evaluator.global_env.clone(),
                    state: TaggedValue::UNSPECIFIED,
                }),
                types::ContValue::Halt,
                ContEnv::new(),
                Vec::new(),
                Vec::new(),
                types::HandlerChain::EMPTY,
            )
            .expect("expands");

        // The window: the step made, not yet the trampoline's.
        collect_for_tests(&evaluator.heap, &[&evaluator]);

        let answer = cps
            .run_trampoline(
                step,
                None,
                types::TrampolineGuard::enter(types::TrampolineKind::Form, &evaluator)
                    .expect("outermost"),
            )
            .expect("runs");
        assert_eq!(answer, pair, "the step answers the pair it quoted");
        assert_still_the_pair(&evaluator, answer);
    }

    /// However many `Step::Eval`s run without a collection, at most one
    /// pool is retired (#869): each retirement releases the one before,
    /// whose step its trampoline has taken by then. Counted by the heap's
    /// registered roots, a pool's registration among them; the run's
    /// return releases the last.
    #[test]
    fn step_evals_retire_at_most_one_pool() {
        let evaluator = make_test_evaluator();
        let cps = CpsEvaluator::new(&evaluator);
        let index = (evaluator.primitive_registry)
            .resolve_index("scheme.eval/eval")
            .expect("`eval` is registered");
        let registered = || evaluator.heap.borrow().root_set().registered();
        let before = registered();
        let mut last = None;
        for _ in 0..100 {
            let datum = {
                let pair = fresh_pair(&evaluator);
                let heap = evaluator.heap.borrow();
                let quote = heap.intern_symbol("quote");
                let rest = heap.alloc_pair(pair, TaggedValue::NULL);
                heap.alloc_pair(quote, rest)
            };
            let step = cps
                .resumable_step(
                    index,
                    Ok(patina_primitives::TaggedBuiltinStep::Eval {
                        expr: datum,
                        env: evaluator.global_env.clone(),
                        state: TaggedValue::UNSPECIFIED,
                    }),
                    types::ContValue::Halt,
                    ContEnv::new(),
                    Vec::new(),
                    Vec::new(),
                    types::HandlerChain::EMPTY,
                )
                .expect("expands");
            assert_eq!(registered(), before + 1, "one pool retired");
            last = Some(step);
        }
        let trampoline = types::TrampolineGuard::enter(types::TrampolineKind::Form, &evaluator)
            .expect("outermost");
        cps.run_trampoline(last.expect("made"), None, trampoline)
            .expect("runs");
        assert_eq!(registered(), before, "released as the run returns");
    }
}
