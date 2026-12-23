// InterpreterError contains DesugarError (large)
// Boxing would add complexity for minimal benefit in this interpreter context
#![allow(clippy::result_large_err)]
// No unsafe code here: unsafe heap access is confined to `patina-core`, `patina-vm` and
// `patina-tree-walker` (`PRD/GC_PRD.md` §11.3, #698).
#![forbid(unsafe_code)]

//! Patina Interpreter - High-level interface for Scheme evaluation
//!
//! This crate provides the `Interpreter` API that combines frontend (parsing)
//! with backend (evaluation). It supports multiple backend implementations
//! through the `Backend` trait.
//!
//! `Interpreter<B>` owns program reading, source tracking and error handling;
//! the backend owns desugaring and execution. `VmInterpreter` is the recommended
//! convenience type, matching the CLI. `TreeWalkInterpreter` selects the CPS
//! tree-walker explicitly. Scheme libraries must be available through the
//! usual library search paths (for example, `PATINA_LIBRARY_PATH` set before
//! starting the host).
//!
//! ```
//! # #[cfg(feature = "vm")]
//! # {
//! use patina_interpreter::VmInterpreter;
//! let interp = VmInterpreter::new_vm();
//! # // rustdoc runs in a temporary directory, outside the installed layout.
//! # interp.backend().add_library_search_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib"));
//! let result = interp.eval_program_owned("(import (scheme base)) (define x 40) (list (+ x 2))").unwrap();
//! assert_eq!(interp.display_tagged(&result), "(42)");
//! # }
//! ```
//!
//! A host keeps a value through a handle, [`Owned`], which roots it until the
//! handle is dropped; a bare `TaggedValue` is freed by the next collection
//! that finds nothing else holding it (#605). See [handles](Interpreter#handles).
//!
//! Values do not outlive their interpreter. Dropping an interpreter tears its
//! heap down (#604): every object is freed, so the heap's memory is returned
//! and each file port it left open is flushed and closed. A `TaggedValue` or
//! an environment kept past the interpreter names freed memory; a debug build
//! reports a read of one as a use after free. A handle kept past it holds
//! nothing: the interpreter that could read it is gone, and dropping it does
//! nothing.
//!
//! The embedding API's promise is [`Interpreter`], the handles [`Owned`] and
//! [`OwnedEnvironment`], the [`Backend`] trait's methods, and the other items
//! `docs/README.md`'s "Changing the embedding API" lists as inside: each
//! changes only by #601's convention, a replacement beside it and the old
//! form deprecated until stage 5e (#831). It promises a signature, not a
//! root. Outside it is the raw layer, which promises only the rules its
//! documentation gives: the `Backend` trait's words, bare `TaggedValue`s and
//! environments that nothing roots between calls (#605), and what these
//! methods, whose signatures are inside, reach:
//! - [`Interpreter::backend`] and `evaluator` (tree-walker): `Heap`'s
//!   methods, through `backend().heap()`; the backend's and the evaluator's
//!   inherent methods, `#[doc(hidden)]` ones included, but for their setup
//!   (`new`, `with_fs`, `TreeWalker::from_evaluator`, `Default`, the search
//!   paths and `bootstrap_error`), which is inside; and the evaluator's pub
//!   fields;
//! - [`Interpreter::global_env`] and [`Interpreter::raw_environment`],
//!   deprecated (#839): an `Environment`, whose methods are raw;
//!   `backend().heap()`'s `held_environment` reaches one from a handle;
//! - [`Interpreter::raw_value`]: a bare `TaggedValue`, valid until the next
//!   evaluation.
//!
//! Features: `vm`, `tree-walker`, and `legacy-pipeline` (which enables
//! `tree-walker`). All are enabled by default to retain existing imports. Use
//! `default-features = false, features = ["vm"]` for a VM-only dependency graph.
//! With no features, `Interpreter<B>` supports a backend supplied by the host.
//! Legacy `SimpleInterpreter` and pipeline types remain tree-walker adapters;
//! migrate to an explicit interpreter type for structured errors.

#[cfg(feature = "legacy-pipeline")]
pub mod legacy;
#[cfg(feature = "legacy-pipeline")]
pub mod simple;
#[cfg(feature = "legacy-pipeline")]
#[allow(deprecated)]
pub use simple::SimpleInterpreter;
#[cfg(all(test, feature = "vm", feature = "tree-walker"))]
mod reentry_lint_control;

// Re-export types from workspace crates for convenience
#[cfg(feature = "legacy-pipeline")]
#[allow(deprecated)]
pub use legacy::{Pipeline, PipelineError, StandardPipeline};
pub use patina_core::error::SourceLocation;
pub use patina_core::heap::ExternalAccounter;
pub use patina_core::{
    HeapConfig, InterruptHandle, Owned, OwnedEnvironment, SharedHeap, TaggedValue, event,
    new_shared_heap,
};
pub use patina_frontend::{
    DesugarError, Desugarer, LexError, Lexer, ParseError, Parser, SourceMap,
};
// Deprecated no-op, kept until stage 5e (#643).
#[allow(deprecated)]
pub use patina_frontend::prune_freed_locations;
pub use patina_ir::CoreExpr;
use patina_runtime::HasDiagnostic;
pub use patina_runtime::{Arity, Backend, Environment, EvalError, Procedure, RegisterError};

/// A host primitive's procedure (`PRD/GC_PRD.md` §11.3's `Prim`): it reads,
/// allocates and stores through the context the machine makes for its call,
/// and its arguments and value are values of that context (#710).
pub use patina_primitives::CxHandler as Prim;
pub use patina_primitives::{
    ApplyContext, CallArgs, HostPrimitives, PrimClass, ResumableResume, ResumableStart, Step,
};

/// What [`Interpreter::register_primitive`] registers (#710): the procedure,
/// the arguments it takes, and the helper class the JIT will read, `Leaf` for
/// one that never blocks and `Transfer` for one that may.
///
/// A primitive's arguments are values of its call's context, so it cannot
/// keep one past the call (#709). What it keeps is plain data:
///
/// ```
/// use std::sync::Mutex;
/// use patina_core::{Cx, Value};
/// use patina_interpreter::{EvalError, Prim};
///
/// static LAST: Mutex<Option<i64>> = Mutex::new(None);
///
/// fn remember<'gc>(_: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
///     *LAST.lock().unwrap() = args[0].as_fixnum();
///     Ok(args[0])
/// }
/// let _: Prim = remember;
/// ```
///
/// Its argument kept in a `static`:
///
/// ```compile_fail,E0277
/// use std::sync::Mutex;
/// use patina_core::{Cx, Value};
/// use patina_interpreter::{EvalError, Prim};
///
/// static LAST: Mutex<Option<Value<'static>>> = Mutex::new(None);
///
/// fn remember<'gc>(_: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
///     *LAST.lock().unwrap() = Some(args[0]);
///     Ok(args[0])
/// }
/// let _: Prim = remember;
/// ```
#[derive(Clone)]
pub struct PrimSpec {
    pub f: Prim,
    pub arity: Arity,
    pub class: PrimClass,
}
use patina_core::NamespaceView;
#[cfg(feature = "tree-walker")]
pub use patina_tree_walker::{Evaluator, TreeWalker};
#[cfg(feature = "vm")]
pub use patina_vm::{VmBackend, VmBackendError};
use std::cell::RefCell;
use std::rc::Rc;

/// The heap's counts, as [`Interpreter::gc_stats`] reads them at once (#831).
/// Each field but `handles` is what `(patina debug)`'s `(gc-stats)` reports
/// under the key of the same name. More fields may come, so a host builds
/// none of these and matches none exhaustively.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct GcCounts {
    /// The collections run against the heap: `collections`.
    pub collections: u64,
    /// The handles alive on the heap: each [`Owned`] and [`OwnedEnvironment`]
    /// not yet dropped. `(gc-stats)` has no key for it.
    pub handles: usize,
    /// The bytes held outside the heap on its objects' behalf, now:
    /// `external-bytes`. It counts what the host's accounters charge
    /// ([`Interpreter::external_bytes`]), the namespaces' tables, each
    /// open file port's buffer and, since GC stage 5c.11, the frames the
    /// tree-walker's closures and continuations hold.
    pub external_bytes: usize,
    /// The collections asked for where collection was deferred, and posted
    /// instead: `deferred-collections`.
    pub deferred_collections: u64,
    /// The heap's port objects' entries in its port table, string ports and
    /// the standard ports included: `ports`.
    pub ports: usize,
}

/// Whether an interpreter's heap is gone, from a weak observer of it that
/// outlives the interpreter: for the teardown tests (#831). Hidden: no host
/// needs it.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct HeapProbe(patina_core::WeakHeap);

impl HeapProbe {
    /// Whether the heap has been torn down: nothing holds it any longer.
    pub fn is_gone(&self) -> bool {
        self.0.strong_count() == 0
    }

    /// The range of address space the heap's reservation holds (GC stage
    /// 5a.2, #1053), while the heap is alive: for the teardown test, which
    /// checks that the range is unmapped once the interpreter is dropped,
    /// and the `many_heaps` probe.
    pub fn reservation_range(&self) -> Option<std::ops::Range<usize>> {
        let heap = self.0.upgrade()?;
        let range = heap.borrow().reservation_range();
        Some(range)
    }
}

/// What running a whole program with `-k` has to report back.
///
/// Carrying on past an error decides how much of the program runs, never
/// whether it succeeded: both fields feed [`ProgramOutcome::clean`], which is
/// what a caller that owns an exit status must consult.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgramOutcome {
    /// Errors reported while evaluating top-level forms.
    pub eval_errors: usize,
    /// Whether the program was read to its end. A read error ends the run even
    /// under `-k`, because nothing after an unfinished datum can be read, so the
    /// rest of the program never ran.
    pub read_to_end: bool,
}

impl ProgramOutcome {
    /// The whole program ran, and nothing went wrong in it.
    pub fn clean(&self) -> bool {
        self.eval_errors == 0 && self.read_to_end
    }
}

/// `write` of a word on `heap`, for a host that holds one: the word crosses
/// into a context as an embedder's value does (`NoGcScope::cross`), and the
/// datum writer writes it there (#706). Prefer [`Interpreter::display_tagged`]
/// with an [`Owned`] handle, which a later evaluation cannot free, and which
/// names no `SharedHeap`; a host's comes from the raw `backend().heap()`.
pub fn format_write_tagged(tv: TaggedValue, heap: &SharedHeap) -> String {
    patina_core::NoGcScope::cross(heap, [tv], |cx, [v]| {
        patina_primitives::primitives::io::datum_writer::format_write(cx, v)
    })
}

/// `display` of a word on `heap`, for a host that holds one, as
/// [`format_write_tagged`] writes one. Prefer
/// [`Interpreter::display_notation`] with an [`Owned`] handle.
pub fn format_display_tagged(tv: TaggedValue, heap: &SharedHeap) -> String {
    patina_core::NoGcScope::cross(heap, [tv], |cx, [v]| {
        patina_primitives::primitives::io::datum_writer::format_display(cx, v)
    })
}

/// Format any `InterpreterError` with source context.
///
/// An alias for [`format_backend_error_with_source`]: an
/// evaluation error or reader error that carries a position gets caret
/// context; errors without a position fall back to `Display`.
pub fn format_interpreter_error<E: std::error::Error + HasSourceLocation>(
    error: &InterpreterError<E>,
    source_map: &SourceMap,
) -> String {
    format_backend_error_with_source(error, source_map)
}

/// Format a `ParseError` with the same caret context an evaluation error gets.
///
/// Reader errors carry their own spans, including errors deferred by
/// lookahead. The source map supplies the source name and text, without
/// needing a successfully parsed value to look up.
pub fn format_parse_error_with_source(error: &ParseError, source_map: &SourceMap) -> String {
    error.format_with_source(source_map)
}

/// Format an evaluation error, from any backend, with source context from a
/// `SourceMap`.
///
/// When the error carries a location, this prints a caret-style context block
/// showing the relevant source line and position, and the macro expansion
/// chain recorded there:
///
/// ```text
///    1 | (define (foo) x)
///                     ^
/// Error: Undefined variable: x
///   at test.scm:1:15
/// ```
///
/// Falls back to `error.to_string()` when no source context is available.
pub fn format_error_with_source<E: std::error::Error + HasSourceLocation>(
    error: &E,
    source_map: &SourceMap,
) -> String {
    if let Some(loc) = error.source_location() {
        let mut parts = vec![error.message_without_location()];
        parts.push(format!("  at {}", loc));
        if let Some(ctx) = source_map.format_context(loc) {
            parts.push(ctx);
        }
        // Phase 4: macro expansion chain
        if let Some(names) = source_map.get_expansions(loc) {
            if names.len() == 1 {
                parts.push(format!("  macro expansion: {}", names[0]));
            } else {
                parts.push(format!(
                    "  macro expansion chain: {}",
                    names.join(" \u{2192} ")
                ));
            }
        }
        parts.join("\n")
    } else {
        error.to_string()
    }
}

// Re-export HasSourceLocation from patina-core for convenience.
pub use patina_core::error::HasSourceLocation;

/// Format any backend error that implements `HasSourceLocation` with source context.
///
/// This is the generic version of `format_interpreter_error` that works with
/// any backend error type (tree-walker, VM, etc.).
pub fn format_backend_error_with_source<E: std::error::Error + HasSourceLocation>(
    error: &InterpreterError<E>,
    source_map: &SourceMap,
) -> String {
    match error {
        InterpreterError::Parse(parse_err) => format_parse_error_with_source(parse_err, source_map),
        InterpreterError::Backend(backend_err) => format_error_with_source(backend_err, source_map),
        other => other.to_string(),
    }
}

/// What an evaluation returns with the source map that placed the text it
/// read, for formatting an error it reports.
pub type WithSourceMap<T> = (T, Rc<RefCell<SourceMap>>);

/// What [`Interpreter::display_tagged`] shows, and what
/// [`Interpreter::define`] and [`Interpreter::define_in`] bind: a bare
/// [`TaggedValue`], or a handle, [`Owned`] (by value or by reference), which
/// the interpreter that made it reads.
///
/// Dyn-compatible, as it was before #839 added `with_owned`, which a
/// `where Self: Sized` bound keeps off the vtable:
///
/// ```
/// fn shown(_: &dyn patina_interpreter::AsValue) {}
/// ```
pub trait AsValue: sealed::Sealed {
    /// The value, read from `heap`.
    #[doc(hidden)]
    fn value_in(&self, heap: &patina_core::Heap) -> TaggedValue;

    /// Run `f` with a handle on the value: a handle passes through as it is,
    /// and a bare word is held on `heap` for the call, so a handle argument
    /// claims no second entry (#839). The heap is not borrowed while `f`
    /// runs. Not on the trait's vtable (`Self: Sized`), so that `AsValue`
    /// stays dyn-compatible; `define` and `define_in` take `impl AsValue`.
    #[doc(hidden)]
    fn with_owned<R>(&self, heap: &SharedHeap, f: impl FnOnce(&Owned) -> R) -> R
    where
        Self: Sized;
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::TaggedValue {}
    impl Sealed for super::Owned {}
    impl Sealed for &super::Owned {}
}

impl AsValue for TaggedValue {
    fn value_in(&self, _: &patina_core::Heap) -> TaggedValue {
        *self
    }

    fn with_owned<R>(&self, heap: &SharedHeap, f: impl FnOnce(&Owned) -> R) -> R
    where
        Self: Sized,
    {
        let owned = heap.borrow().hold(*self);
        f(&owned)
    }
}

impl AsValue for Owned {
    fn value_in(&self, heap: &patina_core::Heap) -> TaggedValue {
        heap.held(self)
    }

    fn with_owned<R>(&self, _: &SharedHeap, f: impl FnOnce(&Owned) -> R) -> R
    where
        Self: Sized,
    {
        f(self)
    }
}

impl AsValue for &Owned {
    fn value_in(&self, heap: &patina_core::Heap) -> TaggedValue {
        heap.held(self)
    }

    fn with_owned<R>(&self, _: &SharedHeap, f: impl FnOnce(&Owned) -> R) -> R
    where
        Self: Sized,
    {
        f(self)
    }
}

/// How reading a program a form at a time ended.
enum FormsEnd<E> {
    /// Every form was read.
    Read,
    /// An evaluation error the caller chose to stop at.
    Stopped(E),
    /// The text could not be read on from here.
    Unreadable(ParseError),
}

/// High-level interpreter interface that combines parsing and evaluation
///
/// The interpreter is generic over the backend implementation, allowing
/// you to swap between different evaluation strategies (tree-walker, VM, JIT)
/// without changing your code.
///
/// # Type Parameters
///
/// - `B`: The backend implementation (must implement `Backend` trait)
///
/// # Example
///
/// ```
/// # #[cfg(feature = "vm")]
/// # {
/// use patina_interpreter::{Interpreter, VmBackend};
/// let interp = Interpreter::new(VmBackend::new());
/// let result = interp.eval_str_owned("42").unwrap();
/// assert_eq!(interp.display_tagged(&result), "42");
/// # }
/// ```
///
/// # Handles
///
/// A [`TaggedValue`] names a slot in the interpreter's heap and roots
/// nothing. Once the evaluation that answered it has returned, a later one
/// that collects can free it, and a value kept across that evaluation reads
/// whatever comes to occupy its slot (#605). The `eval_*_owned` methods
/// answer a handle, [`Owned`], instead, which roots its value until the
/// handle is dropped; [`Interpreter::lookup`] answers one for a global, and
/// [`Interpreter::define`] binds a global to one, through the backend's
/// `define_in`, so that code compiled before the definition calls the new
/// value (#673). The
/// interpreter that made a handle reads it ([`Interpreter::display_tagged`],
/// [`Interpreter::raw_value`]), and any other panics on it. The `eval_*`
/// methods that answer a bare value are deprecated.
///
/// A host makes values in [`Interpreter::with`], whose context lets one
/// leave only as a handle, and calls a procedure with
/// [`Interpreter::call`], which applies it to handles' values as a
/// top-level form, and answers a handle (#710).
///
/// An environment the host builds is held the same way:
/// [`Interpreter::new_environment`] answers an [`OwnedEnvironment`] holding a
/// host namespace, whose parent is the global namespace, rooted with
/// everything bound in it until the handle is dropped (#620, #835). [`Interpreter::define_in`] and
/// [`Interpreter::lookup_in`] bind and read in it, and
/// [`Interpreter::eval_str_in`] and [`Interpreter::eval_program_in`]
/// evaluate in it, on either backend. Every evaluation and binding entry
/// reaches the backend through its handle methods (#839): the global namespace by a handle
/// `global_namespace` answers for the call, and each form's datum held
/// through its evaluation. `global_env` and `raw_environment`, which
/// answered the environments raw, are deprecated.
///
/// The `_owned` suffix is temporary. At stage 5e of the collector's redesign
/// (`PRD/GC_PRD.md`, decision 13) the bare methods go and the plain names
/// answer handles; the `_owned` names stay as deprecated aliases of them
/// until stage 5g.
pub struct Interpreter<B: Backend> {
    backend: B,
}

impl<B: Backend> Interpreter<B> {
    /// Create a new interpreter with the given backend
    ///
    /// # Arguments
    ///
    /// - `backend`: The backend implementation to use for evaluation
    ///
    /// # Example
    ///
    /// ```
    /// # #[cfg(feature = "vm")]
    /// # {
    /// use patina_interpreter::{Interpreter, VmBackend};
    /// let interp = Interpreter::new(VmBackend::new());
    /// let value = interp.eval_str_owned("42").unwrap();
    /// assert_eq!(interp.raw_value(&value).as_fixnum(), Some(42));
    /// # }
    /// ```
    pub fn new(backend: B) -> Self {
        Interpreter { backend }
    }

    /// Set the program name and arguments returned by Scheme's `(command-line)`.
    ///
    /// The default is `("patina")`; host process options are never inherited.
    /// This setting belongs to this interpreter's heap and reaches library
    /// bodies, `eval`, and `load` as well as top-level evaluation. Configure it
    /// before evaluating the program. Each call to `(command-line)` returns
    /// fresh Scheme strings and a fresh list.
    ///
    /// ```
    /// # #[cfg(feature = "vm")]
    /// # {
    /// use patina_interpreter::VmInterpreter;
    /// let interp = VmInterpreter::new_vm();
    /// interp.set_command_line("embedded.scm", ["hello".to_owned()]);
    /// # }
    /// ```
    pub fn set_command_line(
        &self,
        program_name: impl Into<String>,
        arguments: impl IntoIterator<Item = String>,
    ) {
        // User-provided conversions/iterators can call back into the interpreter.
        // Consume them before borrowing its heap.
        let program_name = program_name.into();
        let arguments = arguments.into_iter().collect();
        self.backend
            .heap()
            .borrow_mut()
            .set_command_line(program_name, arguments);
    }

    /// Evaluate a string containing one Scheme expression, and answer a
    /// handle that keeps its value until the handle is dropped.
    ///
    /// Uses the backend's evaluation strategy. Text after that expression is
    /// not evaluated, but it must still read: a remainder that ends inside a
    /// datum is an error rather than something to drop silently. Use
    /// `eval_program_owned` to evaluate every form in a string. Source
    /// positions are recorded under `<eval>`; use the named variant to retain
    /// its source map. The `_owned` suffix is temporary (see
    /// [handles](Interpreter#handles)).
    ///
    /// # Example
    ///
    /// ```
    /// # #[cfg(feature = "vm")]
    /// # {
    /// # use patina_interpreter::VmInterpreter;
    /// # let interp = VmInterpreter::new_vm();
    /// let value = interp.eval_str_owned("42").unwrap();
    /// assert_eq!(interp.raw_value(&value).as_fixnum(), Some(42));
    /// # }
    /// ```
    #[expect(
        clippy::disallowed_methods,
        reason = "[wrapper] a wrapper over `eval_str_with_source_name_owned`: holds nothing"
    )]
    pub fn eval_str_owned(&self, input: &str) -> Result<Owned, InterpreterError<B::Error>> {
        self.eval_str_with_source_name_owned(input, "<eval>").0
    }

    /// Evaluate a string containing one expression with its source positions,
    /// naming the source `source_name`, and return the source map that placed
    /// it for formatting an error. See [`Interpreter::eval_str_owned`].
    pub fn eval_str_with_source_name_owned(
        &self,
        input: &str,
        source_name: &str,
    ) -> WithSourceMap<Result<Owned, InterpreterError<B::Error>>> {
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][rooted] `eval_str_in_env` in the global namespace, which the \
                      temporary handle roots through the call: holds nothing else across it, and \
                      it answers a handle"
        )]
        let (result, source_map) =
            self.eval_str_in_env(input, source_name, &self.backend.global_namespace());
        (result, source_map)
    }

    /// Evaluate a string containing one Scheme expression, answering its
    /// value bare. See [`Interpreter::eval_str_owned`].
    #[deprecated(
        note = "use `eval_str_owned`: nothing roots a bare value, so a later evaluation that \
                collects can free it (#605)"
    )]
    #[expect(
        clippy::disallowed_methods,
        reason = "[may-collect][rooted] a wrapper over `eval_str_in_env` in the global \
                  environment: holds the global namespace's temporary handle, which roots it \
                  through the call, and nothing else"
    )]
    pub fn eval_str(&self, input: &str) -> Result<TaggedValue, InterpreterError<B::Error>> {
        self.eval_str_in_env(input, "<eval>", &self.backend.global_namespace())
            .0
            .map(|value| self.raw_value(&value))
    }

    /// [`Interpreter::eval_str_with_source_name_owned`], answering the value
    /// bare.
    #[deprecated(
        note = "use `eval_str_with_source_name_owned`: nothing roots a bare value, so a later \
                evaluation that collects can free it (#605)"
    )]
    #[expect(
        clippy::disallowed_methods,
        reason = "[may-collect][rooted] a wrapper over `eval_str_in_env` in the global \
                  environment: holds the global namespace's temporary handle, which roots it \
                  through the call, and nothing else"
    )]
    pub fn eval_str_with_source_name(
        &self,
        input: &str,
        source_name: &str,
    ) -> WithSourceMap<Result<TaggedValue, InterpreterError<B::Error>>> {
        let (result, source_map) =
            self.eval_str_in_env(input, source_name, &self.backend.global_namespace());
        (result.map(|value| self.raw_value(&value)), source_map)
    }

    fn eval_str_in_env(
        &self,
        input: &str,
        source_name: &str,
        env: &OwnedEnvironment,
    ) -> WithSourceMap<Result<Owned, InterpreterError<B::Error>>> {
        let heap = self.backend.heap();
        let source_map = Rc::new(RefCell::new(SourceMap::new()));
        let mut parser =
            match Parser::new_with_source_map(input, Rc::from(source_name), source_map.clone()) {
                Ok(p) => p,
                Err(e) => return (Err(e.into()), source_map),
            };
        // The datum is held from inside the context it was read in, so no
        // bare word of it leaves the context (#839).
        let datum = patina_core::NoGcScope::with_cx(heap, |cx| {
            let expr = parser.parse(cx)?;
            parser.skip_rest(cx)?;
            Ok::<_, ParseError>(cx.hold(expr))
        });
        let datum = match datum {
            Ok(datum) => datum,
            Err(e) => return (Err(e.into()), source_map),
        };
        drop(parser);
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][rooted] the outermost entry, so the backend's loop may \
                      collect. The datum's handle and the namespace's, the caller's, root them \
                      through the call, and the answer is a handle. Holds the source map, keyed by \
                      raw bits it never dereferences, which owns no Scheme value: a collection can \
                      only leave it stale keys (docs/GC_DESIGN.md §9.1), which misattribute a \
                      diagnostic and free nothing. The parser is dropped"
        )]
        let result = self
            .backend
            .eval_in(env, &datum, Some(&source_map))
            .map_err(InterpreterError::Backend);
        (result, source_map)
    }

    /// [`Interpreter::eval_str`] under another name.
    #[deprecated(
        note = "use `eval_str_owned`: nothing roots a bare value, so a later evaluation that \
                collects can free it (#605)"
    )]
    #[expect(
        clippy::disallowed_methods,
        reason = "[may-collect][rooted] a wrapper over `eval_str_in_env` in the global \
                  environment: holds the global namespace's temporary handle, which roots it \
                  through the call, and nothing else"
    )]
    pub fn eval_str_tracked(&self, input: &str) -> Result<TaggedValue, InterpreterError<B::Error>> {
        self.eval_str_in_env(input, "<eval>", &self.backend.global_namespace())
            .0
            .map(|value| self.raw_value(&value))
    }

    /// Evaluate multiple expressions from a string, and answer a handle on
    /// the last result.
    ///
    /// This is useful for evaluating entire programs or test files. Each
    /// expression is parsed and evaluated in sequence, with the result of the
    /// last expression being returned. The `_owned` suffix is temporary (see
    /// [handles](Interpreter#handles)).
    #[expect(
        clippy::disallowed_methods,
        reason = "[wrapper] a wrapper over `eval_program_with_source_name_owned`: holds nothing"
    )]
    pub fn eval_program_owned(&self, input: &str) -> Result<Owned, InterpreterError<B::Error>> {
        self.eval_program_with_source_name_owned(input, "<eval>").0
    }

    /// Evaluate a program (multiple expressions) with its source positions,
    /// naming the source `source_name`; stop at the first error, and return
    /// the source map for formatting it.
    #[expect(
        clippy::disallowed_methods,
        reason = "[wrapper] a wrapper over `eval_program_with_fold_case_owned`: holds nothing"
    )]
    pub fn eval_program_with_source_name_owned(
        &self,
        input: &str,
        source_name: &str,
    ) -> WithSourceMap<Result<Owned, InterpreterError<B::Error>>> {
        self.eval_program_with_fold_case_owned(input, source_name, &mut false)
    }

    /// Evaluate one interactive submission, retaining directives for the next.
    /// Each submission has its own source positions. Only directives actually
    /// consumed before an error survive; parser lookahead must not change them.
    #[expect(
        clippy::disallowed_methods,
        reason = "[wrapper] a wrapper over `eval_program_in_env` in the global environment: holds \
                  nothing"
    )]
    pub fn eval_program_with_fold_case_owned(
        &self,
        input: &str,
        source_name: &str,
        fold_case: &mut bool,
    ) -> WithSourceMap<Result<Owned, InterpreterError<B::Error>>> {
        self.eval_program_in_env(
            input,
            source_name,
            fold_case,
            &self.backend.global_namespace(),
        )
    }

    fn eval_program_in_env(
        &self,
        input: &str,
        source_name: &str,
        fold_case: &mut bool,
        env: &OwnedEnvironment,
    ) -> WithSourceMap<Result<Owned, InterpreterError<B::Error>>> {
        let (value, end, source_map) =
            self.run_forms(input, source_name, fold_case, env, |error, _| Some(error));
        let result = match end {
            FormsEnd::Read => Ok(value),
            FormsEnd::Stopped(error) => Err(InterpreterError::Backend(error)),
            FormsEnd::Unreadable(error) => Err(error.into()),
        };
        (result, source_map)
    }

    /// Evaluate multiple expressions from a string, answering the last
    /// result bare. See [`Interpreter::eval_program_owned`].
    #[deprecated(
        note = "use `eval_program_owned`: nothing roots a bare value, so a later evaluation that \
                collects can free it (#605)"
    )]
    #[expect(
        clippy::disallowed_methods,
        reason = "[wrapper] a wrapper over `eval_program_owned`: holds nothing"
    )]
    pub fn eval_program(&self, input: &str) -> Result<TaggedValue, InterpreterError<B::Error>> {
        self.eval_program_owned(input)
            .map(|value| self.raw_value(&value))
    }

    /// [`Interpreter::eval_program_with_source_name_owned`], answering the
    /// last result bare.
    #[deprecated(
        note = "use `eval_program_with_source_name_owned`: nothing roots a bare value, so a later \
                evaluation that collects can free it (#605)"
    )]
    pub fn eval_program_with_source_name(
        &self,
        input: &str,
        source_name: &str,
    ) -> WithSourceMap<Result<TaggedValue, InterpreterError<B::Error>>> {
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][holds-nothing] `eval_program_with_source_name_owned`: holds \
                      nothing across it"
        )]
        let (result, source_map) = self.eval_program_with_source_name_owned(input, source_name);
        (result.map(|value| self.raw_value(&value)), source_map)
    }

    /// [`Interpreter::eval_program_with_fold_case_owned`], answering the last
    /// result bare.
    #[deprecated(
        note = "use `eval_program_with_fold_case_owned`: nothing roots a bare value, so a later \
                evaluation that collects can free it (#605)"
    )]
    pub fn eval_program_with_fold_case(
        &self,
        input: &str,
        source_name: &str,
        fold_case: &mut bool,
    ) -> WithSourceMap<Result<TaggedValue, InterpreterError<B::Error>>> {
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][holds-nothing] `eval_program_with_fold_case_owned`: holds \
                      nothing across it"
        )]
        let (result, source_map) =
            self.eval_program_with_fold_case_owned(input, source_name, fold_case);
        (result.map(|value| self.raw_value(&value)), source_map)
    }

    /// [`Interpreter::eval_program`] under another name.
    #[deprecated(
        note = "use `eval_program_owned`: nothing roots a bare value, so a later evaluation that \
                collects can free it (#605)"
    )]
    #[expect(
        clippy::disallowed_methods,
        reason = "[wrapper] a wrapper over `eval_program_owned`: holds nothing"
    )]
    pub fn eval_program_tracked(
        &self,
        input: &str,
    ) -> Result<TaggedValue, InterpreterError<B::Error>> {
        self.eval_program_owned(input)
            .map(|value| self.raw_value(&value))
    }

    /// Evaluate multiple expressions from a string, continuing on errors, and
    /// answer a handle on the last result.
    ///
    /// Unlike `eval_program_owned`, this method does not stop on the first
    /// error. Instead, it prints errors to stderr and continues with the next
    /// expression. This is useful for test suites where you want to see all
    /// failures.
    ///
    /// Answers the last successfully evaluated result, or Unspecified if all
    /// failed. The `_owned` suffix is temporary (see
    /// [handles](Interpreter#handles)).
    pub fn eval_program_resilient_owned(&self, input: &str) -> Owned {
        let (value, end, _) = self.run_forms(
            input,
            "<eval>",
            &mut false,
            &self.backend.global_namespace(),
            |error, _| {
                eprintln!("Error: {}", error);
                patina_runtime::exit_status::exit_if_interrupted();
                None
            },
        );
        if let FormsEnd::Unreadable(error) = end {
            eprintln!("Error: {}", error);
        }
        value
    }

    /// Evaluate multiple expressions from a string, continuing on errors,
    /// answering the last result bare. See
    /// [`Interpreter::eval_program_resilient_owned`].
    #[deprecated(
        note = "use `eval_program_resilient_owned`: nothing roots a bare value, so a later \
                evaluation that collects can free it (#605)"
    )]
    pub fn eval_program_resilient(&self, input: &str) -> TaggedValue {
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][holds-nothing] `eval_program_resilient_owned`: holds nothing \
                      across it"
        )]
        let value = self.eval_program_resilient_owned(input);
        self.raw_value(&value)
    }

    /// [`Interpreter::eval_program_resilient`] under another name.
    #[deprecated(
        note = "use `eval_program_resilient_owned`: nothing roots a bare value, so a later \
                evaluation that collects can free it (#605)"
    )]
    pub fn eval_program_resilient_tracked(&self, input: &str) -> TaggedValue {
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][holds-nothing] `eval_program_resilient_owned`: holds nothing \
                      across it"
        )]
        let value = self.eval_program_resilient_owned(input);
        self.raw_value(&value)
    }

    /// Evaluate a program with a named source, reporting each error and
    /// carrying on to the next top-level form: the CLI's `-k`. Answers a
    /// handle on the last result.
    ///
    /// Carrying on is a recovery policy, not a verdict. The returned
    /// [`ProgramOutcome`] counts the errors reported and says whether the
    /// program was read to its end; a caller that owns an exit status must fail
    /// on either, and [`ProgramOutcome::clean`] is that test. Each error is also
    /// recorded process-wide, through
    /// [`patina_runtime::exit_status::note_error_reported`], so a program that
    /// calls `(exit 0)` after failing still exits non-zero.
    ///
    /// An error that interrupted an `exit` stops the run instead of carrying
    /// on, and the caller ends the process with
    /// [`patina_runtime::exit_status::exit_if_interrupted`]. The `_owned`
    /// suffix is temporary (see [handles](Interpreter#handles)).
    pub fn eval_program_resilient_with_source_name_owned(
        &self,
        input: &str,
        source_name: &str,
    ) -> (Owned, ProgramOutcome)
    where
        B::Error: HasSourceLocation,
    {
        let mut eval_errors = 0usize;
        let (value, end, source_map) = self.run_forms(
            input,
            source_name,
            &mut false,
            &self.backend.global_namespace(),
            |error, source_map| {
                eval_errors += 1;
                patina_runtime::exit_status::note_error_reported();
                let mut diagnostic = error.diagnostic();
                if diagnostic.path.is_none() {
                    diagnostic.path = Some(source_name.into());
                }
                let interrupt = patina_runtime::exit_status::note_if_interrupt(&diagnostic);
                patina_runtime::diagnostic::emit(diagnostic);
                eprintln!("Error: {}", format_error_with_source(&error, source_map));
                // The program asked to exit, or was interrupted (#701), so it
                // does not carry on; the caller ends the process.
                (interrupt || patina_runtime::exit_status::exit_interrupted()).then_some(error)
            },
        );
        if let FormsEnd::Unreadable(error) = &end {
            patina_runtime::diagnostic::emit(error.diagnostic().at_path(source_name));
            eprintln!(
                "Error: {}",
                format_parse_error_with_source(error, &source_map.borrow())
            );
            patina_runtime::exit_status::note_error_reported();
        }
        let outcome = ProgramOutcome {
            eval_errors,
            read_to_end: matches!(end, FormsEnd::Read),
        };
        (value, outcome)
    }

    /// [`Interpreter::eval_program_resilient_with_source_name_owned`],
    /// answering the last result bare.
    #[deprecated(
        note = "use `eval_program_resilient_with_source_name_owned`: nothing roots a bare value, \
                so a later evaluation that collects can free it (#605)"
    )]
    pub fn eval_program_resilient_with_source_name(
        &self,
        input: &str,
        source_name: &str,
    ) -> (TaggedValue, ProgramOutcome)
    where
        B::Error: HasSourceLocation,
    {
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][holds-nothing] \
                      `eval_program_resilient_with_source_name_owned`: holds nothing across it"
        )]
        let (value, outcome) =
            self.eval_program_resilient_with_source_name_owned(input, source_name);
        (self.raw_value(&value), outcome)
    }

    /// Read `input` a form at a time and evaluate each with its source
    /// positions: the one loop behind all program entry points.
    ///
    /// An evaluation error goes to `on_error`, with the source map for
    /// formatting it, which gives the error back to stop there or returns
    /// `None` to carry on with the next form. A read error always stops: the
    /// parser leaves the offending token where it was, so reading on would
    /// report it again without end. Returns a handle on the last value
    /// evaluated, how reading ended, and the source map.
    fn run_forms(
        &self,
        input: &str,
        source_name: &str,
        fold_case: &mut bool,
        env: &OwnedEnvironment,
        mut on_error: impl FnMut(B::Error, &SourceMap) -> Option<B::Error>,
    ) -> (Owned, FormsEnd<B::Error>, Rc<RefCell<SourceMap>>) {
        let heap = self.backend.heap();
        // The last value, held across each later form by a handle: it is the
        // answer when every later form fails, so a collection in one must not
        // free it (#605).
        let mut value = heap.borrow().hold(TaggedValue::UNSPECIFIED);
        // The form being evaluated, held from inside the context it is read
        // in through its evaluation, by one handle for the program (#839).
        let datum = heap.borrow().hold(TaggedValue::UNSPECIFIED);
        let source_map = Rc::new(RefCell::new(SourceMap::new()));
        let mut parser = match Parser::new_with_source_map_and_fold_case(
            input,
            Rc::from(source_name),
            source_map.clone(),
            *fold_case,
        ) {
            Ok(parser) => parser,
            Err(error) => {
                if let Some(span) = error.span() {
                    *fold_case = span.end.fold_case;
                }
                return (value, FormsEnd::Unreadable(error), source_map);
            }
        };
        loop {
            let read = patina_core::NoGcScope::with_cx(heap, |cx| {
                parser
                    .parse_next(cx)
                    .map(|read| read.map(|d| cx.set_held(&datum, d)))
            });
            *fold_case = parser.read_state().fold_case;
            match read {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "[may-collect][rooted] the outermost entry, so the backend's loop may \
                              collect. The parser holds no heap value between data (a datum's \
                              labels live only while it is read), and the heap's provenance is not \
                              a root, pruned by sweep. The datum's handle and the namespace's, the \
                              caller's, root them through the call (#839); `value`, the last \
                              result, is held across the form by a handle, which roots it (#605), \
                              and the answer is a handle"
                )]
                Ok(Some(())) => match self.backend.eval_in(env, &datum, Some(&source_map)) {
                    Ok(result) => value = result,
                    Err(error) => {
                        let stop = on_error(error, &source_map.borrow());
                        if let Some(error) = stop {
                            return (value, FormsEnd::Stopped(error), source_map);
                        }
                    }
                },
                Ok(None) => return (value, FormsEnd::Read, source_map),
                Err(error) => return (value, FormsEnd::Unreadable(error), source_map),
            }
        }
    }

    /// The value bound to `name` in the global environment, held by a
    /// handle; `None` when the name is unbound.
    ///
    /// ```
    /// # #[cfg(feature = "vm")]
    /// # {
    /// # use patina_interpreter::VmInterpreter;
    /// # let interp = VmInterpreter::new_vm();
    /// # interp.backend().add_library_search_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib"));
    /// interp.eval_program_owned("(import (scheme base)) (define kept (list 1 2))").unwrap();
    /// let kept = interp.lookup("kept").unwrap();
    /// interp.eval_program_owned("(set! kept #f)").unwrap();
    /// assert_eq!(interp.display_tagged(&kept), "(1 2)");
    /// # }
    /// ```
    pub fn lookup(&self, name: &str) -> Option<Owned> {
        let global = self.backend.global_namespace();
        let env = self.backend.heap().borrow().held_environment(&global);
        let value = NamespaceView::of(&env).get(self.backend.heap(), name)?;
        Some(self.hold(value))
    }

    /// Bind `name` to `value` in the global environment, as a program's
    /// `define` there does: code compiled before the definition calls the
    /// new value, on either backend, even where the name was a primitive's
    /// (#673). Panics on a handle another interpreter made.
    ///
    /// ```
    /// # #[cfg(feature = "vm")]
    /// # {
    /// # use patina_interpreter::VmInterpreter;
    /// # let interp = VmInterpreter::new_vm();
    /// # interp.backend().add_library_search_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib"));
    /// interp.eval_program_owned("(import (scheme base)) (define (head p) (car p))").unwrap();
    /// let replacement = interp.eval_str_owned("(lambda (p) 'replaced)").unwrap();
    /// interp.define("car", &replacement);
    /// let answer = interp.eval_str_owned("(head '(1 2))").unwrap();
    /// assert_eq!(interp.display_tagged(&answer), "replaced");
    /// # }
    /// ```
    pub fn define(&self, name: &str, value: impl AsValue) {
        let global = self.backend.global_namespace();
        value.with_owned(self.backend.heap(), |value| {
            self.backend.define_in(&global, name, value)
        });
    }

    /// Run `f` with a mutation context on the interpreter's heap, to read,
    /// allocate and store values as a primitive does (#710). It takes
    /// `&mut self`, so no evaluation runs inside it, and so no collection: a
    /// value is good for the whole of `f`, and leaves it only as a handle
    /// ([`Cx::hold`](patina_core::Cx::hold)).
    ///
    /// ```
    /// # #[cfg(feature = "vm")]
    /// # {
    /// # use patina_interpreter::VmInterpreter;
    /// use patina_core::Value;
    ///
    /// let mut interp = VmInterpreter::new_vm();
    /// let list = interp.with(|cx| {
    ///     let list = cx.list_from_iter([Value::fixnum(1), Value::fixnum(2)]);
    ///     cx.hold(list)
    /// });
    /// assert_eq!(interp.display_tagged(&list), "(1 2)");
    /// # }
    /// ```
    ///
    /// The cases below pin the brand at the embedding API (#709). A value
    /// leaves only as a handle:
    ///
    /// ```
    /// use patina_core::Value;
    /// use patina_interpreter::{Backend, Interpreter, Owned};
    ///
    /// fn made<B: Backend>(interp: &mut Interpreter<B>) -> Owned {
    ///     interp.with(|cx| {
    ///         let list = cx.list_from_iter([Value::fixnum(1)]);
    ///         cx.hold(list)
    ///     })
    /// }
    /// ```
    ///
    /// The value itself leaving, an error with no code to pin:
    ///
    /// ```compile_fail
    /// use patina_core::Value;
    /// use patina_interpreter::{Backend, Interpreter};
    ///
    /// fn made<B: Backend>(interp: &mut Interpreter<B>) {
    ///     let list = interp.with(|cx| cx.list_from_iter([Value::fixnum(1)]));
    /// }
    /// ```
    pub fn with<R>(&mut self, f: impl for<'gc> FnOnce(&mut patina_core::Cx<'gc>) -> R) -> R {
        patina_core::NoGcScope::with_cx(self.backend.heap(), f)
    }

    /// Apply the procedure `f` holds to the values `args` hold, as a
    /// program's application of it at the top level does (#710). Like the
    /// `eval_*` methods, it is a driver entry: the callee may collect while
    /// it runs, with its arguments rooted by their handles, and a
    /// continuation it captures behaves as one captured in a form. Panics on
    /// a handle another interpreter made.
    ///
    /// ```
    /// # #[cfg(feature = "vm")]
    /// # {
    /// # use patina_interpreter::VmInterpreter;
    /// use patina_core::Value;
    ///
    /// let mut interp = VmInterpreter::new_vm();
    /// # interp.backend().add_library_search_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib"));
    /// interp.eval_program_owned("(import (scheme base)) (define (twice x) (* 2 x))").unwrap();
    /// let twice = interp.lookup("twice").unwrap();
    /// let three = interp.with(|cx| cx.hold(Value::fixnum(3)));
    /// let six = interp.call(&twice, &[three]).unwrap();
    /// assert_eq!(interp.display_tagged(&six), "6");
    /// # }
    /// ```
    ///
    /// Inside [`Interpreter::with`] the interpreter is borrowed, so nothing
    /// that may collect can run there: a value made in `with` is passed to
    /// `call` as a handle, after it (#709).
    ///
    /// ```
    /// use patina_core::Value;
    /// use patina_interpreter::{Backend, Interpreter, InterpreterError, Owned};
    ///
    /// fn call_after<B: Backend>(
    ///     interp: &mut Interpreter<B>,
    ///     f: &Owned,
    /// ) -> Result<Owned, InterpreterError<B::Error>> {
    ///     let three = interp.with(|cx| cx.hold(Value::fixnum(3)));
    ///     interp.call(f, &[three])
    /// }
    /// ```
    ///
    /// The call made inside `with`:
    ///
    /// ```compile_fail,E0499
    /// use patina_core::Value;
    /// use patina_interpreter::{Backend, Interpreter, Owned};
    ///
    /// fn call_inside<B: Backend>(interp: &mut Interpreter<B>, f: &Owned) {
    ///     interp.with(|cx| {
    ///         let three = cx.hold(Value::fixnum(3));
    ///         let _ = interp.call(f, &[three]);
    ///     });
    /// }
    /// ```
    pub fn call(&mut self, f: &Owned, args: &[Owned]) -> Result<Owned, InterpreterError<B::Error>> {
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][rooted] the outermost entry, so the backend's run may collect. \
                      Holds nothing but the host's handles, which root the callee and its \
                      arguments through it, and the answer is a handle"
        )]
        let value = self.backend.call_owned(f, args);
        value.map_err(InterpreterError::Backend)
    }

    /// The value `handle` holds, raw: a bare `TaggedValue`, valid until the
    /// next evaluation. Keep the handle, not this, across one. Panics on a
    /// handle another interpreter made.
    pub fn raw_value(&self, handle: &Owned) -> TaggedValue {
        self.backend.heap().borrow().held(handle)
    }

    /// A handle on `value`, which this interpreter answered.
    fn hold(&self, value: TaggedValue) -> Owned {
        self.backend.heap().borrow().hold(value)
    }

    /// A new host namespace for the host to bind values in, held by a handle
    /// that roots it, and everything bound in it, until the handle is dropped
    /// (#620). A host namespace's parent is the global namespace (#835): what
    /// is defined or imported in it is a binding of its own, and every other
    /// name resolves in the global namespace by name, a global defined later
    /// included. It charges the heap for its tables as every namespace does,
    /// and counts among the heap's namespaces until it drops.
    ///
    /// ```
    /// # #[cfg(feature = "vm")]
    /// # {
    /// # use patina_interpreter::VmInterpreter;
    /// # let interp = VmInterpreter::new_vm();
    /// # interp.backend().add_library_search_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib"));
    /// # interp.eval_program_owned("(import (scheme base))").unwrap();
    /// let env = interp.new_environment();
    /// let value = interp.eval_str_owned("'(host 42)").unwrap();
    /// interp.define_in(&env, "held", &value);
    /// let held = interp.lookup_in(&env, "held").unwrap();
    /// assert_eq!(interp.display_tagged(&held), "(host 42)");
    /// assert!(interp.lookup("held").is_none());
    /// # }
    /// ```
    ///
    /// It replaces the routes #831 deprecated, by which a host could build
    /// an environment nothing roots, or hold any environment of the heap, a
    /// frame included: `Environment::with_parent`, `Heap::hold_environment`,
    /// and `Cx`'s `hold_environment` and `track_environment`. Each is pinned
    /// below under `#![deny(deprecated)]`, beside a twin that compiles with
    /// this method. A pin and its twin share their scaffolding, which calls
    /// nothing deprecated, so each pin fails for its own call alone.
    ///
    /// ```
    /// #![deny(deprecated)]
    /// use std::rc::Rc;
    /// use patina_interpreter::{Backend, Environment, Interpreter, OwnedEnvironment};
    /// fn host_environment<B: Backend>(interp: &mut Interpreter<B>) -> OwnedEnvironment {
    ///     let parent = Rc::new(Environment::with_heap(interp.backend().heap()));
    ///     drop(parent);
    ///     interp.new_environment()
    /// }
    /// ```
    ///
    /// `Environment::with_parent`:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use std::rc::Rc;
    /// use patina_interpreter::{Backend, Environment, Interpreter};
    /// fn host_environment<B: Backend>(interp: &mut Interpreter<B>) -> Environment {
    ///     let parent = Rc::new(Environment::with_heap(interp.backend().heap()));
    ///     Environment::with_parent(parent)
    /// }
    /// ```
    ///
    /// `Heap::hold_environment`:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use std::rc::Rc;
    /// use patina_interpreter::{Backend, Environment, Interpreter, OwnedEnvironment};
    /// fn host_environment<B: Backend>(interp: &mut Interpreter<B>) -> OwnedEnvironment {
    ///     let parent = Rc::new(Environment::with_heap(interp.backend().heap()));
    ///     interp.backend().heap().borrow().hold_environment(parent)
    /// }
    /// ```
    ///
    /// `Cx::hold_environment`:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use std::rc::Rc;
    /// use patina_interpreter::{Backend, Environment, Interpreter, OwnedEnvironment};
    /// fn host_environment<B: Backend>(interp: &mut Interpreter<B>) -> OwnedEnvironment {
    ///     let parent = Rc::new(Environment::with_heap(interp.backend().heap()));
    ///     interp.with(|cx| cx.hold_environment(parent))
    /// }
    /// ```
    ///
    /// `Cx::track_environment`:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use std::rc::Rc;
    /// use patina_interpreter::{Backend, Environment, Interpreter, OwnedEnvironment};
    /// fn host_environment<B: Backend>(interp: &mut Interpreter<B>) -> OwnedEnvironment {
    ///     let parent = Rc::new(Environment::with_heap(interp.backend().heap()));
    ///     interp.with(|cx| cx.track_environment(&parent));
    ///     interp.new_environment()
    /// }
    /// ```
    ///
    /// And `Heap::hold_global`, `Backend::global_namespace`'s route, which
    /// holds any environment of the heap as `hold_environment` does, a frame
    /// through it until 5e (#839):
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use std::rc::Rc;
    /// use patina_interpreter::{Backend, Environment, Interpreter, OwnedEnvironment};
    /// fn host_environment<B: Backend>(interp: &mut Interpreter<B>) -> OwnedEnvironment {
    ///     let parent = Rc::new(Environment::with_heap(interp.backend().heap()));
    ///     interp.backend().heap().borrow().hold_global(parent)
    /// }
    /// ```
    pub fn new_environment(&self) -> OwnedEnvironment {
        let global = self.backend.global_namespace();
        let heap = self.backend.heap().borrow();
        heap.new_host_namespace(&heap.held_environment(&global))
    }

    /// Bind `name` to `value` in the host environment `env`, as a program's
    /// `define` there does: [`Interpreter::define`] for a host environment.
    /// Panics on a handle another interpreter made.
    pub fn define_in(&self, env: &OwnedEnvironment, name: &str, value: impl AsValue) {
        value.with_owned(self.backend.heap(), |value| {
            self.backend.define_in(env, name, value)
        });
    }

    /// The value bound to `name` in the host environment `env`, or in the
    /// global environment when `env` does not bind it, held by a handle;
    /// `None` when neither does. Panics on a handle another interpreter
    /// made.
    pub fn lookup_in(&self, env: &OwnedEnvironment, name: &str) -> Option<Owned> {
        let env = self.backend.heap().borrow().held_environment(env);
        let value = NamespaceView::of(&env).get(self.backend.heap(), name)?;
        Some(self.hold(value))
    }

    /// The environment `env` holds, raw (a host namespace when it came from
    /// [`new_environment`](Self::new_environment)). The handle roots it, not
    /// this `Rc`: keep the handle while the environment is in use, and read
    /// a value from it, or write one, as raw. A frame built over it is refused by the
    /// VM, as one over the global environment is (#835). Panics on a handle
    /// another interpreter made.
    ///
    /// Deprecated (#839): the handle forms read, bind and evaluate in a host
    /// environment, and `backend().eval_in` evaluates a datum there; what
    /// none of them covers is the raw layer, which `Heap::held_environment`
    /// reaches through `backend().heap()`.
    ///
    /// ```
    /// #![deny(deprecated)]
    /// use patina_interpreter::{Backend, Interpreter, Owned};
    /// fn read<B: Backend>(interp: &Interpreter<B>) -> Option<Owned> {
    ///     let env = interp.new_environment();
    ///     interp.lookup_in(&env, "car")
    /// }
    /// ```
    ///
    /// Its own call:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use patina_interpreter::{Backend, Interpreter, Owned};
    /// fn read<B: Backend>(interp: &Interpreter<B>) -> Option<Owned> {
    ///     let env = interp.new_environment();
    ///     let _ = interp.raw_environment(&env);
    ///     None
    /// }
    /// ```
    #[deprecated(
        note = "use `lookup_in`, `define_in`, `eval_str_in` or `eval_program_in`, or \
                `backend().eval_in`; `Heap::held_environment`, through `backend().heap()`, is the \
                raw layer (#839)"
    )]
    pub fn raw_environment(&self, env: &OwnedEnvironment) -> Rc<Environment> {
        self.backend.heap().borrow().held_environment(env)
    }

    /// Evaluate a string containing one expression in the host environment
    /// `env`, and answer a handle on its value: [`Interpreter::eval_str_owned`]
    /// in `env` rather than the global environment (#620). What it defines
    /// stays in `env`, and what it imports is bound there. On the VM, a
    /// handle that holds a frame (from the deprecated `hold_environment`)
    /// answers an error naming its kind (#835). Panics on a handle another
    /// interpreter made.
    pub fn eval_str_in(
        &self,
        env: &OwnedEnvironment,
        input: &str,
    ) -> Result<Owned, InterpreterError<B::Error>> {
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][rooted] `eval_str_in_env` in the host environment, which its \
                      handle roots: holds nothing across it, and it answers a handle"
        )]
        let (result, _) = self.eval_str_in_env(input, "<eval>", env);
        result
    }

    /// Evaluate every form of a program in the host environment `env`, and
    /// answer a handle on the last result:
    /// [`Interpreter::eval_program_owned`] in `env` rather than the global
    /// environment (#620). What the program defines stays in `env`, and what
    /// it imports is bound there. On the VM, a handle that holds a frame
    /// (from the deprecated `hold_environment`) answers an error naming its
    /// kind (#835). Panics on a handle another interpreter made.
    ///
    /// ```
    /// # #[cfg(feature = "vm")]
    /// # {
    /// # use patina_interpreter::VmInterpreter;
    /// # let interp = VmInterpreter::new_vm();
    /// # interp.backend().add_library_search_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib"));
    /// # interp.eval_program_owned("(import (scheme base))").unwrap();
    /// let env = interp.new_environment();
    /// let answer = interp.eval_program_in(&env, "(define y 40) (+ y 2)").unwrap();
    /// assert_eq!(interp.display_tagged(&answer), "42");
    /// assert!(interp.lookup_in(&env, "y").is_some());
    /// assert!(interp.lookup("y").is_none());
    /// # }
    /// ```
    pub fn eval_program_in(
        &self,
        env: &OwnedEnvironment,
        input: &str,
    ) -> Result<Owned, InterpreterError<B::Error>> {
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][rooted] `eval_program_in_env` in the host environment, which \
                      its handle roots: holds nothing across it"
        )]
        let (result, _) = self.eval_program_in_env(input, "<eval>", &mut false, env);
        result
    }

    /// The interpreter's global environment, shared with its backend.
    ///
    /// The raw layer (#605): what it holds and answers are bare
    /// `TaggedValue`s. A value read from it is rooted only while the name
    /// stays bound to it, so once the program rebinds the name a later
    /// evaluation that collects can free it; [`Interpreter::lookup`] answers
    /// a handle instead. A frame a host builds over it is not rooted between
    /// calls (#620), and the VM refuses to evaluate in one, answering an
    /// error naming its kind, where the tree-walker evaluates one by name;
    /// [`Interpreter::new_environment`] answers a host namespace over it
    /// that is rooted, which both evaluate in (#835).
    ///
    /// Its `define` and `set` are raw too: they write the binding and
    /// nothing else. The VM compiles a call to a primitive's binding into a
    /// fast path, which such a write does not turn off, so code compiled
    /// before a host writes over a primitive's name goes on calling the
    /// primitive (#673). [`Interpreter::define`] binds through the backend,
    /// which turns it off.
    ///
    /// Deprecated (#839): [`Interpreter::lookup`] and [`Interpreter::define`]
    /// read and bind globals, and `backend().global_namespace()` answers a
    /// handle on the global namespace; `Heap::held_environment` on it,
    /// through `backend().heap()`, is the raw layer.
    ///
    /// ```
    /// #![deny(deprecated)]
    /// use patina_interpreter::{Backend, Interpreter, Owned};
    /// fn read<B: Backend>(interp: &Interpreter<B>) -> Option<Owned> {
    ///     interp.lookup("car")
    /// }
    /// ```
    ///
    /// Its own call:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use patina_interpreter::{Backend, Interpreter, Owned};
    /// fn read<B: Backend>(interp: &Interpreter<B>) -> Option<Owned> {
    ///     let _ = interp.global_env();
    ///     None
    /// }
    /// ```
    #[deprecated(
        note = "use `lookup` and `define` for globals, or `backend().global_namespace()` for a \
                handle; `Heap::held_environment` on it, through `backend().heap()`, is the raw \
                layer (#839)"
    )]
    pub fn global_env(&self) -> Rc<Environment> {
        let global = self.backend.global_namespace();
        self.backend.heap().borrow().held_environment(&global)
    }

    /// The heap the interpreter's values live on, raw: an environment keeps
    /// no handle to its heap (#704), so a host that reads one raw, through
    /// `backend().global_namespace()` and `Heap::held_environment`, reads
    /// it here. Keep values across an
    /// evaluation in handles ([`Owned`]), not in words read off it.
    ///
    /// Deprecated (#831). Its uses have typed replacements:
    /// - [`Interpreter::gc_stats`] for the heap's counts;
    /// - [`Interpreter::take_interrupt`] to clear a pending signal;
    /// - [`Interpreter::interrupt_handle`], [`Interpreter::external_bytes`] and
    ///   [`Interpreter::display_notation`];
    /// - [`Interpreter::with`] for a context.
    ///
    /// What none of them covers is the raw layer, outside the embedding API's
    /// promise: `backend().heap()` reaches it.
    ///
    /// ```
    /// #![deny(deprecated)]
    /// use patina_interpreter::{Backend, Interpreter};
    /// fn collections<B: Backend>(interp: &Interpreter<B>) -> u64 {
    ///     interp.gc_stats().collections
    /// }
    /// ```
    ///
    /// Its own call:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use patina_interpreter::{Backend, Interpreter};
    /// fn collections<B: Backend>(interp: &Interpreter<B>) -> u64 {
    ///     interp.heap().borrow().gc_collections()
    /// }
    /// ```
    #[deprecated(
        note = "use `gc_stats()` for the heap's counts, `take_interrupt()` to clear a pending \
                signal, and `interrupt_handle()`, `external_bytes()`, `display_notation()` or \
                `with()`; `backend().heap()` is the raw layer, outside the promise (#831)"
    )]
    pub fn heap(&self) -> &patina_core::SharedHeap {
        self.backend.heap()
    }

    /// The heap's counts, read at once: what `(patina debug)`'s `(gc-stats)`
    /// reports under the keys of the same names, and the handles alive. A
    /// host reads them here without evaluating, where a `(gc-stats)` call may
    /// itself collect (#831).
    pub fn gc_stats(&self) -> GcCounts {
        let heap = self.backend.heap().borrow();
        GcCounts {
            collections: heap.gc_collections(),
            handles: heap.handle_count(),
            external_bytes: heap.external_bytes(),
            deferred_collections: heap.gc_deferred_collections(),
            ports: heap.port_entries(),
        }
    }

    /// Clear a [`event::SIGNAL`] posted while nothing ran, and answer whether
    /// there was one (#831). Without it the post stops the next evaluation at
    /// its start ([`Interpreter::interrupt_handle`]). A host calls it between
    /// evaluations, for a Ctrl-C that arrived after its evaluation's last
    /// poll, as the REPL does once it stops forwarding SIGINT. A collection
    /// posted stays posted, for the next evaluation to run, and an event
    /// posted from elsewhere that nothing services yet is dropped with the
    /// signal.
    pub fn take_interrupt(&self) -> bool {
        self.backend.heap().borrow().mutator().take_signal()
    }

    /// A weak observer of the interpreter's heap, which answers whether the
    /// heap is gone once the interpreter is dropped: for the teardown tests,
    /// which `heap()`'s deprecation took their `Rc::downgrade` from (#831).
    #[doc(hidden)]
    pub fn heap_probe(&self) -> HeapProbe {
        HeapProbe(self.backend.heap().downgrade())
    }

    /// A handle that interrupts this interpreter from anywhere: another
    /// thread, a timer, a signal handler (#701). Its
    /// [`post`](InterruptHandle::post) of [`event::SIGNAL`] raises a
    /// non-continuable `&interrupt` at the running evaluation's next poll,
    /// which `(patina interrupt)`'s `interrupt?` recognises and which is not
    /// an error object; unhandled, the evaluation answers an error whose
    /// diagnostic kind is `interrupt`. A post while nothing runs stops the
    /// next evaluation at its start. The handle is `Send + Sync + Clone`, and
    /// outlives the interpreter harmlessly: its posts then do nothing.
    /// [`InterruptHandle::forward_sigint`] makes Ctrl-C post it.
    pub fn interrupt_handle(&self) -> InterruptHandle {
        self.backend.heap().borrow().interrupt_handle()
    }

    /// An accounter for the bytes the host holds outside the heap on its
    /// values' behalf (#710): what it charges counts toward the next
    /// collection like an allocation, so a host whose primitives keep large
    /// buffers for small objects is collected as often as their size asks.
    /// Whatever it still holds when dropped is given back.
    ///
    /// ```
    /// # #[cfg(feature = "vm")]
    /// # {
    /// # use patina_interpreter::VmInterpreter;
    /// let interp = VmInterpreter::new_vm();
    /// // The heap's namespaces charge their tables too.
    /// let before = interp.gc_stats().external_bytes;
    /// let mut buffers = interp.external_bytes();
    /// buffers.increase(1 << 20);
    /// assert_eq!(interp.gc_stats().external_bytes, before + (1 << 20));
    /// drop(buffers);
    /// assert_eq!(interp.gc_stats().external_bytes, before);
    /// # }
    /// ```
    pub fn external_bytes(&self) -> patina_core::heap::ExternalAccounter {
        let bytes = self.backend.heap().borrow().external_bytes_handle();
        patina_core::heap::ExternalAccounter::new(bytes)
    }

    /// Format a value for display using write notation (machine-readable):
    /// a bare `TaggedValue`, or a handle ([`Owned`]) this interpreter made.
    ///
    /// Uses the datum writer which properly handles all TaggedValue types
    /// including heap pairs, vectors, strings, and circular structures.
    /// Multiple values (from `values`) are unpacked and displayed one per line.
    /// [`Interpreter::display_notation`] is the same in `display`'s notation.
    pub fn display_tagged(&self, value: impl AsValue) -> String {
        self.render(value, format_write_tagged)
    }

    /// [`Interpreter::display_tagged`] in `display`'s notation (#831): a
    /// string without its quotes, a character as itself. Multiple values are
    /// unpacked one per line, as there.
    ///
    /// ```
    /// # #[cfg(feature = "vm")]
    /// # {
    /// use patina_interpreter::VmInterpreter;
    /// let interp = VmInterpreter::new_vm();
    /// let value = interp.eval_str_owned("\"held\"").unwrap();
    /// assert_eq!(interp.display_notation(&value), "held");
    /// assert_eq!(interp.display_tagged(&value), "\"held\"");
    /// # }
    /// ```
    pub fn display_notation(&self, value: impl AsValue) -> String {
        self.render(value, format_display_tagged)
    }

    /// `value` written by `write`, each of several values on its own line
    /// (R7RS).
    fn render(&self, value: impl AsValue, write: fn(TaggedValue, &SharedHeap) -> String) -> String {
        let heap = self.backend.heap();
        let tv = value.value_in(&heap.borrow());
        let vals = heap.borrow().get_values(tv).map(|v| v.to_vec());
        match vals {
            Some(vals) => vals
                .iter()
                .map(|v| write(*v, heap))
                .collect::<Vec<_>>()
                .join("\n"),
            None => write(tv, heap),
        }
    }

    /// Get a reference to the underlying backend
    ///
    /// This allows access to backend-specific functionality that's not
    /// part of the generic `Backend` trait. The `Backend` trait's methods are
    /// inside the embedding API's promise, changing only by #601's
    /// convention. The old ones' words are the raw layer (#605): they take
    /// and answer bare `TaggedValue`s and environments, which nothing roots
    /// between calls. A backend's own inherent methods are raw, but for its
    /// setup (`new`, `with_fs`, `Default`, the search paths and
    /// `bootstrap_error`), and `backend().heap()` reaches
    /// [`Heap`](patina_core::Heap)'s raw methods (#831).
    ///
    /// Four of the trait's methods take and answer handles (S1, #839):
    /// `eval_in`, `define_in`, `call_owned` and `global_namespace`, provided
    /// over the old ones, which are deprecated for callers. They compile
    /// under `#![deny(deprecated)]`, through a generic bound and through
    /// `dyn Backend`, which keeps the trait dyn-compatible:
    ///
    /// ```
    /// #![deny(deprecated)]
    /// use patina_interpreter::{Backend, EvalError, Interpreter, Owned, TaggedValue};
    /// fn handles<B: Backend>(interp: &Interpreter<B>) -> Result<Owned, B::Error> {
    ///     let backend = interp.backend();
    ///     let global = backend.global_namespace();
    ///     let datum = backend.heap().borrow().hold(TaggedValue::fixnum(42));
    ///     backend.define_in(&global, "answer", &datum);
    ///     let value = backend.eval_in(&global, &datum, None)?;
    ///     backend.call_owned(&value, &[])
    /// }
    /// fn through_dyn(backend: &dyn Backend<Error = EvalError>) -> Result<Owned, EvalError> {
    ///     let global = backend.global_namespace();
    ///     let datum = backend.heap().borrow().hold(TaggedValue::fixnum(42));
    ///     backend.define_in(&global, "answer", &datum);
    ///     let value = backend.eval_in(&global, &datum, None)?;
    ///     backend.call_owned(&value, &[])
    /// }
    /// ```
    ///
    /// Each deprecated method is pinned below under `#![deny(deprecated)]`,
    /// beside a twin that compiles. A pin and its twin share their
    /// scaffolding, which calls nothing deprecated: the raw environment
    /// through `Heap::held_environment` of `global_namespace()`, the raw
    /// layer, and a word and a source map. So each pin fails for its own
    /// call alone.
    ///
    /// ```
    /// #![deny(deprecated)]
    /// use std::{cell::RefCell, rc::Rc};
    /// use patina_interpreter::{Backend, Interpreter, SourceMap, TaggedValue};
    /// fn new<B: Backend>(interp: &Interpreter<B>) {
    ///     let backend = interp.backend();
    ///     let global = backend.global_namespace();
    ///     let env = backend.heap().borrow().held_environment(&global);
    ///     let word = TaggedValue::fixnum(42);
    ///     let map = Rc::new(RefCell::new(SourceMap::new()));
    ///     let datum = backend.heap().borrow().hold(word);
    ///     let _ = backend.eval_in(&global, &datum, None);
    ///     let _ = backend.eval_in(&global, &datum, Some(&map));
    ///     backend.define_in(&global, "answer", &datum);
    ///     let _ = backend.call_owned(&datum, &[]);
    ///     drop(env);
    /// }
    /// ```
    ///
    /// `Backend::eval`:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use std::{cell::RefCell, rc::Rc};
    /// use patina_interpreter::{Backend, Interpreter, SourceMap, TaggedValue};
    /// fn old<B: Backend>(interp: &Interpreter<B>) {
    ///     let backend = interp.backend();
    ///     let global = backend.global_namespace();
    ///     let env = backend.heap().borrow().held_environment(&global);
    ///     let word = TaggedValue::fixnum(42);
    ///     let map = Rc::new(RefCell::new(SourceMap::new()));
    ///     let _ = backend.eval(word, &env);
    ///     drop(map);
    /// }
    /// ```
    ///
    /// `Backend::eval_global`:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use std::{cell::RefCell, rc::Rc};
    /// use patina_interpreter::{Backend, Interpreter, SourceMap, TaggedValue};
    /// fn old<B: Backend>(interp: &Interpreter<B>) {
    ///     let backend = interp.backend();
    ///     let global = backend.global_namespace();
    ///     let env = backend.heap().borrow().held_environment(&global);
    ///     let word = TaggedValue::fixnum(42);
    ///     let map = Rc::new(RefCell::new(SourceMap::new()));
    ///     let _ = backend.eval_global(word);
    ///     drop((env, map));
    /// }
    /// ```
    ///
    /// `Backend::eval_with_source_map`:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use std::{cell::RefCell, rc::Rc};
    /// use patina_interpreter::{Backend, Interpreter, SourceMap, TaggedValue};
    /// fn old<B: Backend>(interp: &Interpreter<B>) {
    ///     let backend = interp.backend();
    ///     let global = backend.global_namespace();
    ///     let env = backend.heap().borrow().held_environment(&global);
    ///     let word = TaggedValue::fixnum(42);
    ///     let map = Rc::new(RefCell::new(SourceMap::new()));
    ///     let _ = backend.eval_with_source_map(word, &env, &map);
    /// }
    /// ```
    ///
    /// `Backend::define`:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use std::{cell::RefCell, rc::Rc};
    /// use patina_interpreter::{Backend, Interpreter, SourceMap, TaggedValue};
    /// fn old<B: Backend>(interp: &Interpreter<B>) {
    ///     let backend = interp.backend();
    ///     let global = backend.global_namespace();
    ///     let env = backend.heap().borrow().held_environment(&global);
    ///     let word = TaggedValue::fixnum(42);
    ///     let map = Rc::new(RefCell::new(SourceMap::new()));
    ///     backend.define(&env, "answer", word);
    ///     drop(map);
    /// }
    /// ```
    ///
    /// `Backend::call`:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use std::{cell::RefCell, rc::Rc};
    /// use patina_interpreter::{Backend, Interpreter, SourceMap, TaggedValue};
    /// fn old<B: Backend>(interp: &Interpreter<B>) {
    ///     let backend = interp.backend();
    ///     let global = backend.global_namespace();
    ///     let env = backend.heap().borrow().held_environment(&global);
    ///     let word = TaggedValue::fixnum(42);
    ///     let map = Rc::new(RefCell::new(SourceMap::new()));
    ///     let _ = backend.call(word, &[]);
    ///     drop((env, map));
    /// }
    /// ```
    ///
    /// `Backend::global_env`:
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use std::{cell::RefCell, rc::Rc};
    /// use patina_interpreter::{Backend, Interpreter, SourceMap, TaggedValue};
    /// fn old<B: Backend>(interp: &Interpreter<B>) {
    ///     let backend = interp.backend();
    ///     let global = backend.global_namespace();
    ///     let env = backend.heap().borrow().held_environment(&global);
    ///     let word = TaggedValue::fixnum(42);
    ///     let map = Rc::new(RefCell::new(SourceMap::new()));
    ///     let _ = backend.global_env();
    ///     drop((env, word, map));
    /// }
    /// ```
    ///
    /// An implementor sees none of this: rustc does not warn an
    /// implementation of a deprecated method, so a backend that implements
    /// the methods the trait requires (`eval`, `global_env` and `heap`, the
    /// first two until stage 5e) compiles under `#![deny(deprecated)]`, and so
    /// does one that also overrides the four handle methods from its own
    /// state:
    ///
    /// ```
    /// #![deny(deprecated)]
    /// use std::{cell::RefCell, rc::Rc};
    /// use patina_interpreter::{
    ///     Backend, Environment, EvalError, Owned, OwnedEnvironment, SharedHeap, SourceMap,
    ///     TaggedValue,
    /// };
    /// struct Required(Rc<Environment>, SharedHeap);
    /// impl Backend for Required {
    ///     type Error = EvalError;
    ///     fn eval(&self, datum: TaggedValue, _: &Rc<Environment>) -> Result<TaggedValue, EvalError> {
    ///         Ok(datum)
    ///     }
    ///     fn global_env(&self) -> &Rc<Environment> {
    ///         &self.0
    ///     }
    ///     fn heap(&self) -> &SharedHeap {
    ///         &self.1
    ///     }
    /// }
    /// struct Overriding(Rc<Environment>, SharedHeap);
    /// impl Backend for Overriding {
    ///     type Error = EvalError;
    ///     fn eval(&self, datum: TaggedValue, _: &Rc<Environment>) -> Result<TaggedValue, EvalError> {
    ///         Ok(datum)
    ///     }
    ///     fn global_env(&self) -> &Rc<Environment> {
    ///         &self.0
    ///     }
    ///     fn heap(&self) -> &SharedHeap {
    ///         &self.1
    ///     }
    ///     fn eval_in(
    ///         &self,
    ///         _: &OwnedEnvironment,
    ///         expr: &Owned,
    ///         _: Option<&Rc<RefCell<SourceMap>>>,
    ///     ) -> Result<Owned, EvalError> {
    ///         let heap = self.1.borrow();
    ///         Ok(heap.hold(heap.held(expr)))
    ///     }
    ///     fn define_in(&self, env: &OwnedEnvironment, name: &str, value: &Owned) {
    ///         let (env, value) = {
    ///             let heap = self.1.borrow();
    ///             (heap.held_environment(env), heap.held(value))
    ///         };
    ///         env.define(&self.1, name.to_string(), value);
    ///     }
    ///     fn call_owned(&self, f: &Owned, _: &[Owned]) -> Result<Owned, EvalError> {
    ///         let heap = self.1.borrow();
    ///         Ok(heap.hold(heap.held(f)))
    ///     }
    ///     fn global_namespace(&self) -> OwnedEnvironment {
    ///         self.1.borrow().hold_namespace(Rc::clone(&self.0))
    ///     }
    /// }
    /// ```
    ///
    /// It warns a call of one, in an implementation too: a handle method
    /// written over `self.global_env()` fails under `#![deny(deprecated)]`.
    ///
    /// ```compile_fail
    /// #![deny(deprecated)]
    /// use std::rc::Rc;
    /// use patina_interpreter::{Backend, Environment, EvalError, OwnedEnvironment, SharedHeap, TaggedValue};
    /// struct OverGlobalEnv(Rc<Environment>, SharedHeap);
    /// impl Backend for OverGlobalEnv {
    ///     type Error = EvalError;
    ///     fn eval(&self, datum: TaggedValue, _: &Rc<Environment>) -> Result<TaggedValue, EvalError> {
    ///         Ok(datum)
    ///     }
    ///     fn global_env(&self) -> &Rc<Environment> {
    ///         &self.0
    ///     }
    ///     fn heap(&self) -> &SharedHeap {
    ///         &self.1
    ///     }
    ///     fn global_namespace(&self) -> OwnedEnvironment {
    ///         self.1.borrow().hold_namespace(Rc::clone(self.global_env()))
    ///     }
    /// }
    /// ```
    pub fn backend(&self) -> &B {
        &self.backend
    }
}

/// Convenience type alias for interpreter with tree-walking backend
///
/// This explicitly selects the tree-walker. The recommended default is
/// `VmInterpreter`, matching the CLI.
///
/// # Example
///
/// ```
/// use patina_interpreter::TreeWalkInterpreter;
/// let interp = TreeWalkInterpreter::new_tree_walker();
/// let value = interp.eval_str_owned("42").unwrap();
/// assert_eq!(interp.display_tagged(&value), "42");
/// ```
#[cfg(feature = "tree-walker")]
pub type TreeWalkInterpreter = Interpreter<TreeWalker>;

/// Host primitives (#710), on a backend that takes them: both machines do.
impl<B: Backend + HostPrimitives> Interpreter<B> {
    /// Register the host primitive `name`, exported from the library `lib`,
    /// which a program then imports to call it (#710). The first registration
    /// in `lib` makes the library, and a later one adds to it; a program
    /// that imported `lib` before reaches only what was registered then.
    ///
    /// The primitive is called as a built-in one is: through a context the
    /// machine makes for the call, beneath which nothing collects and nothing
    /// calls Scheme, so it may allocate and store but never call back. One
    /// that needs to call a procedure is resumable
    /// ([`Interpreter::register_resumable`]).
    ///
    /// Refused for a library of the bundled namespaces (`scheme`, `srfi`,
    /// `patina`), for one loaded otherwise or that a search path finds, and
    /// for a name `lib` already exports. A primitive's name is kept for the
    /// interpreter's life.
    ///
    /// ```
    /// # #[cfg(feature = "vm")]
    /// # {
    /// # use patina_interpreter::VmInterpreter;
    /// use patina_core::{Cx, Value};
    /// use patina_interpreter::{Arity, EvalError, PrimClass, PrimSpec};
    ///
    /// fn add<'gc>(_: &mut Cx<'gc>, args: &[Value<'gc>]) -> Result<Value<'gc>, EvalError> {
    ///     match (args[0].as_fixnum(), args[1].as_fixnum()) {
    ///         (Some(a), Some(b)) => Ok(Value::fixnum(a + b)),
    ///         _ => Err(EvalError::TypeError("host-add: expected fixnums".into())),
    ///     }
    /// }
    ///
    /// let mut interp = VmInterpreter::new_vm();
    /// # interp.backend().add_library_search_path(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../lib"));
    /// let spec = PrimSpec { f: add, arity: Arity::Exact(2), class: PrimClass::Leaf };
    /// interp.register_primitive(&["host", "math"], "host-add", spec).unwrap();
    /// let sum = interp.eval_program_owned("(import (host math)) (host-add 1 2)").unwrap();
    /// assert_eq!(interp.display_tagged(&sum), "3");
    /// # }
    /// ```
    pub fn register_primitive(
        &mut self,
        lib: &[&str],
        name: &str,
        spec: PrimSpec,
    ) -> Result<(), RegisterError> {
        let library: Vec<String> = lib.iter().map(|part| part.to_string()).collect();
        let primitive = patina_primitives::PrimitiveFn::new_cx(
            kept(library.join(".")),
            kept(name.to_string()),
            spec.arity,
            "",
            spec.f,
        )
        .with_class(spec.class);
        self.backend.register_host_primitive(&library, primitive)
    }

    /// Register the resumable host primitive `name`, exported from `lib`
    /// (#710): a primitive that calls a procedure by asking the machine to.
    /// `start` runs on the arguments, and `resume` each time a call it asked
    /// for (`Step::Call`) returns, so a continuation captured in the callee
    /// and re-entered after the primitive returned resumes it, as chibi and
    /// Gauche resume such a call (#471). Its class is `Transfer`. Refused as
    /// [`Interpreter::register_primitive`] is.
    pub fn register_resumable(
        &mut self,
        lib: &[&str],
        name: &str,
        arity: Arity,
        start: ResumableStart,
        resume: ResumableResume,
    ) -> Result<(), RegisterError> {
        let library: Vec<String> = lib.iter().map(|part| part.to_string()).collect();
        let primitive = patina_primitives::PrimitiveFn::new_resumable(
            kept(library.join(".")),
            kept(name.to_string()),
            arity,
            "",
            start,
            resume,
        )
        .with_class(PrimClass::Transfer);
        self.backend.register_host_primitive(&library, primitive)
    }
}

/// `s` for the interpreter's life: the registry names a primitive by a
/// `&'static str`, so a host's name is kept once, at its registration.
fn kept(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

// Specialized implementation for TreeWalker backend
#[cfg(feature = "tree-walker")]
impl Interpreter<TreeWalker> {
    /// Create a new interpreter with the TreeWalker backend
    ///
    /// This initializes an interpreter with full R7RS continuation support
    /// including call/cc, dynamic-wind, and exception handling.
    ///
    /// This is a convenience method that's equivalent to:
    /// ```
    /// use patina_interpreter::{Interpreter, TreeWalker};
    /// let interp = Interpreter::new(TreeWalker::new());
    /// ```
    pub fn new_tree_walker() -> Self {
        Self::new(TreeWalker::new())
    }

    /// Create an interpreter with a custom filesystem.
    pub fn new_tree_walker_with_fs(fs: std::sync::Arc<dyn patina_core::FileSystem>) -> Self {
        Self::new(TreeWalker::with_fs(fs))
    }

    /// A tree-walker interpreter under `config` (#907). The tree-walker
    /// keeps no stack cap and ignores [`HeapConfig::max_stack`]; see
    /// [`Interpreter::new_vm_with_config`] for the configuration's use.
    pub fn new_tree_walker_with_config(config: &HeapConfig) -> Self {
        Self::new(TreeWalker::with_config(config))
    }

    /// Create an interpreter from an existing evaluator (TreeWalker-specific)
    ///
    /// This is useful for tests that need to configure the evaluator
    /// before creating the interpreter (e.g., adding search paths).
    ///
    /// This method is only available when using the TreeWalker backend.
    pub fn from_evaluator(evaluator: Evaluator) -> Self {
        Interpreter {
            backend: TreeWalker::from_evaluator(evaluator),
        }
    }

    /// Get a reference to the underlying evaluator (TreeWalker-specific)
    ///
    /// This provides access to evaluator-specific functionality.
    /// For generic backend access, use `backend()` instead. The evaluator's
    /// setup (`add_library_search_path`, `prepend_library_search_path`,
    /// `bootstrap_error`) is inside the embedding API's promise; its other
    /// methods and its pub fields are the raw layer (#605, #831; see
    /// [`Evaluator`]).
    ///
    /// This method is only available when using the TreeWalker backend.
    pub fn evaluator(&self) -> &Evaluator {
        self.backend.evaluator()
    }
}

// Implement Default only for TreeWalker backend
#[cfg(feature = "tree-walker")]
impl Default for Interpreter<TreeWalker> {
    fn default() -> Self {
        Self::new_tree_walker()
    }
}

/// Recommended embedding type, using the same VM backend as the CLI.
#[cfg(feature = "vm")]
pub type VmInterpreter = Interpreter<VmBackend>;

#[cfg(feature = "vm")]
impl Interpreter<VmBackend> {
    /// Construct the recommended VM interpreter. Its memory settings are
    /// the environment's ([`HeapConfig::from_env`]: `PATINA_STACK_MAX`, the
    /// stack's cap); [`Interpreter::new_vm_with_config`] takes the host's
    /// own instead.
    ///
    /// # Panics
    ///
    /// Where `PATINA_STACK_MAX` is set to something that is not a size, as
    /// [`HeapConfig::from_env`] does: a host that would rather report it
    /// calls [`HeapConfig::try_from_env`] and passes the configuration.
    pub fn new_vm() -> Self {
        Self::new(VmBackend::new())
    }

    /// Construct a VM interpreter with a host-supplied filesystem.
    pub fn new_vm_with_fs(fs: std::sync::Arc<dyn patina_core::FileSystem>) -> Self {
        Self::new(VmBackend::with_fs(fs))
    }

    /// Construct a VM interpreter under `config` (#907): what the host set
    /// in it holds, whatever the process's environment says, and the rest
    /// takes its default. [`Interpreter::new_vm`] reads the environment
    /// instead ([`HeapConfig::from_env`]: `PATINA_STACK_MAX`).
    ///
    /// ```
    /// use patina_interpreter::{HeapConfig, Interpreter};
    /// // A sandboxed interpreter whose stack may take 64 MiB: a call that
    /// // takes it to within 1 MiB of that raises `&stack-exhausted`.
    /// let interp = Interpreter::new_vm_with_config(HeapConfig::new().max_stack(64 << 20));
    /// # drop(interp);
    /// ```
    ///
    /// The configuration is read here and not kept: build it, pass it, and
    /// reuse or drop it.
    pub fn new_vm_with_config(config: &HeapConfig) -> Self {
        Self::new(VmBackend::with_config(config))
    }

    /// [`Interpreter::new_vm_with_config`] with a host-supplied filesystem.
    pub fn new_vm_with_fs_and_config(
        fs: std::sync::Arc<dyn patina_core::FileSystem>,
        config: &HeapConfig,
    ) -> Self {
        Self::new(VmBackend::with_fs_and_config(fs, config))
    }
}

/// Combined error type for the interpreter
///
/// Generic over the backend error type, allowing different backends
/// to provide their own error types while maintaining a consistent
/// high-level error API.
#[derive(Debug, thiserror::Error)]
pub enum InterpreterError<E: std::error::Error> {
    #[error("Parse error: {0}")]
    Parse(ParseError),

    #[error("Lex error: {0}")]
    Lex(LexError),

    #[error("Desugar error: {0}")]
    Desugar(DesugarError),

    #[error("Backend error: {0}")]
    Backend(E),
}

// From implementations for frontend errors
impl<E: std::error::Error> From<ParseError> for InterpreterError<E> {
    fn from(e: ParseError) -> Self {
        InterpreterError::Parse(e)
    }
}

impl<E: std::error::Error> From<LexError> for InterpreterError<E> {
    fn from(e: LexError) -> Self {
        InterpreterError::Lex(e)
    }
}

impl<E: std::error::Error> From<DesugarError> for InterpreterError<E> {
    fn from(e: DesugarError) -> Self {
        InterpreterError::Desugar(e)
    }
}

impl<E: std::error::Error + patina_runtime::HasDiagnostic> patina_runtime::HasDiagnostic
    for InterpreterError<E>
{
    fn diagnostic(&self) -> patina_runtime::Diagnostic {
        match self {
            Self::Parse(error) => error.diagnostic(),
            Self::Lex(error) => patina_runtime::Diagnostic::new(
                patina_runtime::DiagnosticKind::Parse,
                error.to_string(),
            ),
            Self::Desugar(error) => error.diagnostic(),
            Self::Backend(error) => error.diagnostic(),
        }
    }
}

#[cfg(all(test, feature = "tree-walker"))]
#[expect(
    clippy::disallowed_methods,
    reason = "[test] unit tests evaluate through the interpreter from outside any loop, as an \
              embedder does, and none reads a value from one evaluation after another that may \
              collect (#605's shape)"
)]
// The deprecated bare-value forms, which these tests still cover until stage
// 5e removes them (#605).
#[allow(deprecated)]
mod tests {
    use super::*;

    #[test]
    fn test_interpreter_with_tree_walker() {
        let interp = Interpreter::new(TreeWalker::new());
        let result = interp.eval_str("42").unwrap();
        assert_eq!(result.as_fixnum(), Some(42));
    }

    #[test]
    fn test_tree_walk_interpreter_alias() {
        let interp = TreeWalkInterpreter::new_tree_walker();
        let result = interp.eval_str("42").unwrap();
        assert_eq!(result.as_fixnum(), Some(42));
    }

    #[test]
    fn test_interpreter_default() {
        let interp = TreeWalkInterpreter::default();
        let result = interp.eval_str("(+ 1 2)").unwrap();
        assert_eq!(result.as_fixnum(), Some(3));
    }

    #[test]
    fn test_eval_program() {
        let interp = TreeWalkInterpreter::new_tree_walker();
        let result = interp
            .eval_program("(define x 10) (define y 20) (+ x y)")
            .unwrap();
        assert_eq!(result.as_fixnum(), Some(30));
    }

    #[test]
    fn test_eval_str_quote() {
        let interp = TreeWalkInterpreter::new_tree_walker();
        let result = interp.eval_str("'hello").unwrap();
        assert_eq!(interp.display_tagged(result), "hello");
    }

    #[test]
    fn test_eval_str_if() {
        let interp = TreeWalkInterpreter::new_tree_walker();
        let result = interp.eval_str("(if #t 1 2)").unwrap();
        assert_eq!(result.as_fixnum(), Some(1));

        let result = interp.eval_str("(if #f 1 2)").unwrap();
        assert_eq!(result.as_fixnum(), Some(2));
    }

    #[test]
    fn test_eval_lambda() {
        let interp = TreeWalkInterpreter::new_tree_walker();
        let result = interp
            .eval_program("(define f (lambda (x) (+ x 1))) (f 41)")
            .unwrap();
        assert_eq!(result.as_fixnum(), Some(42));
    }

    #[test]
    fn test_eval_begin() {
        let interp = TreeWalkInterpreter::new_tree_walker();
        let result = interp.eval_str("(begin 1 2 3)").unwrap();
        assert_eq!(result.as_fixnum(), Some(3));
    }

    #[test]
    fn test_eval_set() {
        let interp = TreeWalkInterpreter::new_tree_walker();
        let result = interp.eval_program("(define x 10) (set! x 42) x").unwrap();
        assert_eq!(result.as_fixnum(), Some(42));
    }

    #[test]
    fn test_eval_str_tracked() {
        let interp = TreeWalkInterpreter::new_tree_walker();
        let result = interp.eval_str_tracked("(+ 1 2 3)").unwrap();
        assert_eq!(result.as_fixnum(), Some(6));
    }

    #[test]
    fn test_eval_program_tracked() {
        let interp = TreeWalkInterpreter::new_tree_walker();
        let result = interp
            .eval_program_tracked("(define x 10) (define y 20) (+ x y)")
            .unwrap();
        assert_eq!(result.as_fixnum(), Some(30));
    }

    #[test]
    fn test_eval_program_resilient_tracked() {
        let interp = TreeWalkInterpreter::new_tree_walker();
        let result = interp.eval_program_resilient_tracked("(+ 1 2)");
        assert_eq!(result.as_fixnum(), Some(3));
    }

    #[test]
    fn test_source_info_desugarer_integration() {
        // Verify that source info flows from parser through desugarer
        let backend = TreeWalker::new();
        let heap = Backend::heap(&backend).clone();
        let sm = std::rc::Rc::new(std::cell::RefCell::new(SourceMap::new()));
        let source_name: std::rc::Rc<str> = std::rc::Rc::from("test.scm");
        let mut parser = Parser::new_with_source_map("(+ 1 2)", source_name, sm.clone()).unwrap();
        let env = backend.global_env().clone();
        let desugarer = Desugarer::with_env_and_source_map(env, sm);

        // Read, and desugar with source map
        let literals = patina_core::LiteralPool::new(&heap.borrow());
        let core_expr = patina_core::NoGcScope::with_cx(&heap, |cx| {
            let expr = parser.parse(cx).unwrap();
            desugarer.desugar_tagged(expr, cx, &literals).unwrap()
        });

        // The CoreExpr should have source info from the list form
        assert!(
            core_expr.source.is_some(),
            "CoreExpr should have source location"
        );
        let loc = core_expr.source.as_ref().unwrap();
        assert_eq!(loc.line, 1);
        assert_eq!(loc.column, 1);
        assert_eq!(&*loc.source, "test.scm");
    }

    #[test]
    fn test_eval_error_with_location_tracked() {
        // When using tracked eval, undefined variable errors inside call forms carry source location.
        // The identifier span is preserved through the CPS trivial-value path.
        let interp = TreeWalkInterpreter::new_tree_walker();
        // The unbound identifier starts at column 7.
        let err = interp
            .eval_str_tracked("(list undefined-variable)")
            .unwrap_err();
        if let InterpreterError::Backend(eval_err) = &err {
            // The error should carry a source location from the identifier
            assert!(
                eval_err.source_location().is_some(),
                "tracked eval error should have source location, got: {eval_err}"
            );
            let loc = eval_err.source_location().unwrap();
            assert_eq!(loc.line, 1);
            assert_eq!(loc.column, 7);
            assert_eq!(loc.length, Some(18));
        } else {
            panic!("Expected backend error, got: {err:?}");
        }
    }

    #[test]
    fn test_format_error_with_source() {
        let interp = TreeWalkInterpreter::new_tree_walker();
        let heap = &interp.evaluator().heap;
        let sm = std::rc::Rc::new(std::cell::RefCell::new(SourceMap::new()));
        let source_name: std::rc::Rc<str> = std::rc::Rc::from("<eval>");
        let input = "(+ 1 bad-var)";
        let mut parser = Parser::new_with_source_map(input, source_name, sm.clone()).unwrap();
        let expr = patina_core::NoGcScope::with_cx(heap, |cx| parser.parse(cx).unwrap().tagged());
        drop(parser);
        let global = interp.evaluator().global_env.clone();
        let result = interp.backend().eval_with_source_map(expr, &global, &sm);
        if let Err(eval_err) = result {
            let formatted = format_error_with_source(&eval_err, &sm.borrow());
            // Should include the caret context since source text was stored
            assert!(
                formatted.contains("bad-var") || formatted.contains("at"),
                "formatted error should contain context: {formatted}"
            );
        } else {
            panic!("Expected eval error for undefined variable");
        }
    }

    #[test]
    fn test_source_map_format_context() {
        let mut sm = SourceMap::new();
        sm.set_source_text("(define (foo) x)\n(foo)".to_string());
        let loc = patina_core::error::SourceLocation::new("<test>", 1, 15);
        let ctx = sm.format_context(&loc);
        assert!(ctx.is_some());
        let ctx = ctx.unwrap();
        assert!(ctx.contains("(define (foo) x)"), "should show source line");
        assert!(ctx.contains('^'), "should show caret");
    }

    #[test]
    fn test_expansion_chain_single_macro() {
        // (let ((x 1)) (+ x y)) with undefined y should show "macro expansion: let"
        let interp = TreeWalkInterpreter::new_tree_walker();
        let heap = &interp.evaluator().heap;
        let sm = std::rc::Rc::new(std::cell::RefCell::new(SourceMap::new()));
        let source_name: std::rc::Rc<str> = std::rc::Rc::from("test.scm");
        let input = "(let ((x 1)) (+ x y))";
        let mut parser = Parser::new_with_source_map(input, source_name, sm.clone()).unwrap();
        let expr = patina_core::NoGcScope::with_cx(heap, |cx| parser.parse(cx).unwrap().tagged());
        drop(parser);
        let global = interp.backend().global_env().clone();
        let result = interp.backend().eval_with_source_map(expr, &global, &sm);
        assert!(result.is_err(), "expected error for undefined y");
        let eval_err = result.unwrap_err();
        let formatted = format_error_with_source(&eval_err, &sm.borrow());
        assert!(
            formatted.contains("macro expansion: let"),
            "should show macro expansion chain, got: {formatted}"
        );
    }

    #[test]
    fn test_expansion_chain_nested_macros() {
        // (cond (#t (+ 0 y))) — y is in a call position so it carries a source location.
        // cond expands to an if form; both cond and (potentially) if should appear in chain.
        let interp = TreeWalkInterpreter::new_tree_walker();
        let heap = &interp.evaluator().heap;
        let sm = std::rc::Rc::new(std::cell::RefCell::new(SourceMap::new()));
        let source_name: std::rc::Rc<str> = std::rc::Rc::from("test.scm");
        let input = "(cond (#t (+ 0 y)))";
        let mut parser = Parser::new_with_source_map(input, source_name, sm.clone()).unwrap();
        let expr = patina_core::NoGcScope::with_cx(heap, |cx| parser.parse(cx).unwrap().tagged());
        drop(parser);
        let global = interp.backend().global_env().clone();
        let result = interp.backend().eval_with_source_map(expr, &global, &sm);
        assert!(result.is_err(), "expected error for undefined y");
        let eval_err = result.unwrap_err();
        let formatted = format_error_with_source(&eval_err, &sm.borrow());
        // cond expands first — at minimum "macro expansion: cond" or a chain should appear
        assert!(
            formatted.contains("macro expansion"),
            "should show macro expansion info, got: {formatted}"
        );
        assert!(
            formatted.contains("cond"),
            "should mention cond in expansion, got: {formatted}"
        );
    }

    #[test]
    fn test_no_regression_unexpanded_errors() {
        // Errors from non-macro code still show location without expansion line
        let interp = TreeWalkInterpreter::new_tree_walker();
        let heap = &interp.evaluator().heap;
        let sm = std::rc::Rc::new(std::cell::RefCell::new(SourceMap::new()));
        let source_name: std::rc::Rc<str> = std::rc::Rc::from("test.scm");
        let input = "(+ 1 undefined-var)";
        let mut parser = Parser::new_with_source_map(input, source_name, sm.clone()).unwrap();
        let expr = patina_core::NoGcScope::with_cx(heap, |cx| parser.parse(cx).unwrap().tagged());
        drop(parser);
        let global = interp.backend().global_env().clone();
        let result = interp.backend().eval_with_source_map(expr, &global, &sm);
        assert!(result.is_err());
        let eval_err = result.unwrap_err();
        let formatted = format_error_with_source(&eval_err, &sm.borrow());
        // Should contain error message but NOT "macro expansion" line
        assert!(
            formatted.contains("undefined-var"),
            "should show variable name: {formatted}"
        );
        assert!(
            !formatted.contains("macro expansion"),
            "non-macro error should not show expansion chain: {formatted}"
        );
    }
}
