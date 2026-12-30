//! Primitive procedure registry for backend-agnostic primitives

use crate::apply_context::ApplyContext;
use patina_core::{AtCall, CollectKind, Cx, Heap, Value};
use patina_runtime::environment::Environment;
use patina_runtime::{Arity, EvalError, Library, TaggedValue};
use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

/// Handler for a primitive that takes the context (#706; `PRD/GC_PRD.md`
/// §11.3's `Prim`): it reads and allocates through the [`Cx`], and its
/// arguments and value are values of it, so the borrow checker refuses one
/// held where a collection could free it. It cannot call back into the
/// evaluator: it has no [`ApplyContext`]. The machine makes the context for
/// the call ([`ApplyContext::call_cx`]). Every primitive that calls nothing
/// back is one: the kind that took the heap went with the last of its files.
/// Its arguments are borrowed, since it never re-enters the evaluator.
///
/// The cases below pin the brand at the handler (#709). A primitive's
/// arguments are values of its call's context, so it cannot keep one past the
/// call. What it keeps is plain data:
///
/// ```
/// use std::cell::Cell;
/// use patina_core::{Cx, Value};
/// use patina_primitives::{CxHandler, EvalError};
///
/// thread_local! {
///     static LAST: Cell<Option<i64>> = const { Cell::new(None) };
/// }
///
/// fn remember<'gc>(_: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
///     LAST.with(|last| last.set(args[0].as_fixnum()));
///     Ok(args[0])
/// }
/// let _: CxHandler = remember;
/// ```
///
/// Its argument kept in a thread-local, an error with no code to pin:
///
/// ```compile_fail
/// use std::cell::Cell;
/// use patina_core::{Cx, Value};
/// use patina_primitives::{CxHandler, EvalError};
///
/// thread_local! {
///     static LAST: Cell<Option<Value<'static>>> = const { Cell::new(None) };
/// }
///
/// fn remember<'gc>(_: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
///     LAST.with(|last| last.set(Some(args[0])));
///     Ok(args[0])
/// }
/// let _: CxHandler = remember;
/// ```
///
/// Nor can it reach the heap, through which it could collect. Its context
/// reads, allocates and stores, and leads to no heap:
///
/// ```
/// use patina_core::{Cx, Value};
/// use patina_primitives::{CxHandler, EvalError};
///
/// fn pair<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
///     Ok(cx.alloc_pair(args[0], args[1]))
/// }
/// let _: CxHandler = pair;
/// ```
///
/// Asking it for the heap:
///
/// ```compile_fail,E0599
/// use patina_core::{Cx, Value};
/// use patina_primitives::{CxHandler, EvalError};
///
/// fn pair<'gc>(cx: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
///     let _heap = cx.heap();
///     Ok(cx.alloc_pair(args[0], args[1]))
/// }
/// let _: CxHandler = pair;
/// ```
pub type CxHandler = for<'gc> fn(&mut Cx<'gc>, &[Value<'gc>]) -> Result<Value<'gc>, EvalError>;

/// Handler for a higher-order primitive (4 of them): one that calls back
/// into the evaluator from Rust ([`ApplyContext::apply_in`]), as `force` and
/// `call-with-values` do where no machine runs them, or asks its
/// [`ApplyContext`] a question, as `interaction-environment` and `jit-stats`
/// do. A primitive that loads a library answers
/// [`BuiltinStep::LoadLibrary`] instead (#947). It takes the context (#706),
/// and the machine's [`ApplyContext`] beside it to call back through. Its
/// values stay live across a call back, which runs on a nested loop that
/// cannot collect. The registry hands it a
/// copy of its arguments: re-entering the VM may reallocate the register
/// file, which would invalidate a borrowed argument slice.
pub type HigherOrderHandler =
    for<'gc> fn(&mut Cx<'gc>, &dyn ApplyContext, &[Value<'gc>]) -> Result<Value<'gc>, EvalError>;

/// What a resumable primitive asks of the machine running it.
///
/// A primitive that has to call a procedure the program gave it, and then
/// carry on with the result, cannot do the call itself from Rust: a
/// continuation captured inside the procedure cannot carry the Rust frame, so
/// re-entered after the primitive returned it has nothing to return into
/// (#471, #476–#478). So it hands the call to the machine instead — the VM
/// runs it in a stub frame, the tree-walker as a continuation — and is
/// resumed with the result, with the state it asked to keep. Nothing of the
/// primitive is on the Rust stack while the procedure runs.
///
/// A collection is the same shape ([`Step::Collect`], #639): a primitive
/// cannot collect from Rust, where the collector sees neither its frame nor
/// its caller's, so it asks the machine, which suspends the call where its
/// roots see everything and collects there.
///
/// A primitive builds its step in its context, of the context's values
/// (#706); the machine takes it as words as the context closes
/// ([`Step::tagged`], [`TaggedStep`]), and keeps them where its collector
/// sees them.
pub enum Step<'gc> {
    /// Finished, with this value.
    Done(Value<'gc>),
    /// Call `callee` with `args`; when it returns `v`, resume the primitive
    /// with `state` and `v`. `state` is whatever the rest of the primitive
    /// needs — a value the machine keeps where the collector sees it, and
    /// which a continuation captured in the call carries along.
    Call {
        callee: Value<'gc>,
        args: CallArgs<'gc>,
        state: Value<'gc>,
    },
    /// Evaluate the datum `expr` in `env`, as `eval` does, and resume the
    /// primitive with `state` and its value. The machine expands and runs it
    /// as its own code — the VM a closure over the compiled form, the
    /// tree-walker a CPS expression on the running trampoline — so a
    /// continuation captured in it carries the rest of the primitive, as one
    /// captured in a [`Step::Call`] does (#477).
    ///
    /// On the VM `env` must be a namespace, as for the backend's entries
    /// (#835): a frame answers an error naming its kind, before the datum is
    /// expanded, which a program's `guard` can catch, where the tree-walker
    /// evaluates in the frame by name (#853). `eval` and `load` name the
    /// environment of the specifier they are given, and `%parameterize-swap!`
    /// a fresh namespace, so a frame comes only from a host: in a specifier
    /// it made over one, or in its own primitive's step.
    Eval {
        expr: Value<'gc>,
        env: Rc<Environment>,
        state: Value<'gc>,
    },
    /// Run a collection of `kind` at this call, then resume the primitive
    /// with `state` and whether the collection ran (`#t`, or `#f` where it
    /// was posted instead). `(gc)` asks for one and is done when resumed;
    /// an open that ran out of descriptors asks for one and opens again
    /// when resumed (#607, `primitives/io/file.rs`), its file name kept in
    /// `state`, and `load` reads its file again the same way.
    ///
    /// The machine suspends the caller at the call's return pc, clears the
    /// register the call's value goes to (the VM's liveness maps keep a
    /// call's destination from the call on), and collects before the
    /// caller's next instruction: the VM in `resume_stub`'s frame, which
    /// holds `state`; the tree-walker at the top of its trampoline, under the
    /// primitive's `ResumePrimitive` continuation. Both go through
    /// `GcController::collect_at_call`, which collects only where a safe
    /// point may, in every GC mode; where collection is deferred (a nested
    /// loop, a library body loaded under a holder's guard) it posts the
    /// collection for the next safe point that may collect and counts it in
    /// `(gc-stats)`'s `deferred-collections`.
    ///
    /// To be called again, a primitive keeps what the retry needs in `state`
    /// and repeats its work in its resume half: the machine keeps none of the
    /// call's arguments (the VM clears the stub frame's argument registers,
    /// and the tree-walker's `ResumePrimitive` keeps only `state`). For
    /// #607's opens that is the one file name, which costs no allocation
    /// (`(patina internal io)`'s `call-with-*-file` keep their procedure
    /// too, in a pair, and `load` its environment). Allocating before the step can cross the collection
    /// trigger, and then the safe point before the collection runs one of
    /// its own first, so the call pays for two. Where the answer is `#f` —
    /// deferred, or no machine at all (`run_synchronously`, which posts it)
    /// — nothing was freed, and a retry fails as the first attempt did: the
    /// opens and `load` make it anyway, for the error it raises.
    Collect {
        kind: CollectKind,
        state: Value<'gc>,
    },
}

impl Step<'_> {
    /// This step as words, for the machine that takes it.
    pub fn tagged(self) -> TaggedStep {
        match self {
            Step::Done(value) => TaggedStep::Done(value.tagged()),
            Step::Call {
                callee,
                args,
                state,
            } => TaggedStep::Call {
                callee: callee.tagged(),
                args: args.iter().map(|arg| arg.tagged()).collect(),
                state: state.tagged(),
            },
            Step::Eval { expr, env, state } => TaggedStep::Eval {
                expr: expr.tagged(),
                env,
                state: state.tagged(),
            },
            Step::Collect { kind, state } => TaggedStep::Collect {
                kind,
                state: state.tagged(),
            },
        }
    }
}

/// One half of a resumable primitive, or a higher-order primitive, as the
/// registry hands it to a machine ([`ApplyContext::step_cx`]): run in a
/// context over its words, it answers its step as words.
pub type StepFn<'a> =
    &'a mut dyn for<'gc> FnMut(&mut Cx<'gc>, &[Value<'gc>]) -> Result<TaggedStep, EvalError>;

/// A [`Step`] as the machine takes it: its values as words, out of the
/// context the primitive ran in. The machine keeps them where its collector
/// sees them — the VM in `resume_stub`'s frame, the tree-walker in a
/// `ResumePrimitive` continuation — and each variant means what [`Step`]'s
/// does.
pub enum TaggedStep {
    Done(TaggedValue),
    Call {
        callee: TaggedValue,
        args: TaggedCallArgs,
        state: TaggedValue,
    },
    Eval {
        expr: TaggedValue,
        env: Rc<Environment>,
        state: TaggedValue,
    },
    Collect {
        kind: CollectKind,
        state: TaggedValue,
    },
}

/// The steps a built-in primitive can answer: [`Step`]'s four, and the ones
/// only a built-in makes, flat, so that each machine matches one type (#947,
/// `PRD/GC_PRD.md` DESIGN H.5).
///
/// Workspace-internal, outside the embedding promise. The owner ruled on
/// 2026-11-28 (#782, Q2 (b)) that [`Step`] and [`TaggedStep`] keep their four
/// cases, which a host may match exhaustively, and that a step only a
/// built-in takes lives in this superset, which the public types convert into
/// ([`From`]). A host cannot answer one: it registers only a
/// [`ResumableStart`] and a [`ResumableResume`], which answer a [`Step`].
/// The built-ins that answer one are kept in the registry's side table
/// ([`PrimitiveRegistry::register_builtin`]), not in a variant of
/// [`PrimitiveHandler`], and reach the machine through
/// [`ApplyContext::step_cx`] as every primitive's half does
/// (`builtin_step_cx`).
#[doc(hidden)]
pub enum BuiltinStep<'gc> {
    /// [`Step::Done`].
    Done(Value<'gc>),
    /// [`Step::Call`].
    Call {
        callee: Value<'gc>,
        args: CallArgs<'gc>,
        state: Value<'gc>,
    },
    /// [`Step::Eval`].
    Eval {
        expr: Value<'gc>,
        env: Rc<Environment>,
        state: Value<'gc>,
    },
    /// [`Step::Collect`].
    Collect {
        kind: CollectKind,
        state: Value<'gc>,
    },
    /// Load the library named `name`, a list of strings
    /// ([`library_name_value`]), then resume the primitive with `state` and
    /// the library, or the error its load failed with ([`LoadOutcome`]): the
    /// environment procedures' loads (#947).
    ///
    /// The machine runs the load from the primitive's stub frame, as it
    /// makes a [`Step::Call`]: the VM by `LoadLibraryAtCall` in
    /// `load_stub`'s frame, the tree-walker at the top of its trampoline
    /// under the primitive's `ResumePrimitive` continuation. Nothing of the
    /// primitive is on the Rust stack while the library's body runs; what it
    /// needs afterwards is `state`. On the VM the load runs with the
    /// dispatching loop's driver, which `LoadLibraryAtCall` lends it, and
    /// may collect (4e.8b, #948; `PRD/GC_PRD.md` §11.3); the tree-walker's
    /// load defers collection for good, as it did when the primitive loaded
    /// from Rust beneath its context (the owner's ruling of 2026-12-01 on
    /// #977's Q3).
    ///
    /// A failure reaches the primitive, so that a primitive for which the
    /// library is optional (`scheme-report-environment`'s `(scheme inexact)`
    /// and `(scheme complex)`) carries on without it. An escape out of the
    /// load, a continuation captured outside it invoked inside, is the
    /// machine's to unwind: the VM unwinds it without resuming the primitive,
    /// while the tree-walker, which runs the load on a nested trampoline,
    /// resumes the primitive with the sentinel, `EvalError::ContinuationEscape`
    /// with the value parked, which `environment` and the optional loads of
    /// `scheme-report-environment` answer unchanged.
    LoadLibrary { name: Value<'gc>, state: Value<'gc> },
}

impl<'gc> From<Step<'gc>> for BuiltinStep<'gc> {
    fn from(step: Step<'gc>) -> Self {
        match step {
            Step::Done(value) => BuiltinStep::Done(value),
            Step::Call {
                callee,
                args,
                state,
            } => BuiltinStep::Call {
                callee,
                args,
                state,
            },
            Step::Eval { expr, env, state } => BuiltinStep::Eval { expr, env, state },
            Step::Collect { kind, state } => BuiltinStep::Collect { kind, state },
        }
    }
}

impl BuiltinStep<'_> {
    /// This step as words, for the machine that takes it, as
    /// [`Step::tagged`].
    pub fn tagged(self) -> TaggedBuiltinStep {
        match self {
            BuiltinStep::Done(value) => TaggedBuiltinStep::Done(value.tagged()),
            BuiltinStep::Call {
                callee,
                args,
                state,
            } => TaggedBuiltinStep::Call {
                callee: callee.tagged(),
                args: args.iter().map(|arg| arg.tagged()).collect(),
                state: state.tagged(),
            },
            BuiltinStep::Eval { expr, env, state } => TaggedBuiltinStep::Eval {
                expr: expr.tagged(),
                env,
                state: state.tagged(),
            },
            BuiltinStep::Collect { kind, state } => TaggedBuiltinStep::Collect {
                at: AtCall::Asked(kind),
                state: state.tagged(),
            },
            BuiltinStep::LoadLibrary { name, state } => TaggedBuiltinStep::LoadLibrary {
                name: name.tagged(),
                state: state.tagged(),
            },
        }
    }
}

/// A [`BuiltinStep`] as the machine takes it, its values as words, as
/// [`TaggedStep`] is a [`Step`]'s: what every machine's dispatch of a
/// resumable primitive matches (#947). Workspace-internal, as
/// [`BuiltinStep`] is.
#[doc(hidden)]
pub enum TaggedBuiltinStep {
    Done(TaggedValue),
    Call {
        callee: TaggedValue,
        args: TaggedCallArgs,
        state: TaggedValue,
    },
    Eval {
        expr: TaggedValue,
        env: Rc<Environment>,
        state: TaggedValue,
    },
    /// A [`Step::Collect`], or a collection that a primitive which takes the
    /// context asks for before it does anything: a read of standard input
    /// that would wait (5e.6, #1057;
    /// [`Cx::idle_first`](patina_core::Cx::idle_first)), or a call about to
    /// make more than the heap has room for (5e.8;
    /// [`Cx::room_for`](patina_core::Cx::room_for)). The registry makes
    /// those of the primitive's answer ([`call_again_step`]).
    Collect {
        at: AtCall,
        state: TaggedValue,
    },
    LoadLibrary {
        name: TaggedValue,
        state: TaggedValue,
    },
}

impl From<TaggedStep> for TaggedBuiltinStep {
    fn from(step: TaggedStep) -> Self {
        match step {
            TaggedStep::Done(value) => TaggedBuiltinStep::Done(value),
            TaggedStep::Call {
                callee,
                args,
                state,
            } => TaggedBuiltinStep::Call {
                callee,
                args,
                state,
            },
            TaggedStep::Eval { expr, env, state } => TaggedBuiltinStep::Eval { expr, env, state },
            TaggedStep::Collect { kind, state } => TaggedBuiltinStep::Collect {
                at: AtCall::Asked(kind),
                state,
            },
        }
    }
}

/// What a [`BuiltinStep::LoadLibrary`] answers the primitive: the library,
/// or the error its load failed with.
#[doc(hidden)]
pub type LoadOutcome = Result<Rc<Library>, EvalError>;

/// A built-in resumable primitive's first half ([`BuiltinStep`]): as a
/// [`ResumableStart`], answering the superset.
#[doc(hidden)]
pub type BuiltinStart = for<'gc> fn(
    &mut Cx<'gc>,
    &dyn ApplyContext,
    &[Value<'gc>],
) -> Result<BuiltinStep<'gc>, EvalError>;

/// A built-in resumable primitive's continuation after a
/// [`BuiltinStep::LoadLibrary`]: the `state` it kept, and the load's
/// [`LoadOutcome`].
#[doc(hidden)]
pub type LoadedResume = for<'gc> fn(
    &mut Cx<'gc>,
    &dyn ApplyContext,
    Value<'gc>,
    LoadOutcome,
) -> Result<BuiltinStep<'gc>, EvalError>;

/// A built-in resumable primitive's halves, in the registry's side table
/// ([`PrimitiveRegistry::register_builtin`]).
#[derive(Clone, Copy)]
struct Builtin {
    start: BuiltinStart,
    loaded: LoadedResume,
}

/// A library's name as [`BuiltinStep::LoadLibrary`] carries it: a list of
/// strings, which [`library_name_of`] reads back with no conversion, as a
/// name's parts may be numbers (`(srfi 1)`).
#[doc(hidden)]
pub fn library_name_value<'gc>(cx: &mut Cx<'gc>, name: &[String]) -> Value<'gc> {
    let parts: Vec<Value<'gc>> = name
        .iter()
        .map(|part| cx.alloc_string(part.clone()))
        .collect();
    cx.list_from_iter(parts)
}

/// The library name a [`BuiltinStep::LoadLibrary`] carries, read by the
/// machine that runs the load ([`library_name_value`]).
#[doc(hidden)]
pub fn library_name_of(heap: &Heap, name: TaggedValue) -> Option<Vec<String>> {
    heap.list_to_vec(name)?
        .into_iter()
        .map(|part| heap.get_string_contents(part))
        .collect()
}

/// [`library_name_of`] in a context, for a load run beneath one.
fn library_name_in<'gc>(cx: &Cx<'gc>, name: Value<'gc>) -> Option<Vec<String>> {
    cx.list_to_vec(name)?
        .into_iter()
        .map(|part| cx.get_string_contents(part))
        .collect()
}

/// A built-in's half as [`builtin_step_cx`] runs it: [`StepFn`], answering
/// the superset.
type BuiltinStepFn<'a> =
    &'a mut dyn for<'gc> FnMut(&mut Cx<'gc>, &[Value<'gc>]) -> Result<TaggedBuiltinStep, EvalError>;

/// Run `step`, a built-in's half, in a context the machine makes for it, and
/// answer its [`TaggedBuiltinStep`]: through [`ApplyContext::step_cx`], as
/// every primitive's half runs, whose own answer is a placeholder the step
/// replaces (Q2 (b), #947). The step leaves the context as words, as a
/// [`TaggedStep`] does, and the machine keeps them where its collector sees
/// them before its next safe point.
fn builtin_step_cx(
    ctx: &dyn ApplyContext,
    args: &[TaggedValue],
    step: BuiltinStepFn<'_>,
) -> Result<TaggedBuiltinStep, EvalError> {
    let mut answered = None;
    ctx.step_cx(args, &mut |cx, args| {
        answered = Some(step(cx, args)?);
        Ok(TaggedStep::Done(TaggedValue::UNSPECIFIED))
    })?;
    answered.ok_or_else(|| {
        EvalError::InternalError("a built-in primitive's half answered no step".into())
    })
}

/// The handler a built-in resumable primitive's [`PrimitiveFn`] carries: the
/// registry runs the primitive from its side table, so this runs only for a
/// caller that took the handler out of the entry, which no machine does.
fn builtin_only_start<'gc>(
    _cx: &mut Cx<'gc>,
    _ctx: &dyn ApplyContext,
    _args: &[Value<'gc>],
) -> Result<Step<'gc>, EvalError> {
    Err(EvalError::InternalError(
        "a built-in primitive runs only through its registry".into(),
    ))
}

/// [`builtin_only_start`]'s resume.
fn builtin_only_resume<'gc>(
    _cx: &mut Cx<'gc>,
    _ctx: &dyn ApplyContext,
    _state: Value<'gc>,
    _result: Value<'gc>,
) -> Result<Step<'gc>, EvalError> {
    Err(EvalError::InternalError(
        "a built-in primitive runs only through its registry".into(),
    ))
}

/// A resume that is done with what the call returned: the second half of a
/// primitive that makes one call and answers its value.
pub fn done_with_result<'gc>(
    _cx: &mut Cx<'gc>,
    _ctx: &dyn ApplyContext,
    _state: Value<'gc>,
    result: Value<'gc>,
) -> Result<Step<'gc>, EvalError> {
    Ok(Step::Done(result))
}

/// The arguments of a [`Step::Call`]: held inline up to three, which covers
/// every call a resumable primitive makes, so asking for one allocates
/// nothing.
pub type CallArgs<'gc> = smallvec::SmallVec<[Value<'gc>; 3]>;

/// [`CallArgs`] as words, in a [`TaggedStep`].
pub type TaggedCallArgs = smallvec::SmallVec<[TaggedValue; 3]>;

/// A resumable primitive's first half: its arguments in, a [`Step`] out. It
/// takes the context (#706), and the machine's [`ApplyContext`] beside it,
/// which `load` asks for the interaction environment.
pub type ResumableStart =
    for<'gc> fn(&mut Cx<'gc>, &dyn ApplyContext, &[Value<'gc>]) -> Result<Step<'gc>, EvalError>;

/// A resumable primitive's continuation: the `state` its last [`Step::Call`]
/// asked to keep, and what the call returned.
pub type ResumableResume = for<'gc> fn(
    &mut Cx<'gc>,
    &dyn ApplyContext,
    Value<'gc>,
    Value<'gc>,
) -> Result<Step<'gc>, EvalError>;

/// Handler variant for a primitive
pub enum PrimitiveHandler {
    /// Takes the context (#706): every primitive that calls nothing back.
    Cx(CxHandler),
    /// Higher-order: takes the context, and calls back through the
    /// `ApplyContext` beside it ([`HigherOrderHandler`]).
    HigherOrder(HigherOrderHandler),
    /// Calls a procedure and carries on with the result through the machine,
    /// not from Rust ([`Step`]).
    Resumable {
        start: ResumableStart,
        resume: ResumableResume,
    },
}

/// Run a resumable primitive's calls from Rust, for a caller that has no
/// machine to hand them to. What every call site did before [`Step`]
/// existed, and still right wherever no continuation can be captured in the
/// call; the machines take the other route.
fn run_synchronously(
    ctx: &dyn ApplyContext,
    mut step: TaggedBuiltinStep,
    resume: Resume,
) -> Result<TaggedValue, EvalError> {
    loop {
        match step {
            TaggedBuiltinStep::Done(value) => return Ok(value),
            TaggedBuiltinStep::Call {
                callee,
                args,
                state,
            } => {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "[guarded] holds `state`, the value the primitive kept (a converter, \
                              a parameter, `load`'s remaining forms), across the call, and the \
                              caller holds the primitive's arguments; `resume` reads `state` \
                              afterwards. Both machines start a resumable primitive themselves \
                              (the VM's `start_resumable`, the tree-walker's \
                              `apply_other_primitive`), so this runs only for a context with no \
                              machine: the tree-walker's detached `ApplyContext for Evaluator`, \
                              whose `apply_proc` holds `GcDeferGuard::holding`, so the call cannot \
                              collect; an embedder's own context must defer likewise \
                              (docs/GC_DESIGN.md §7)"
                )]
                let result = ctx.apply_proc(callee, args.into_vec())?;
                step = resume.with_result(ctx, state, result)?;
            }
            TaggedBuiltinStep::Eval { expr, env, state } => {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "[guarded] holds `state` and the environment `env` across the \
                              evaluation, as the `Step::Call` arm above holds `state`, and \
                              deferred for the same reason: no machine reaches this loop, and the \
                              detached context's `eval_expr` holds `GcDeferGuard::holding`"
                )]
                let result = ctx.eval_expr(expr, &env)?;
                step = resume.with_result(ctx, state, result)?;
            }
            TaggedBuiltinStep::Collect { at: _, state } => {
                // No machine, so no roots to collect with: posted for the
                // next safe point that may collect, as where a machine's
                // collection is deferred (`Cx::defer_collection`), from the
                // context the primitive resumes in.
                step = match resume {
                    Resume::Public(resume) => ctx
                        .step_cx(&[state, TaggedValue::FALSE], &mut |cx, words| {
                            cx.defer_collection();
                            resume(cx, ctx, words[0], words[1]).map(Step::tagged)
                        })?
                        .into(),
                    Resume::Builtin(_) => return Err(not_after_a_load()),
                };
            }
            TaggedBuiltinStep::LoadLibrary { name, state } => {
                // No machine to run the load from a frame of its own: the
                // load runs beneath the context the primitive resumes in, as
                // every load of the environment procedures did before #947,
                // and the detached context's `load_scheme_library` defers it
                // as a holder (`GcDeferGuard::holding`), as its `apply_proc`
                // defers a call.
                let Resume::Builtin(loaded) = resume else {
                    return Err(not_after_a_load());
                };
                step = builtin_step_cx(ctx, &[state, name], &mut |cx, words| {
                    let name = library_name_in(cx, words[1])
                        .ok_or_else(|| EvalError::InternalError("a load lost its name".into()))?;
                    let outcome = ctx.load_scheme_library(cx, &name);
                    loaded(cx, ctx, words[0], outcome).map(BuiltinStep::tagged)
                })?;
            }
        }
    }
}

/// What resumes a primitive [`run_synchronously`] runs: a host's or
/// built-in's [`ResumableResume`], or a built-in's [`LoadedResume`].
#[derive(Clone, Copy)]
enum Resume {
    Public(ResumableResume),
    Builtin(LoadedResume),
}

impl Resume {
    /// Resume with what a call or an evaluation returned.
    fn with_result(
        self,
        ctx: &dyn ApplyContext,
        state: TaggedValue,
        result: TaggedValue,
    ) -> Result<TaggedBuiltinStep, EvalError> {
        match self {
            Resume::Public(resume) => resume_in(ctx, resume, state, result),
            Resume::Builtin(_) => Err(not_after_a_load()),
        }
    }
}

/// A built-in in the side table asked for a step other than a load, or a
/// primitive was resumed after a load it did not ask for: no built-in does
/// either.
fn not_after_a_load() -> EvalError {
    EvalError::InternalError("a built-in primitive resumes only after a load".into())
}

/// Start a resumable primitive on `args`, in a context the machine makes for
/// it ([`ApplyContext::step_cx`]): its step, as words.
fn start_in(
    ctx: &dyn ApplyContext,
    start: ResumableStart,
    args: &[TaggedValue],
) -> Result<TaggedBuiltinStep, EvalError> {
    ctx.step_cx(args, &mut |cx, args| start(cx, ctx, args).map(Step::tagged))
        .map(Into::into)
}

/// Start a built-in resumable primitive on `args`, as [`start_in`] starts a
/// host's, through [`builtin_step_cx`].
fn start_builtin_in(
    ctx: &dyn ApplyContext,
    builtin: Builtin,
    args: &[TaggedValue],
) -> Result<TaggedBuiltinStep, EvalError> {
    builtin_step_cx(ctx, args, &mut |cx, args| {
        (builtin.start)(cx, ctx, args).map(BuiltinStep::tagged)
    })
}

/// Call a primitive that takes the context on `args`, for a caller with no
/// machine to suspend its call: one told that a collection should come first
/// ([`Cx::idle_first`], [`Cx::room_for`]) goes ahead without.
fn call_here(
    ctx: &dyn ApplyContext,
    handler: CxHandler,
    args: &[TaggedValue],
) -> Result<TaggedValue, EvalError> {
    /// Apart, so that a call that succeeds does not pay for telling the
    /// errors apart.
    #[cold]
    fn failed(
        ctx: &dyn ApplyContext,
        handler: CxHandler,
        args: &[TaggedValue],
        error: EvalError,
    ) -> Result<TaggedValue, EvalError> {
        match error {
            EvalError::ContinuationEscape => call_here(ctx, handler, args),
            error => Err(error),
        }
    }
    match ctx.call_cx(handler, args) {
        Ok(value) => Ok(value),
        Err(error) => failed(ctx, handler, args, error),
    }
}

/// The step of a primitive that takes the context and answered
/// `EvalError::ContinuationEscape`, having been told that a collection should
/// come first ([`Cx::idle_first`], [`Cx::room_for`]): that collection, and
/// then the call again ([`PrimitiveRegistry::resume`]), whose arguments are
/// the step's state, as a list.
#[doc(hidden)]
pub fn call_again_step(
    ctx: &dyn ApplyContext,
    args: &[TaggedValue],
) -> Result<TaggedBuiltinStep, EvalError> {
    let mut at = AtCall::Idle;
    let state = ctx.step_cx(args, &mut |cx, args| {
        at = cx.asked_at_call();
        let list = cx.list_from_iter(args.iter().copied());
        Ok(TaggedStep::Done(list.tagged()))
    })?;
    match state {
        TaggedStep::Done(state) => Ok(TaggedBuiltinStep::Collect { at, state }),
        _ => unreachable!("the closure answers its list"),
    }
}

/// Call a primitive again on the arguments [`call_again_step`] listed.
fn call_again(
    ctx: &dyn ApplyContext,
    handler: CxHandler,
    state: TaggedValue,
) -> Result<TaggedBuiltinStep, EvalError> {
    let mut again = None;
    let step = ctx.step_cx(&[state], &mut |cx, words| {
        let args = cx
            .list_to_vec(words[0])
            .ok_or_else(|| EvalError::InternalError("a call lost its arguments".into()))?;
        let value = match handler(cx, &args) {
            // A read had its idle collection, and now wants room; or in a
            // check build, room again.
            Err(EvalError::ContinuationEscape) => {
                again = Some(cx.asked_at_call());
                Value::UNSPECIFIED
            }
            answer => answer?,
        };
        Ok(TaggedStep::Done(value.tagged()))
    })?;
    Ok(match again {
        Some(at) => TaggedBuiltinStep::Collect { at, state },
        None => step.into(),
    })
}

/// Call a higher-order primitive on `args`, in a context the machine makes
/// for it ([`ApplyContext::step_cx`]), as the step that is done with its
/// value. `args` is the registry's own copy, which a call back cannot move.
fn call_higher_order(
    ctx: &dyn ApplyContext,
    handler: HigherOrderHandler,
    args: Vec<TaggedValue>,
) -> Result<TaggedValue, EvalError> {
    let step = ctx.step_cx(&args, &mut |cx, args| {
        handler(cx, ctx, args).map(|value| TaggedStep::Done(value.tagged()))
    })?;
    match step {
        TaggedStep::Done(value) => Ok(value),
        _ => Err(EvalError::InternalError(
            "a higher-order primitive answered a step".into(),
        )),
    }
}

/// Resume a resumable primitive with the `state` it kept and the `result` of
/// what it asked for, in a context the machine makes for it.
fn resume_in(
    ctx: &dyn ApplyContext,
    resume: ResumableResume,
    state: TaggedValue,
    result: TaggedValue,
) -> Result<TaggedBuiltinStep, EvalError> {
    ctx.step_cx(&[state, result], &mut |cx, words| {
        resume(cx, ctx, words[0], words[1]).map(Step::tagged)
    })
    .map(Into::into)
}

/// Resume a built-in resumable primitive after its load, with the `state` it
/// kept and the load's `outcome`, in a context the machine makes for it.
fn resume_loaded_in(
    ctx: &dyn ApplyContext,
    loaded: LoadedResume,
    state: TaggedValue,
    outcome: LoadOutcome,
) -> Result<TaggedBuiltinStep, EvalError> {
    let mut outcome = Some(outcome);
    builtin_step_cx(ctx, &[state], &mut |cx, words| {
        let outcome = outcome
            .take()
            .ok_or_else(|| EvalError::InternalError("a load resumed twice".into()))?;
        loaded(cx, ctx, words[0], outcome).map(BuiltinStep::tagged)
    })
}

/// Handler-side exact-arity check: the standard `WrongArity` error every
/// hand-rolled handler produces. (Registry dispatch also checks the declared
/// `Arity` up front via `PrimitiveFn::check_arity`; handlers keep their own
/// check so they stay correct when called directly.)
pub(crate) fn expect_arity<T>(args: &[T], n: usize) -> Result<(), EvalError> {
    if args.len() != n {
        return Err(EvalError::WrongArity {
            expected: n.to_string(),
            actual: args.len(),
        });
    }
    Ok(())
}

// C11 (`PRD/GC_PRD.md` §18.6): the registry is `Send + Sync`, entries of fn
// pointers and names, so under `threaded` one registry can serve every
// carrier. What holds one today does not need it to be: the VM's `Rc`, and the
// index each procedure caches in a `Cell`.
const _: () = {
    const fn send_and_sync<T: Send + Sync>() {}
    send_and_sync::<PrimitiveRegistry>();
};

/// A machine a host registers its primitives in (#710): both backends are
/// one, and `Interpreter::register_primitive` asks for one.
pub trait HostPrimitives {
    /// Add `primitive` to the machine's registry, and export it from the
    /// host library `library`, whose name `primitive.library` is, joined with
    /// dots: a program reaches it by importing that library. Between
    /// evaluations only.
    fn register_host_primitive(
        &mut self,
        library: &[String],
        primitive: PrimitiveFn,
    ) -> Result<(), patina_runtime::RegisterError>;
}

/// The helper class a primitive declares for the JIT (`PRD/GC_PRD.md`
/// §11.5, decision 13): whether it may block. The machines read it of a
/// primitive that takes the context, whose call they may then have to
/// suspend ([`PrimitiveRegistry::may_suspend`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrimClass {
    /// Never blocks. Its context can neither collect nor call Scheme, so a
    /// `Leaf` may still allocate: the JIT treats every host primitive as
    /// allocating, whatever its class.
    Leaf,
    /// May block, or calls back into the program: a resumable primitive
    /// always is one.
    Transfer,
}

pub struct PrimitiveFn {
    /// The library's name as [`library_key`](patina_core::procedure::library_key)
    /// writes it, `scheme.base` for `(scheme base)`.
    pub library: &'static str,
    pub name: &'static str,
    pub arity: Arity,
    #[allow(dead_code)]
    pub help: &'static str,
    pub handler: PrimitiveHandler,
    /// The class a host declared at registration (#710); a built-in
    /// primitive's follows from its handler ([`PrimitiveFn::class`]).
    pub declared_class: Option<PrimClass>,
    /// Whether it may make something large, and asks for the room first
    /// ([`PrimitiveFn::sized`]).
    #[doc(hidden)]
    pub asks_room: bool,
}

impl PrimitiveFn {
    /// A primitive that takes the context ([`CxHandler`], #706).
    pub fn new_cx(
        library: &'static str,
        name: &'static str,
        arity: Arity,
        help: &'static str,
        handler: CxHandler,
    ) -> Self {
        PrimitiveFn {
            library,
            name,
            arity,
            help,
            handler: PrimitiveHandler::Cx(handler),
            declared_class: None,
            asks_room: false,
        }
    }

    pub fn new_higher_order(
        library: &'static str,
        name: &'static str,
        arity: Arity,
        help: &'static str,
        handler: HigherOrderHandler,
    ) -> Self {
        PrimitiveFn {
            library,
            name,
            arity,
            help,
            handler: PrimitiveHandler::HigherOrder(handler),
            declared_class: None,
            asks_room: false,
        }
    }

    /// A primitive that calls a procedure by asking the machine to (see
    /// [`Step`]): `start` runs on the arguments, and `resume` each time a call
    /// it asked for returns.
    pub fn new_resumable(
        library: &'static str,
        name: &'static str,
        arity: Arity,
        help: &'static str,
        start: ResumableStart,
        resume: ResumableResume,
    ) -> Self {
        PrimitiveFn {
            library,
            name,
            arity,
            help,
            handler: PrimitiveHandler::Resumable { start, resume },
            declared_class: None,
            asks_room: false,
        }
    }

    /// This primitive with the class a host declared (#710).
    pub fn with_class(mut self, class: PrimClass) -> Self {
        self.declared_class = Some(class);
        self
    }

    /// This primitive, which takes the context, as one that may make
    /// something as large as the program asks, and first asks whether a
    /// collection should make the room (5e.8, #1057;
    /// [`Cx::room_for`](patina_core::Cx::room_for)). A machine may then
    /// have to suspend its call. It stays a [`PrimClass::Leaf`]: that call
    /// has done nothing yet, and is made again (`PRD/GC_PRD.md` §8, step 6).
    #[doc(hidden)]
    pub fn sized(mut self) -> Self {
        self.asks_room = true;
        self
    }

    /// The primitive's helper class: the one a host declared, or for a
    /// built-in primitive, until stage 6, what its handler says. One that
    /// takes the context cannot run Scheme or collect, so it is a `Leaf`;
    /// one that calls back is a `Transfer`.
    pub fn class(&self) -> PrimClass {
        self.declared_class.unwrap_or(match self.handler {
            PrimitiveHandler::Cx(_) => PrimClass::Leaf,
            PrimitiveHandler::HigherOrder(_) | PrimitiveHandler::Resumable { .. } => {
                PrimClass::Transfer
            }
        })
    }

    pub fn qualified_name(&self) -> String {
        format!("{}/{}", self.library, self.name)
    }

    pub fn check_arity(&self, arg_count: usize) -> Result<(), EvalError> {
        match self.arity {
            Arity::Exact(n) => {
                if arg_count != n {
                    return Err(EvalError::InvalidSyntax(format!(
                        "{} expects exactly {} arguments, got {}",
                        self.name, n, arg_count
                    )));
                }
            }
            Arity::Min(n) => {
                if arg_count < n {
                    return Err(EvalError::InvalidSyntax(format!(
                        "{} expects at least {} arguments, got {}",
                        self.name, n, arg_count
                    )));
                }
            }
            Arity::Range(min, max) => {
                if arg_count < min || arg_count > max {
                    return Err(EvalError::InvalidSyntax(format!(
                        "{} expects {}-{} arguments, got {}",
                        self.name, min, max, arg_count
                    )));
                }
            }
        }
        Ok(())
    }
}

/// Primitive storage is index-addressable: entries live in a `Vec` and the
/// name maps only translate names to indices. Hot call paths cache the index
/// (see `Procedure::Primitive::registry_index`) so they dispatch with a
/// bounds-checked array access instead of hashing the qualified name on
/// every call. Indices are stable: registration only appends or replaces in
/// place, never removes or reorders.
pub struct PrimitiveRegistry {
    entries: Vec<PrimitiveFn>,
    by_qualified: HashMap<String, usize>,
    name_index: HashMap<&'static str, usize>,
    /// The side table of built-in resumable primitives, by index: those that
    /// answer a [`BuiltinStep`] (#947, Q2 (b)). Only as long as the highest
    /// index registered there, so a lookup past it is one bounds check.
    builtins: Vec<Option<Builtin>>,
}

impl PrimitiveRegistry {
    pub fn new() -> Self {
        PrimitiveRegistry {
            entries: Vec::new(),
            by_qualified: HashMap::new(),
            name_index: HashMap::new(),
            builtins: Vec::new(),
        }
    }

    /// Register `primitive`, answering its index: a new one is appended,
    /// and one of a name already registered replaces that entry in place.
    pub fn register(&mut self, primitive: PrimitiveFn) -> usize {
        let qualified_name = primitive.qualified_name();
        let index = match self.by_qualified.get(&qualified_name) {
            Some(&existing) => {
                self.entries[existing] = primitive;
                existing
            }
            None => {
                self.entries.push(primitive);
                let index = self.entries.len() - 1;
                self.by_qualified.insert(qualified_name, index);
                index
            }
        };
        self.name_index
            .entry(self.entries[index].name)
            .or_insert(index);
        // A primitive that replaces a built-in in place is not one.
        if let Some(builtin) = self.builtins.get_mut(index) {
            *builtin = None;
        }
        index
    }

    /// Register a built-in resumable primitive, one that answers a
    /// [`BuiltinStep`] (#947): its entry, whose handler only marks it
    /// resumable for the machines' dispatch, and its halves in the side
    /// table, from which every dispatch below runs it. Workspace-internal:
    /// what a host registers answers a [`Step`] (Q2 (b) on #782).
    #[doc(hidden)]
    pub fn register_builtin(
        &mut self,
        library: &'static str,
        name: &'static str,
        arity: Arity,
        help: &'static str,
        start: BuiltinStart,
        loaded: LoadedResume,
    ) -> usize {
        let index = self.register(PrimitiveFn::new_resumable(
            library,
            name,
            arity,
            help,
            builtin_only_start,
            builtin_only_resume,
        ));
        if self.builtins.len() <= index {
            self.builtins.resize(index + 1, None);
        }
        self.builtins[index] = Some(Builtin { start, loaded });
        index
    }

    /// The side table's entry for `index`, if the primitive there is a
    /// built-in that answers a [`BuiltinStep`].
    #[inline]
    fn builtin(&self, index: usize) -> Option<Builtin> {
        self.builtins.get(index).copied().flatten()
    }

    pub fn get(&self, qualified_name: &str) -> Option<&PrimitiveFn> {
        self.by_qualified
            .get(qualified_name)
            .map(|&i| &self.entries[i])
    }

    pub fn get_by_name(&self, name: &str) -> Option<&PrimitiveFn> {
        self.name_index.get(name).map(|&i| &self.entries[i])
    }

    pub fn get_from_library(&self, library: &str, name: &str) -> Option<&PrimitiveFn> {
        let qualified = format!("{}/{}", library, name);
        self.get(&qualified)
    }

    pub fn get_library_primitives(&self, library: &str) -> impl Iterator<Item = &PrimitiveFn> {
        self.entries.iter().filter(move |pf| pf.library == library)
    }

    pub fn contains(&self, qualified_name: &str) -> bool {
        self.by_qualified.contains_key(qualified_name)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn list_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.by_qualified.keys().map(|s| s.as_str()).collect();
        names.sort();
        names
    }

    pub fn primitives(&self) -> impl Iterator<Item = &PrimitiveFn> {
        self.entries.iter()
    }

    /// Iterate primitives together with their stable registry index
    pub fn primitives_indexed(&self) -> impl Iterator<Item = (usize, &PrimitiveFn)> {
        self.entries.iter().enumerate()
    }

    /// Look up the stable index for a qualified name, falling back to the
    /// short name (the part after '/') like `apply_tagged` does
    pub fn resolve_index(&self, qualified_name: &str) -> Option<usize> {
        if let Some(&i) = self.by_qualified.get(qualified_name) {
            return Some(i);
        }
        let name = match qualified_name.split_once('/') {
            Some((_, n)) => n,
            None => qualified_name,
        };
        self.name_index.get(name).copied()
    }

    /// Get a primitive by its stable registry index
    pub fn get_by_index(&self, index: usize) -> Option<&PrimitiveFn> {
        self.entries.get(index)
    }

    /// Resolve a primitive's index through its cache slot (the one stored on
    /// `Procedure::Primitive`), filling the slot on first use so the
    /// name-hash fallback runs at most once per procedure. Every dispatch or
    /// lookup site that holds a `Procedure::Primitive` should go through
    /// this rather than re-deriving the get-or-resolve dance.
    pub fn resolve_index_cached(
        &self,
        qualified_name: &str,
        index_cache: &Cell<Option<usize>>,
    ) -> Option<usize> {
        match index_cache.get() {
            Some(i) => Some(i),
            None => {
                let i = self.resolve_index(qualified_name)?;
                index_cache.set(Some(i));
                Some(i)
            }
        }
    }

    fn entry(&self, index: usize) -> Result<&PrimitiveFn, EvalError> {
        self.entries
            .get(index)
            .ok_or_else(|| EvalError::InternalError(format!("invalid primitive index {}", index)))
    }

    /// Apply a primitive by its stable registry index — the hot dispatch
    /// path, no name hashing involved. Borrows the arguments; the
    /// higher-order tier copies them into an owned Vec at this boundary.
    pub fn apply_by_index(
        &self,
        index: usize,
        args: &[TaggedValue],
        ctx: &dyn ApplyContext,
    ) -> Result<TaggedValue, EvalError> {
        let primitive = self.entry(index)?;
        primitive.check_arity(args.len())?;
        match &primitive.handler {
            PrimitiveHandler::Cx(h) => call_here(ctx, *h, args),
            PrimitiveHandler::HigherOrder(h) => call_higher_order(ctx, *h, args.to_vec()),
            #[expect(
                clippy::disallowed_methods,
                reason = "[guarded] holds `args`, the primitive's arguments, across its calls. A \
                          machine never comes here for a resumable primitive (the VM's \
                          `start_resumable`, the tree-walker's `apply_other_primitive` start it \
                          themselves), so `ctx` is the tree-walker's detached `ApplyContext for \
                          Evaluator`, whose methods defer each call as a holder, or an embedder's \
                          own: see `run_synchronously`"
            )]
            PrimitiveHandler::Resumable { start, resume } => match self.builtin(index) {
                Some(builtin) => run_synchronously(
                    ctx,
                    start_builtin_in(ctx, builtin, args)?,
                    Resume::Builtin(builtin.loaded),
                ),
                None => {
                    run_synchronously(ctx, start_in(ctx, *start, args)?, Resume::Public(*resume))
                }
            },
        }
    }

    /// `apply_by_index` for callers that own their argument vector: the
    /// higher-order tier takes the Vec by move instead of re-copying it.
    pub fn apply_by_index_owned(
        &self,
        index: usize,
        args: Vec<TaggedValue>,
        ctx: &dyn ApplyContext,
    ) -> Result<TaggedValue, EvalError> {
        let primitive = self.entry(index)?;
        primitive.check_arity(args.len())?;
        match &primitive.handler {
            PrimitiveHandler::Cx(h) => call_here(ctx, *h, &args),
            PrimitiveHandler::HigherOrder(h) => call_higher_order(ctx, *h, args),
            #[expect(
                clippy::disallowed_methods,
                reason = "[guarded] holds `args`, the primitive's arguments, across its calls. \
                          Reached only as in `apply_by_index`: never by a machine, so `ctx` is the \
                          detached `ApplyContext for Evaluator`, whose methods defer each call as \
                          a holder, or an embedder's own: see `run_synchronously`"
            )]
            PrimitiveHandler::Resumable { start, resume } => match self.builtin(index) {
                Some(builtin) => run_synchronously(
                    ctx,
                    start_builtin_in(ctx, builtin, &args)?,
                    Resume::Builtin(builtin.loaded),
                ),
                None => {
                    run_synchronously(ctx, start_in(ctx, *start, &args)?, Resume::Public(*resume))
                }
            },
        }
    }

    /// The handler of the primitive at `index`, if it takes the context —
    /// for a machine that calls it itself, with no [`ApplyContext`] and no
    /// [`Step`] between, since it cannot call back (#706). `None` for any
    /// other kind, which [`Self::start`] dispatches. The caller checks the
    /// arity first ([`Self::check_arity`]), and makes [`call_again_step`] of
    /// an `EvalError::ContinuationEscape`, from a call that a collection
    /// should come before (5e.6, 5e.8, #1057).
    #[inline]
    pub fn cx_handler(&self, index: usize) -> Option<CxHandler> {
        match self.entries.get(index)?.handler {
            PrimitiveHandler::Cx(handler) => Some(handler),
            _ => None,
        }
    }

    /// The handler of the primitive at `index`, if compiled code may call it
    /// with `count` arguments (#1441): it takes the context and as many
    /// arguments, and never has to wait ([`PrimClass::Leaf`]).
    #[doc(hidden)]
    pub fn leaf(&self, index: usize, count: usize) -> Option<CxHandler> {
        let primitive = self.entries.get(index)?;
        let leaf = primitive.class() == PrimClass::Leaf && primitive.check_arity(count).is_ok();
        self.cx_handler(index).filter(|_| leaf)
    }

    /// Check `arg_count` against the arity of the primitive at `index`, as
    /// every dispatch does before it calls the handler.
    pub fn check_arity(&self, index: usize, arg_count: usize) -> Result<(), EvalError> {
        self.entry(index)?.check_arity(arg_count)
    }

    /// The resumable primitive at `index`'s two halves, if it is one — for a
    /// machine that runs its calls itself rather than through
    /// [`Self::apply_by_index`]. A built-in that answers a [`BuiltinStep`]
    /// has none to hand out, since its halves run only through the registry
    /// ([`Self::start`], [`Self::resume_loaded`]): it answers `None`, and
    /// [`Self::may_suspend`] says it is resumable.
    pub fn resumable(&self, index: usize) -> Option<(ResumableStart, ResumableResume)> {
        if self.builtin(index).is_some() {
            return None;
        }
        match &self.entries.get(index)?.handler {
            PrimitiveHandler::Resumable { start, resume } => Some((*start, *resume)),
            _ => None,
        }
    }

    /// Whether the machine may have to suspend a call of the primitive at
    /// `index`: a resumable one, a host's or a built-in's, or one that takes
    /// the context and may block: a read, which can ask for an idle
    /// collection first (5e.6, #1057), or one that can make something large,
    /// which can ask for the room (5e.8). What a machine's dispatch asks before
    /// it takes the primitive's steps through [`Self::start`] (#947).
    #[doc(hidden)]
    pub fn may_suspend(&self, index: usize) -> bool {
        self.entries
            .get(index)
            .is_some_and(|entry| match entry.handler {
                PrimitiveHandler::Resumable { .. } => true,
                PrimitiveHandler::Cx(_) => entry.asks_room || entry.class() == PrimClass::Transfer,
                PrimitiveHandler::HigherOrder(_) => false,
            })
    }

    /// Apply the primitive at `index` as a machine that makes a resumable
    /// primitive's calls itself: a resumable one's first step, and any
    /// other's value as [`TaggedBuiltinStep::Done`] — so one dispatch serves
    /// both, where [`Self::apply_by_index`] would run the calls from Rust.
    /// A built-in's step can be one only a built-in takes ([`BuiltinStep`]);
    /// a host's is a [`Step`], converted.
    pub fn start(
        &self,
        index: usize,
        args: &[TaggedValue],
        ctx: &dyn ApplyContext,
    ) -> Result<TaggedBuiltinStep, EvalError> {
        let primitive = self.entry(index)?;
        primitive.check_arity(args.len())?;
        match &primitive.handler {
            PrimitiveHandler::Cx(h) => match ctx.call_cx(*h, args) {
                Err(EvalError::ContinuationEscape) => call_again_step(ctx, args),
                answer => answer.map(TaggedBuiltinStep::Done),
            },
            PrimitiveHandler::HigherOrder(h) => {
                call_higher_order(ctx, *h, args.to_vec()).map(TaggedBuiltinStep::Done)
            }
            PrimitiveHandler::Resumable { start, .. } => match self.builtin(index) {
                Some(builtin) => start_builtin_in(ctx, builtin, args),
                None => start_in(ctx, *start, args),
            },
        }
    }

    /// Resume the resumable primitive at `index` with the state its last
    /// call kept and what that call returned; or call one that takes the
    /// context again, after the collection it asked for ([`call_again_step`]).
    pub fn resume(
        &self,
        index: usize,
        state: TaggedValue,
        result: TaggedValue,
        ctx: &dyn ApplyContext,
    ) -> Result<TaggedBuiltinStep, EvalError> {
        if self.builtin(index).is_some() {
            return Err(not_after_a_load());
        }
        match &self.entry(index)?.handler {
            PrimitiveHandler::Resumable { resume, .. } => resume_in(ctx, *resume, state, result),
            PrimitiveHandler::Cx(handler) => call_again(ctx, *handler, state),
            _ => Err(EvalError::InternalError(format!(
                "primitive {index} is not resumable"
            ))),
        }
    }

    /// Resume the built-in resumable primitive at `index` after the load its
    /// last step asked for ([`BuiltinStep::LoadLibrary`]), with the state it
    /// kept and the load's outcome.
    #[doc(hidden)]
    pub fn resume_loaded(
        &self,
        index: usize,
        state: TaggedValue,
        outcome: LoadOutcome,
        ctx: &dyn ApplyContext,
    ) -> Result<TaggedBuiltinStep, EvalError> {
        match self.builtin(index) {
            Some(builtin) => resume_loaded_in(ctx, builtin.loaded, state, outcome),
            None => Err(EvalError::InternalError(format!(
                "primitive {index} asked for no load"
            ))),
        }
    }

    /// Apply a primitive through its cached index slot (see
    /// `resolve_index_cached`). After the first call, dispatch is a direct
    /// array access.
    pub fn apply_cached(
        &self,
        qualified_name: &str,
        index_cache: &Cell<Option<usize>>,
        args: &[TaggedValue],
        ctx: &dyn ApplyContext,
    ) -> Result<TaggedValue, EvalError> {
        let index = self
            .resolve_index_cached(qualified_name, index_cache)
            .ok_or_else(|| EvalError::UndefinedVariable(qualified_name.to_string()))?;
        debug_assert_eq!(
            self.resolve_index(qualified_name),
            Some(index),
            "stale primitive index cache for {}",
            qualified_name
        );
        self.apply_by_index(index, args, ctx)
    }

    /// `apply_cached` for callers that own their argument vector.
    pub fn apply_cached_owned(
        &self,
        qualified_name: &str,
        index_cache: &Cell<Option<usize>>,
        args: Vec<TaggedValue>,
        ctx: &dyn ApplyContext,
    ) -> Result<TaggedValue, EvalError> {
        let index = self
            .resolve_index_cached(qualified_name, index_cache)
            .ok_or_else(|| EvalError::UndefinedVariable(qualified_name.to_string()))?;
        self.apply_by_index_owned(index, args, ctx)
    }

    /// Apply a primitive by qualified name, using the provided context
    pub fn apply_tagged(
        &self,
        qualified_name: &str,
        args: &[TaggedValue],
        ctx: &dyn ApplyContext,
    ) -> Result<TaggedValue, EvalError> {
        let index = self
            .resolve_index(qualified_name)
            .ok_or_else(|| EvalError::UndefinedVariable(qualified_name.to_string()))?;
        self.apply_by_index(index, args, ctx)
    }
}

impl Default for PrimitiveRegistry {
    fn default() -> Self {
        Self::new()
    }
}
