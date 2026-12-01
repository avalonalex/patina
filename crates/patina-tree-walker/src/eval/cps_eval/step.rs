//! Single-step CPS evaluation
//!
//! This module contains the core `eval_one_step` function that handles
//! all CpsExpr forms, returning a StepResult for the trampoline loop.

use super::CpsEvaluator;
use super::environment::{Linked, definition_environment};
use super::types::{ContEnv, ContValue, ExceptionHandler, PromptFrame, StepResult};
use crate::eval::error::EvalError;
use patina_core::DynamicWindRecord;
use patina_core::Environment;
use patina_core::cps_expr::{CpsExpr, CpsExprKind};
use patina_core::tagged_value::TaggedValue;
use std::rc::Rc;

impl<'a> CpsEvaluator<'a> {
    /// Evaluate a single CPS expression step (non-recursive)
    ///
    /// This is the core evaluation function that handles all CpsExpr forms.
    /// Returns a StepResult indicating either a final value or the next step.
    /// The caller (eval) processes these steps in a trampoline loop.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn eval_one_step(
        &self,
        expr: &Rc<CpsExpr>,
        env: Rc<Environment>,
        param: Option<(Rc<str>, TaggedValue)>,
        mut cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: Vec<ExceptionHandler>,
    ) -> Result<StepResult, EvalError> {
        // Process LetVal/LetCont/If/Set/Define in a local loop
        // since they just update state and continue with a new expression
        let mut current_expr = Rc::clone(expr);
        let mut current_env = env;
        let current_winds = dynamic_winds;

        // A continuation's parameter is a temporary, as a `LetVal`'s is, and
        // binds where one does (`extends_in_place`). Never in an environment
        // that is not a frame of temporaries, which at a top level is the
        // program's own, where each form's value stayed bound under the name
        // the CPS transform made for it, over any binding of the program's by
        // that name, and alive until a later form bound the name again
        // (#680). Never in a frame something else holds, either: a
        // continuation captured in the body would see its temporaries change
        // when this one is entered again.
        if let Some((name, value)) = param {
            if let CpsExprKind::If {
                test,
                consequent,
                alternate,
            } = &current_expr.kind
                && is_reference_to(test, &name)
            {
                // The CPS transform names an `if`'s test value, where the
                // test is not trivial, for that `If` alone, and makes the
                // `If` this continuation's body (`CpsTransform::transform`).
                // So the body branches on the value and binds nothing: the
                // binding would be read here and never again, and where the
                // continuation was captured in a call's frame it would cost
                // a frame of its own.
                current_expr = Rc::clone(if value.is_truthy() {
                    consequent
                } else {
                    alternate
                });
            } else {
                patina_core::census::store(
                    patina_core::census::Site::TwContinuationDefine,
                    None,
                    value,
                );
                patina_core::census::skip_next_env_define();
                if extends_in_place(&current_env) {
                    current_env.bind(name, value);
                } else {
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "[machine] a continuation parameter's frame, in the machine: the \
                                  value bound in it goes into `current_env`, which the step this \
                                  function returns carries, and the trampoline roots that step at \
                                  its safe point, as it roots a `LetVal` frame"
                    )]
                    let frame = Rc::new(Environment::for_temporaries(current_env));
                    frame.bind(name, value);
                    current_env = frame;
                }
            }
        }

        // Unwrap a `Result` whose failure is a *user-level* error: deliver it
        // to the Scheme exception handlers (`guard`, `with-exception-handler`)
        // instead of propagating a Rust error. `maybe_route_error_through_cps`
        // is the policy point — non-catchable errors (internal bugs,
        // continuation escapes) still propagate. Every arm must use this
        // rather than `?`: routing used to be hand-copied per arm, and each
        // arm without a copy was a position where an unbound variable escaped
        // `guard` (operator position, `if` tests, `set!`/`define` values,
        // `call/cc` operands, unquotes) — tree-walker only, while chibi,
        // Gauche, Chez and the VM all catch them. Continuation-environment
        // lookups stay `?`: a missing continuation is a compiler invariant,
        // not a user error.
        macro_rules! try_catchable {
            ($result:expr) => {
                match $result {
                    Ok(v) => v,
                    Err(e) => {
                        return self.maybe_route_error_through_cps(
                            e.at_opt(current_expr.source.clone()),
                            ContValue::Halt,
                            cont_env,
                            prompt_stack,
                            current_winds,
                            exception_handlers,
                        );
                    }
                }
            };
        }

        loop {
            match &current_expr.kind {
                // ==================== Trivial Expressions ====================
                // These evaluate immediately and return Done
                CpsExprKind::Literal(v) => {
                    return Ok(StepResult::Done(*v));
                }

                CpsExprKind::Var { name, scopes } => {
                    let tagged = try_catchable!(self.lookup_var_tagged(name, scopes, &current_env));
                    return Ok(StepResult::Done(tagged));
                }

                CpsExprKind::ContRef(k) => {
                    let cont = cont_env
                        .get(k)
                        .ok_or_else(|| EvalError::UndefinedVariable(k.to_string()))?;
                    let tagged = self.reify_continuation_tagged(
                        cont,
                        &cont_env,
                        &current_winds,
                        &exception_handlers,
                        &prompt_stack,
                    );
                    return Ok(StepResult::Done(tagged));
                }

                CpsExprKind::Lambda {
                    params,
                    variadic,
                    cont_param,
                    body,
                    binding_scopes,
                } => {
                    let tagged = self.make_cps_closure_tagged(
                        params,
                        variadic.as_ref(),
                        cont_param,
                        body,
                        &current_env,
                        binding_scopes.clone(),
                    );
                    return Ok(StepResult::Done(tagged));
                }

                // ==================== Expressions that update state and continue ====================
                // These are handled in the inner loop
                CpsExprKind::LetVal { name, value, body } => {
                    // The CPS transform binds an application's operator through
                    // `LetVal`, so this is where `(undefined-fn)`'s lookup fails.
                    let val =
                        try_catchable!(self.eval_trivial_tagged(value, &current_env, &cont_env));
                    if extends_in_place(&current_env) {
                        current_env.bind(Rc::clone(name), val);
                    } else {
                        #[expect(
                            clippy::disallowed_methods,
                            reason = "[machine] a `let` frame, in the machine: the value bound in \
                                      it goes into `current_env`, which the step this function \
                                      returns carries, and the trampoline roots that step at its \
                                      safe point. A step polls no safe point of its own: the \
                                      trampoline polls between steps, and any trampoline a step \
                                      starts (a primitive's callback, a library a load or an \
                                      `eval` imports) is nested: it finds the driver held by the \
                                      trampoline running the step, or runs beneath that \
                                      trampoline's own `NoGcScope`, and a collection needs the \
                                      driver and depth 0 (docs/GC_DESIGN.md §7; PRD/GC_PRD.md \
                                      §11.3 and §11.4 keep it so)"
                        )]
                        let new_env = Rc::new(Environment::for_temporaries(current_env));
                        new_env.bind(Rc::clone(name), val);
                        current_env = new_env;
                    }
                    current_expr = Rc::clone(body);
                }

                CpsExprKind::LetCont {
                    name,
                    param,
                    cont_body,
                    body,
                } => {
                    let cont = ContValue::Local {
                        param: param.clone(),
                        body: cont_body.clone(),
                        env: current_env.clone(),
                        cont_env: cont_env.clone(),
                    };
                    cont_env = cont_env.insert(name.clone(), cont);
                    current_expr = Rc::clone(body);
                }

                CpsExprKind::If {
                    test,
                    consequent,
                    alternate,
                } => {
                    let test_val =
                        try_catchable!(self.eval_trivial_tagged(test, &current_env, &cont_env));
                    current_expr = if test_val.is_truthy() {
                        Rc::clone(consequent)
                    } else {
                        Rc::clone(alternate)
                    };
                }

                CpsExprKind::Set {
                    var,
                    scopes,
                    value,
                    cont,
                } => {
                    let val =
                        try_catchable!(self.eval_trivial_tagged(value, &current_env, &cont_env));
                    try_catchable!(self.set_var_tagged(var, scopes, val, &current_env));
                    current_expr = Rc::clone(cont);
                }

                // A linked reference or assignment (#837): one arm and one
                // call, so that the loop's other arms keep the code and the
                // registers they had.
                CpsExprKind::LinkedVar(_) | CpsExprKind::LinkedSet(_) => {
                    match try_catchable!(self.step_linked(&current_expr, &current_env, &cont_env)) {
                        Linked::Read(tagged) => return Ok(StepResult::Done(tagged)),
                        Linked::Written(cont) => current_expr = cont,
                    }
                }

                CpsExprKind::Define {
                    name,
                    scopes,
                    visible_by_name,
                    value,
                    cont,
                } => {
                    let val =
                        try_catchable!(self.eval_trivial_tagged(value, &current_env, &cont_env));
                    // Define in the "definition environment", not current_env
                    // - For top-level: def_env is global_env
                    // - For lambda body: def_env is the lambda's body environment
                    // This matches direct evaluator behavior where internal defines
                    // go to the lambda's body scope, not to LetVal temporaries
                    //
                    // Introduced definitions must not be visible to
                    // the caller by spelling (#269, #427). Source-written ones
                    // also carry body scopes by this point, so the transform
                    // records which definitions need a name-only view.
                    let def_env = definition_environment(&current_env);
                    if *visible_by_name {
                        def_env.define_scoped_definition(
                            &self.evaluator.heap,
                            Rc::clone(name),
                            scopes.clone(),
                            val,
                        );
                    } else {
                        def_env.define_with_scopes(
                            &self.evaluator.heap,
                            Rc::clone(name),
                            scopes.clone(),
                            val,
                        );
                    }
                    current_expr = Rc::clone(cont);
                }

                // Note: CpsExpr::Parameterize has been removed.
                // Parameterize is now a macro using dynamic-wind (lib/scheme/base/parameters.scm)

                // ==================== Expressions that return StepResult ====================
                // These require trampolining to avoid stack growth
                CpsExprKind::App { func, args, cont } => {
                    let proc =
                        try_catchable!(self.eval_trivial_tagged(func, &current_env, &cont_env));
                    let arg_values: Vec<TaggedValue> = try_catchable!(
                        args.iter()
                            .map(|arg| self.eval_trivial_tagged(arg, &current_env, &cont_env))
                            .collect::<Result<_, _>>()
                    );

                    let k = cont_env
                        .get(cont)
                        .ok_or_else(|| EvalError::UndefinedVariable(cont.to_string()))?
                        .clone();

                    return Ok(StepResult::ApplyProc {
                        proc,
                        args: arg_values,
                        cont: k,
                        env: current_env,
                        cont_env,
                        prompt_stack,
                        dynamic_winds: current_winds,
                        exception_handlers,
                    });
                }

                CpsExprKind::Apply { func, args, cont } => {
                    let proc =
                        try_catchable!(self.eval_trivial_tagged(func, &current_env, &cont_env));
                    let heap = &self.evaluator.heap;

                    // Evaluate args to TaggedValue and flatten the last list
                    let mut arg_tagged: Vec<TaggedValue> = try_catchable!(
                        args.iter()
                            .map(|arg| self.eval_trivial_tagged(arg, &current_env, &cont_env))
                            .collect::<Result<_, _>>()
                    );

                    let k = cont_env
                        .get(cont)
                        .ok_or_else(|| EvalError::UndefinedVariable(cont.to_string()))?
                        .clone();

                    // Flatten the last argument (must be a list)
                    let flat_args: Vec<TaggedValue> = if !arg_tagged.is_empty() {
                        let last_arg = arg_tagged.pop().unwrap();
                        let mut result: Vec<TaggedValue> = arg_tagged;
                        let mut current = last_arg;

                        loop {
                            if current.is_null() {
                                break;
                            }
                            // Extract car and cdr using heap helper
                            if let Some((car, cdr)) = heap.borrow().try_pair(current) {
                                result.push(car);
                                current = cdr;
                            } else {
                                let err = EvalError::TypeError(format!(
                                    "apply: last argument must be a list, got {}",
                                    heap.borrow().type_name(last_arg)
                                ))
                                .at_opt(current_expr.source.clone());
                                return self.maybe_route_error_through_cps(
                                    err,
                                    k,
                                    cont_env,
                                    prompt_stack,
                                    current_winds,
                                    exception_handlers,
                                );
                            }
                        }
                        result
                    } else {
                        vec![]
                    };

                    return Ok(StepResult::ApplyProc {
                        proc,
                        args: flat_args,
                        cont: k,
                        env: current_env,
                        cont_env,
                        prompt_stack,
                        dynamic_winds: current_winds,
                        exception_handlers,
                    });
                }

                CpsExprKind::Continue { cont, value } => {
                    let k = cont_env
                        .get(cont)
                        .ok_or_else(|| EvalError::UndefinedVariable(cont.to_string()))?
                        .clone();

                    // Evaluate value, routing any errors through exception handlers
                    let val_tagged = match self.eval_trivial_tagged(value, &current_env, &cont_env)
                    {
                        Ok(v) => v,
                        Err(err) => {
                            return self.maybe_route_error_through_cps(
                                err,
                                k,
                                cont_env,
                                prompt_stack,
                                current_winds,
                                exception_handlers,
                            );
                        }
                    };

                    return Ok(StepResult::InvokeContinuation {
                        cont: k,
                        value: val_tagged,
                        env: current_env,
                        cont_env,
                        prompt_stack,
                        dynamic_winds: current_winds,
                        exception_handlers,
                    });
                }

                CpsExprKind::PrimOp { op, args, cont } => {
                    // Evaluate args directly to TaggedValue
                    let arg_values: Vec<TaggedValue> = try_catchable!(
                        args.iter()
                            .map(|arg| self.eval_trivial_tagged(arg, &current_env, &cont_env))
                            .collect::<Result<_, _>>()
                    );

                    // eval_primop now takes and returns TaggedValue
                    let result_tagged = try_catchable!(self.eval_primop(
                        op,
                        arg_values,
                        &prompt_stack,
                        &current_winds,
                        &exception_handlers
                    ));

                    let k = cont_env
                        .get(cont)
                        .ok_or_else(|| EvalError::UndefinedVariable(cont.to_string()))?
                        .clone();

                    return Ok(StepResult::InvokeContinuation {
                        cont: k,
                        value: result_tagged,
                        env: current_env,
                        cont_env,
                        prompt_stack,
                        dynamic_winds: current_winds,
                        exception_handlers,
                    });
                }

                CpsExprKind::Halt(value) => {
                    let tagged =
                        try_catchable!(self.eval_trivial_tagged(value, &current_env, &cont_env));
                    return Ok(StepResult::Done(tagged));
                }
            }
        }
    }
}

/// Whether a temporary can bind in `env` itself rather than in a new frame
/// below it: `env` is a frame of temporaries, a `LetVal`'s or a continuation
/// parameter's, and nothing else holds it.
///
/// A call site expands to a run of `LetVal`s — one for the operator, one per
/// trivial argument — and each return from a call delivers to a continuation
/// whose parameter is one more. Giving each its own environment costs an
/// allocation apiece and leaves a chain that every later variable read walks
/// a link at a time. Consecutive bindings share a frame instead, but only
/// while nothing else holds it: a strong count of one says no continuation
/// captured it and no frame below it is alive, so no one can observe the
/// extra binding. A closure never holds one: it captures the environment
/// above (`definition_environment`).
///
/// The guard is what makes this safe rather than merely fast. Sharing
/// unconditionally is ~10% quicker on straight-line code and wrong for lazy
/// code, because a continuation captured partway through the run would then
/// hold every binding made after it: on SRFI 45's leak test 3
/// (`tests/scheme/run/lazy.sps`) that took peak memory from 39 MB to 895 MB,
/// breaking the bounded-space property those tests exist to check. Once
/// something captures the frame its count rises and the next binding starts a
/// fresh one, which is the old behaviour exactly where the old behaviour
/// mattered. Any other environment is never extended: it is a call's, where
/// the body's `define`s bind, or at a top level the program's own (#680).
fn extends_in_place(env: &Rc<Environment>) -> bool {
    env.holds_temporaries() && Rc::strong_count(env) == 1
}

/// Whether `expr` reads the binding of `name`, a temporary of the CPS
/// transform's: a reference to that very symbol, which a reference the
/// program wrote never is. A temporary is unscoped, so never a
/// `LinkedVar` (#837).
fn is_reference_to(expr: &CpsExpr, name: &Rc<str>) -> bool {
    matches!(&expr.kind, CpsExprKind::Var { name: read, scopes }
        if scopes.is_empty() && Rc::ptr_eq(read, name))
}
