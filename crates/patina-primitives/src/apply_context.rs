//! ApplyContext trait - abstraction for backend-specific procedure application
//!
//! A primitive reaches the heap through its context (`Cx`, #706). This trait
//! is what the machine running it provides besides: the context itself, made
//! where the primitive is called, and what higher-order and resumable
//! primitives ask of the evaluator (a host's call back into the program,
//! `load`'s interaction environment).

use crate::registry::{CxHandler, StepFn, TaggedStep};
use patina_core::{Cx, Value};
use patina_runtime::EvalError;
use patina_runtime::{Environment, Library, TaggedValue};
use std::rc::Rc;

/// What a machine's compiled tier is, and its counts by name
/// ([`ApplyContext::jit_stats`]).
#[doc(hidden)]
pub type JitStats = (&'static str, Vec<(&'static str, u64)>);

/// What a machine provides a primitive besides its context.
///
/// Implemented by each backend (tree-walker, VM). It hands out no heap: a
/// primitive reads and allocates through the context the machine makes for
/// it ([`Self::call_cx`], [`Self::step_cx`]), and reaches the file system and
/// the command line through the context's instance (#706).
pub trait ApplyContext {
    /// Apply a procedure to arguments, returning the result.
    ///
    /// For a primitive that calls back into the evaluator from Rust, which of
    /// those a program can reach only a host's does (#1503). A callback whose
    /// primitive has finished cannot resume it, so prefer
    /// [`Step::Call`](crate::Step::Call), whose call is the machine's own.
    fn apply_proc(
        &self,
        proc: TaggedValue,
        args: Vec<TaggedValue>,
    ) -> Result<TaggedValue, EvalError>;

    /// Call `proc` on `args` from a higher-order primitive's context, as
    /// [`Self::apply_proc`] does, and answer its value in that context
    /// (#706). What the primitive holds across the call stays live: the call
    /// runs on a nested loop, which cannot collect. A machine brands the word
    /// the call answers.
    ///
    /// An error is one that no handler took. The call has left what it had open by
    /// then, as `guard` leaves it in a program: the `after` thunks have run, and a
    /// `parameterize` is undone (#1608). The same goes for a panic. So the primitive
    /// answers the error in turn, or goes on without the call. An error that a thunk
    /// raised comes with the first, for its report.
    /// [`EvalError::ContinuationEscape`] says that the program has jumped out of the
    /// primitive, which must answer it at once.
    ///
    /// A value of the context outlives the call, then, but a borrow of the
    /// context cannot be held across it, since the call takes the context
    /// (#709). Read from it after the call:
    ///
    /// ```
    /// use patina_core::{Cx, Value};
    /// use patina_primitives::{ApplyContext, EvalError};
    ///
    /// fn first_after<'gc>(
    ///     cx: &mut Cx<'gc>,
    ///     ctx: &dyn ApplyContext,
    ///     f: Value<'gc>,
    ///     v: Value<'gc>,
    /// ) -> Result<Value<'gc>, EvalError> {
    ///     ctx.apply_in(cx, f, &[])?;
    ///     Ok(cx.vector_ref(v, 0))
    /// }
    /// ```
    ///
    /// A vector's elements, borrowed, held across the call:
    ///
    /// ```compile_fail,E0502
    /// use patina_core::{Cx, Value};
    /// use patina_primitives::{ApplyContext, EvalError};
    ///
    /// fn first_after<'gc>(
    ///     cx: &mut Cx<'gc>,
    ///     ctx: &dyn ApplyContext,
    ///     f: Value<'gc>,
    ///     v: Value<'gc>,
    /// ) -> Result<Value<'gc>, EvalError> {
    ///     let elements = cx.vector_elements(v);
    ///     ctx.apply_in(cx, f, &[])?;
    ///     Ok(elements.at(0))
    /// }
    /// ```
    fn apply_in<'gc>(
        &self,
        cx: &mut Cx<'gc>,
        proc: Value<'gc>,
        args: &[Value<'gc>],
    ) -> Result<Value<'gc>, EvalError>;

    /// Evaluate a datum expression in the given environment.
    ///
    /// Used by `run_synchronously`, for a resumable primitive's
    /// [`Step::Eval`](crate::Step::Eval) where no machine runs it; `eval`
    /// itself answers the step. On the VM `env` must be a namespace, as for
    /// `Step::Eval`: a frame answers an error naming its kind, where the
    /// tree-walker evaluates in it by name (#853).
    fn eval_expr(&self, expr: TaggedValue, env: &Rc<Environment>)
    -> Result<TaggedValue, EvalError>;

    /// What `(jit-stats)` answers: this machine's compiled tier, which the VM
    /// alone may have (#1441). Not an interface.
    #[doc(hidden)]
    fn jit_stats(&self) -> JitStats {
        ("absent", Vec::new())
    }

    /// Load a Scheme library by name, from a primitive's context:
    /// `%parameterize-swap!`'s on its first use, for `(scheme base)` (#817),
    /// and a built-in's load where no machine runs it (`run_synchronously`).
    /// The environment procedures (`environment`, `null-environment`,
    /// `scheme-report-environment`) ask the machine to load instead, through
    /// a step of the workspace's own that no host answers (#947), and the
    /// machine runs the library's body from a frame of its own. It takes
    /// the context, as
    /// [`Self::apply_in`] does: the load allocates, so a borrow of the context
    /// held across it is refused (#709).
    ///
    /// Read from the context before the load, or after it:
    ///
    /// ```
    /// use patina_core::{Cx, Value};
    /// use patina_primitives::{ApplyContext, EvalError};
    ///
    /// fn first_char<'gc>(
    ///     cx: &mut Cx<'gc>,
    ///     ctx: &dyn ApplyContext,
    ///     s: Value<'gc>,
    /// ) -> Result<Option<char>, EvalError> {
    ///     let first = cx.string_chars(s).get(0);
    ///     ctx.load_scheme_library(cx, &["scheme".to_string(), "base".to_string()])?;
    ///     Ok(first)
    /// }
    /// ```
    ///
    /// A view held across the load:
    ///
    /// ```compile_fail,E0502
    /// use patina_core::{Cx, Value};
    /// use patina_primitives::{ApplyContext, EvalError};
    ///
    /// fn first_char<'gc>(
    ///     cx: &mut Cx<'gc>,
    ///     ctx: &dyn ApplyContext,
    ///     s: Value<'gc>,
    /// ) -> Result<Option<char>, EvalError> {
    ///     let chars = cx.string_chars(s);
    ///     ctx.load_scheme_library(cx, &["scheme".to_string(), "base".to_string()])?;
    ///     Ok(chars.get(0))
    /// }
    /// ```
    fn load_scheme_library(
        &self,
        cx: &mut Cx<'_>,
        name: &[String],
    ) -> Result<Rc<Library>, EvalError>;

    /// Get the interaction (global mutable) environment.
    ///
    /// Used by `load` and `interaction-environment`.
    fn interaction_environment(&self) -> Rc<Environment>;

    /// Call `handler`, a primitive that takes the context, on `args` (#706).
    ///
    /// The machine makes the context where it calls the primitive, between
    /// its safe points, and hands the argument words over as its values with
    /// no copy (`patina_core::heap::cx::enter_call`, which only a trusted
    /// crate may call).
    fn call_cx(&self, handler: CxHandler, args: &[TaggedValue]) -> Result<TaggedValue, EvalError>;

    /// Run `step`, one half of a resumable primitive or a higher-order
    /// primitive, in a context over `args` (#706): how the registry runs
    /// either. Its step leaves the context as words
    /// ([`Step::tagged`](crate::Step::tagged)); a higher-order primitive's is
    /// done with its value. The machine makes the context as it does for
    /// [`Self::call_cx`].
    fn step_cx(&self, args: &[TaggedValue], step: StepFn<'_>) -> Result<TaggedStep, EvalError>;
}

#[cfg(test)]
mod tests {
    use super::ApplyContext;
    use crate::PrimitiveRegistry;
    use crate::registry::{CxHandler, StepFn, TaggedStep};
    use patina_core::{Cx, NoGcScope, SharedHeap, Value};
    use patina_runtime::{Environment, EvalError, Library, TaggedValue};
    use std::rc::Rc;

    /// A context with no machine, as an embedder's own would be: it makes
    /// each context beneath a `NoGcScope`, each word crossing through a
    /// handle (`NoGcScope::cross_all`).
    struct Embedder {
        heap: SharedHeap,
    }

    impl ApplyContext for Embedder {
        fn apply_proc(
            &self,
            _: TaggedValue,
            _: Vec<TaggedValue>,
        ) -> Result<TaggedValue, EvalError> {
            unreachable!("no primitive here calls back")
        }

        fn apply_in<'gc>(
            &self,
            _: &mut Cx<'gc>,
            _: Value<'gc>,
            _: &[Value<'gc>],
        ) -> Result<Value<'gc>, EvalError> {
            unreachable!("no primitive here calls back")
        }

        fn eval_expr(&self, _: TaggedValue, _: &Rc<Environment>) -> Result<TaggedValue, EvalError> {
            unreachable!("no primitive here evaluates")
        }

        fn load_scheme_library(
            &self,
            _: &mut Cx<'_>,
            _: &[String],
        ) -> Result<Rc<Library>, EvalError> {
            unreachable!("no primitive here loads")
        }

        fn interaction_environment(&self) -> Rc<Environment> {
            unreachable!("no primitive here asks")
        }

        fn call_cx(
            &self,
            handler: CxHandler,
            args: &[TaggedValue],
        ) -> Result<TaggedValue, EvalError> {
            NoGcScope::cross_all(&self.heap, args, |cx, args| {
                handler(cx, args).map(Value::tagged)
            })
        }

        fn step_cx(&self, args: &[TaggedValue], step: StepFn<'_>) -> Result<TaggedStep, EvalError> {
            NoGcScope::cross_all(&self.heap, args, |cx, args| step(cx, args))
        }
    }

    /// The predicates take the context (#706), and run without a machine.
    #[test]
    fn a_primitive_taking_the_context_runs_without_a_machine() {
        let heap = patina_core::new_shared_heap();
        let ctx = Embedder { heap: heap.clone() };
        let mut registry = PrimitiveRegistry::new();
        crate::register_all(&mut registry);
        let apply = |name: &str, args: &[TaggedValue]| {
            registry.apply_tagged(&format!("scheme.base/{name}"), args, &ctx)
        };
        let pair = heap
            .borrow()
            .alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        assert_eq!(apply("pair?", &[pair]).unwrap(), TaggedValue::TRUE);
        assert_eq!(apply("list?", &[pair]).unwrap(), TaggedValue::TRUE);
        assert_eq!(apply("number?", &[pair]).unwrap(), TaggedValue::FALSE);
        assert_eq!(
            apply("boolean=?", &[TaggedValue::TRUE, TaggedValue::TRUE]).unwrap(),
            TaggedValue::TRUE
        );
        assert!(matches!(
            apply("boolean=?", &[TaggedValue::TRUE, pair]),
            Err(EvalError::TypeError(_))
        ));
    }
}
