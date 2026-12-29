//! Backend trait implementation for the tree-walking interpreter
//!
//! This module provides the `TreeWalker` struct which wraps the `Evaluator`
//! and implements the `Backend` trait from `patina-runtime`. This allows the
//! tree-walker to be used as a pluggable backend in the interpreter.
//!
//! # CPS-Only Evaluation
//!
//! The tree-walker uses CPS (Continuation-Passing Style) transformation as
//! the evaluation mode. This ensures all lambdas (including library code)
//! are CPS lambdas, enabling proper continuation support throughout the
//! codebase including `call/cc`, `dynamic-wind`, and exception handling.

use crate::eval::{EvalError, Evaluator, eval_cps};
use patina_core::{Owned, OwnedEnvironment, TaggedValue};
use patina_frontend::SourceMap;
use patina_runtime::HasDiagnostic;
use patina_runtime::{Backend, Environment};
use std::cell::RefCell;
use std::rc::Rc;

/// Tree-walking interpreter backend
///
/// This is a lightweight wrapper around `Evaluator` that implements the
/// `Backend` trait. It provides the same functionality as the raw `Evaluator`,
/// but with a standardized interface that allows it to be swapped with other
/// backends (VM, JIT, etc.).
///
/// **In the embedding API's promise** (#831, `docs/README.md`, "Changing the
/// embedding API"): the type's name and `new`, `with_fs`, `from_evaluator`,
/// `Default`, `add_library_search_path`, `prepend_library_search_path` and
/// `bootstrap_error` are inside, changing only by #601's convention, and so
/// is `LibraryError`, which `bootstrap_error` answers. Its other inherent
/// methods are the raw layer, `#[doc(hidden)]` ones included: they change
/// without a deprecated twin.
///
/// # CPS Evaluation
///
/// All evaluation is done via CPS transformation. This ensures:
/// - Full continuation support (`call/cc`, `dynamic-wind`)
/// - Consistent lambda representation (all lambdas are CPS lambdas)
/// - No need for thread-local escape mechanisms
///
/// # Example
///
/// ```ignore
/// use patina_tree_walker::TreeWalker;
/// use patina_runtime::Backend;
///
/// let backend = TreeWalker::new();
/// let datum = parse("(+ 1 2 3)"); // a read borrows the heap: not under `borrow()`
/// let expr = backend.heap().borrow().hold(datum);
/// let result = backend.eval_in(&backend.global_namespace(), &expr, None).unwrap();
/// ```
pub struct TreeWalker {
    evaluator: Rc<Evaluator>,
}

impl TreeWalker {
    /// Create a new tree-walking backend with a fresh environment
    ///
    /// This initializes:
    /// - Global environment with all R7RS primitives
    /// - Library loading infrastructure
    /// - Bootstrap macros (let, cond, case, etc.)
    ///
    /// All evaluation uses CPS transformation for full continuation support.
    ///
    /// The heap's limit is
    /// [`HeapConfig::from_env`](patina_core::HeapConfig::from_env)'s, here
    /// and in [`Self::with_fs`], which panics where a variable is not a size;
    /// [`Self::with_config`] takes another.
    pub fn new() -> Self {
        TreeWalker {
            evaluator: Rc::new(Evaluator::new()),
        }
    }

    /// Create a tree-walker with a custom filesystem.
    pub fn with_fs(fs: std::sync::Arc<dyn patina_core::FileSystem>) -> Self {
        TreeWalker {
            evaluator: Rc::new(Evaluator::with_fs(fs)),
        }
    }

    /// A tree-walker under `config` (#907), for a host that builds either
    /// backend from one configuration: its heap's limit is `max_heap`. The
    /// tree-walker keeps no stack cap, so it ignores `max_stack`: a runaway
    /// recursion runs until memory runs out, since the calls it has pending
    /// are in neither, and `(gc-stats)`'s `stack-limit` reads 0.
    pub fn with_config(config: &patina_core::HeapConfig) -> Self {
        Self::with_fs_and_config(std::sync::Arc::new(patina_core::NativeFs), config)
    }

    /// [`Self::with_config`] over a custom filesystem.
    pub fn with_fs_and_config(
        fs: std::sync::Arc<dyn patina_core::FileSystem>,
        config: &patina_core::HeapConfig,
    ) -> Self {
        let mode = patina_core::GcMode::from_env();
        TreeWalker {
            evaluator: Rc::new(Evaluator::build(fs, mode, config)),
        }
    }

    /// A tree-walker collecting in `mode`, whatever the environment says: see
    /// [`Evaluator::with_gc_mode`]. Not an interface.
    #[doc(hidden)]
    pub fn with_gc_mode(mode: patina_core::GcMode) -> Self {
        TreeWalker {
            evaluator: Rc::new(Evaluator::with_gc_mode(mode)),
        }
    }

    /// [`Self::with_gc_mode`] over a custom filesystem. Not an interface.
    #[doc(hidden)]
    pub fn with_fs_and_gc_mode(
        fs: std::sync::Arc<dyn patina_core::FileSystem>,
        mode: patina_core::GcMode,
    ) -> Self {
        TreeWalker {
            evaluator: Rc::new(Evaluator::with_fs_and_gc_mode(fs, mode)),
        }
    }

    /// Create a tree-walker from an existing evaluator
    ///
    /// This is useful for tests that need to configure the evaluator
    /// before creating the backend (e.g., adding search paths, installing
    /// custom primitives).
    pub fn from_evaluator(evaluator: Evaluator) -> Self {
        TreeWalker {
            evaluator: Rc::new(evaluator),
        }
    }

    /// Get a reference to the underlying evaluator
    ///
    /// This provides access to evaluator-specific functionality that's
    /// not part of the generic Backend trait, such as:
    /// - Debug configuration
    /// - Library registry access
    /// - Direct environment manipulation
    ///
    /// Use with caution - code that uses this method won't be portable
    /// to other backends.
    pub fn evaluator(&self) -> &Evaluator {
        &self.evaluator
    }

    /// `eval_in`'s work, over the words its handles hold.
    fn eval_datum(
        &self,
        expr: TaggedValue,
        env: &Rc<Environment>,
        source_map: Option<&Rc<RefCell<SourceMap>>>,
    ) -> Result<TaggedValue, EvalError> {
        use patina_frontend::Desugarer;

        // A form starts with no interrupted `exit` noted; see
        // `patina_runtime::exit_status`.
        patina_runtime::exit_status::forget_interrupted_exit();
        let internal_heap = &self.evaluator.heap;

        // An inline (define-library ...) is a library definition, not an
        // expression — route it to the library loader before desugaring.
        if patina_frontend::is_define_library_form(expr, env, internal_heap) {
            #[expect(
                clippy::disallowed_methods,
                reason = "[may-collect][holds-nothing] the backend's top level, so the load may \
                          collect (#677). Holds the `define-library` datum, not read after the \
                          call: the library's body forms are in its `ParsedLibrary`, under its \
                          `GcDeferGuard::holding`, until its registry entry roots them, and a \
                          parse it repeats after a collection reads the datum from a handle it \
                          holds (#783)"
            )]
            self.evaluator
                .eval_inline_define_library(expr)
                .map_err(|e| {
                    EvalError::InvalidSyntax(format!("define-library failed: {}", e))
                        .with_diagnostic(e.diagnostic())
                })?;
            return Ok(TaggedValue::UNSPECIFIED);
        }

        // A bare `import` loads its libraries here rather than inside the
        // expansion's guard, so that each load collects at its points: inside
        // its body forms and where it ends (#677, #658).
        if let Some(import_sets) = patina_frontend::top_level_import_sets(expr, env, internal_heap)
        {
            for import_set in &import_sets {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "[may-collect][rooted] the backend's top level, so the load may \
                              collect (#677). Holds the parsed import sets, which hold no value, \
                              and `env`, which the evaluator or a host's handle roots; the \
                              `import` datum is not read after its sets were parsed"
                )]
                self.evaluator.process_import_for_eval(import_set, env)?;
                // Point B, between this set's libraries and the next set's.
                self.evaluator.collect_if_pending();
            }
            return Ok(TaggedValue::UNSPECIFIED);
        }

        let desugarer = match source_map {
            Some(sm) => Desugarer::with_env_and_source_map(env.clone(), sm.clone())
                .with_fs(self.evaluator.fs.clone()),
            None => Desugarer::with_env(env.clone()).with_fs(self.evaluator.fs.clone()),
        };

        // The form's literals, rooted until its run returns (#705, #869).
        let literals = patina_core::LiteralPool::new(&internal_heap.borrow());
        #[expect(
            clippy::disallowed_methods,
            reason = "[cx] the import callback loads libraries during the expansion, which holds \
                      the datum and the partial expansion: values of the context the expansion \
                      runs in (`NoGcScope::cross`), beneath which nothing collects"
        )]
        let core_expr = patina_core::NoGcScope::cross(internal_heap, [expr], |cx, [form]| {
            desugarer.desugar_with_imports(
                form,
                cx,
                &literals,
                |set, env| self.evaluator.process_import_for_eval(set, env),
                |e| {
                    let location = e.source_location().cloned();
                    EvalError::DesugarError(e.to_string())
                        .with_diagnostic(e.diagnostic())
                        .at_opt(location)
                },
            )
        })?;

        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][holds-nothing] the backend's entry for a form, from outside \
                      any loop, so the run may collect: holds `core_expr` and the datum, neither \
                      read after the call; the run roots the CPS tree it is entered with, literals \
                      included"
        )]
        let value = eval_cps(&core_expr, literals, env.clone(), &self.evaluator);
        value
    }

    /// [`Backend::call_owned`]'s work: the application of `f` to `args` as a form of the
    /// global environment, built as `CoreExpr` from literals, so no binding
    /// is consulted, and run as [`Self::eval_datum`] runs a form (#710).
    fn call_procedure(
        &self,
        f: TaggedValue,
        args: &[TaggedValue],
    ) -> Result<TaggedValue, EvalError> {
        use patina_core::{CoreExpr, CoreExprKind};

        // A form starts with no interrupted `exit` noted.
        patina_runtime::exit_status::forget_interrupted_exit();
        // The application's literals, rooted until its run returns, as a
        // form's are (#705, #869).
        let literals = patina_core::LiteralPool::new(&self.evaluator.heap.borrow());
        // SAFETY: the words are live by `Backend`'s first rule, on this
        // backend's heap: read from the caller's handles on `call_owned`,
        // which root them through the call, or, on the deprecated `call`,
        // the caller's obligation (`Backend`'s "# Words").
        let (callee, operands) = unsafe {
            let callee = literals.add_word(f);
            let operands: Vec<_> = args.iter().map(|&arg| literals.add_word(arg)).collect();
            (callee, operands)
        };
        let core_expr = CoreExpr::new(CoreExprKind::App {
            func: Rc::new(CoreExpr::new(CoreExprKind::Literal(callee))),
            args: operands
                .into_iter()
                .map(|operand| CoreExpr::new(CoreExprKind::Quote(operand)))
                .collect(),
        });
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][holds-nothing] the call's entry, from outside any loop, so the \
                      run may collect: holds `core_expr`, not read after the call; the run roots \
                      the CPS tree it is entered with, literals included, and the host's handles \
                      root the callee and its arguments besides"
        )]
        let value = eval_cps(
            &core_expr,
            literals,
            self.evaluator.global_env.clone(),
            &self.evaluator,
        );
        value
    }

    /// Add a library search path — counterpart of
    /// `VmBackend::add_library_search_path`, so callers can treat both
    /// backends uniformly.
    pub fn add_library_search_path(&self, path: std::path::PathBuf) {
        self.evaluator.add_library_search_path(path);
    }

    /// Add a library search path ahead of every existing one (the CLI's `-I`).
    pub fn prepend_library_search_path(&self, path: std::path::PathBuf) {
        self.evaluator.prepend_library_search_path(path);
    }

    /// See [`Evaluator::bootstrap_error`](crate::eval::Evaluator::bootstrap_error).
    pub fn bootstrap_error(&self) -> Option<&patina_runtime::LibraryError> {
        self.evaluator.bootstrap_error()
    }
}

impl Default for TreeWalker {
    fn default() -> Self {
        Self::new()
    }
}

impl patina_primitives::HostPrimitives for TreeWalker {
    fn register_host_primitive(
        &mut self,
        library: &[String],
        primitive: patina_primitives::PrimitiveFn,
    ) -> Result<(), patina_runtime::RegisterError> {
        let (name, arity) = (primitive.name, primitive.arity.clone());
        let qualified: Rc<str> = Rc::from(primitive.qualified_name());
        self.evaluator
            .library_registry
            .borrow()
            .check_host_export(library, name)?;
        let evaluator =
            Rc::get_mut(&mut self.evaluator).ok_or(patina_runtime::RegisterError::Running)?;
        let index = evaluator.primitive_registry.register(primitive);
        let procedure = patina_core::Procedure::primitive(name, arity, qualified, Some(index));
        // The library's namespace roots it from the export on, and nothing
        // collects before.
        let value = evaluator.heap.borrow().alloc_procedure(procedure);
        evaluator
            .library_registry
            .borrow_mut()
            .export_from_host_library(library, name, value, &evaluator.heap);
        Ok(())
    }
}

impl Backend for TreeWalker {
    type Error = EvalError;

    fn heap(&self) -> &patina_core::SharedHeap {
        &self.evaluator.heap
    }

    /// If an idle collection is due (`docs/GC_DESIGN.md` §6). Beneath a run
    /// it does nothing.
    fn notify_idle(&self) -> bool {
        self.evaluator.collect_idle()
    }

    /// The source map's positions are attached to CoreExpr nodes during
    /// desugaring.
    fn eval_in(
        &self,
        env: &OwnedEnvironment,
        expr: &Owned,
        source_map: Option<&Rc<RefCell<SourceMap>>>,
    ) -> Result<Owned, Self::Error> {
        let (env, word) = {
            let heap = self.evaluator.heap.borrow();
            (heap.held_environment(env), heap.held(expr))
        };
        let value = self.eval_datum(word, &env, source_map)?;
        Ok(self.evaluator.heap.borrow().hold(value))
    }

    /// Builds the application as `CoreExpr` and runs it as a form, consulting
    /// no binding (`call_procedure`, #710).
    fn call_owned(&self, f: &Owned, args: &[Owned]) -> Result<Owned, Self::Error> {
        let (callee, operands) = {
            let heap = self.evaluator.heap.borrow();
            (
                heap.held(f),
                args.iter().map(|arg| heap.held(arg)).collect::<Vec<_>>(),
            )
        };
        let value = self.call_procedure(callee, &operands)?;
        Ok(self.evaluator.heap.borrow().hold(value))
    }

    /// Panics where a host has set `Evaluator::global_env`, a pub field, to a
    /// frame: a handle holds a namespace (question 4 (b) on #839, ruled
    /// 2026-11-16).
    fn global_namespace(&self) -> OwnedEnvironment {
        self.evaluator
            .heap
            .borrow()
            .hold_namespace(Rc::clone(&self.evaluator.global_env))
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "[test] unit tests evaluate through `Backend` from outside any loop, as an embedder \
              does"
)]
mod tests {
    use super::*;

    /// `code`'s one datum, evaluated through the `Backend` trait in the
    /// global namespace: the answer's word, which holds until the next
    /// evaluation.
    fn eval_str(backend: &TreeWalker, code: &str) -> Result<TaggedValue, EvalError> {
        let expr = patina_core::NoGcScope::with_cx(backend.heap(), |cx| {
            let mut parser = patina_frontend::Parser::new(code).unwrap();
            let datum = parser.parse(cx).unwrap();
            cx.hold(datum)
        });
        let value = backend.eval_in(&backend.global_namespace(), &expr, None)?;
        Ok(backend.heap().borrow().held(&value))
    }

    /// A capture's `CpsContinuation` is a host payload (#988): the sweep
    /// that frees a dead capture's object drops nothing of it, and the drain
    /// after the next collection that runs one drops it, with no heap
    /// borrow open. Here the first collection is a test's, which never
    /// drains, and the second `(gc)`'s, whose drain takes what both queued.
    #[test]
    fn a_dead_captures_continuation_is_dropped_by_the_drain() {
        use patina_core::heap::gc::collect_for_tests;

        let backend = TreeWalker::new();
        eval_str(&backend, "(define k (call/cc (lambda (c) c)))").unwrap();
        let k = eval_str(&backend, "k").unwrap();
        let capture = backend.heap().borrow().get_continuation(k);
        let weak = Rc::downgrade(&capture.expect("a capture"));
        eval_str(&backend, "(set! k #f)").unwrap();
        collect_for_tests(backend.heap(), &[backend.evaluator()]);
        assert!(
            weak.upgrade().is_some(),
            "the sweep dropped the dead capture's continuation"
        );
        eval_str(&backend, "(gc)").unwrap();
        assert!(
            weak.upgrade().is_none(),
            "the drain left the dead capture's continuation"
        );
    }

    /// #987's burst through `(gc)`: captures die, `(gc)`'s collection
    /// queues them and its drain (`collect_at_call`'s) drops them, and the
    /// host payload table's slab gives back what the burst charged, at the
    /// collection after it: the first keeps the room the burst's interval
    /// spanned, and the second, whose interval needed less, lets it go
    /// (#990). A hundred thousand, where core's burst test drops a million:
    /// a million captures held a debug test at 1.6 GB resident.
    #[test]
    fn a_burst_of_dead_captures_gives_the_slabs_charge_back_through_gc() {
        const BURST: usize = 100_000;
        let backend = TreeWalker::new();
        eval_str(&backend, "(define v #f)").unwrap();
        eval_str(&backend, "(gc)").unwrap();
        let before = backend.heap().borrow().external_bytes();
        eval_str(
            &backend,
            &format!(
                "(begin (set! v (make-vector {BURST} #f)) \
                   (do ((i 0 (+ i 1))) ((= i {BURST})) \
                     (vector-set! v i (call/cc (lambda (c) c)))))"
            ),
        )
        .unwrap();
        let burst = backend.heap().borrow().external_bytes();
        assert!(burst >= before + BURST * 4, "{before} -> {burst}");
        eval_str(&backend, "(set! v #f)").unwrap();
        eval_str(&backend, "(gc)").unwrap();
        let kept = backend.heap().borrow().external_bytes();
        assert!(
            kept >= before + BURST * 4,
            "the burst's interval's room is kept for one interval: {before} -> {burst} -> {kept}"
        );
        eval_str(&backend, "(gc)").unwrap();
        let after = backend.heap().borrow().external_bytes();
        assert!(
            after <= before + 1024,
            "the slab kept the burst's charge: {before} -> {burst} -> {after}"
        );
    }

    #[test]
    fn test_tree_walker_creation() {
        let backend = TreeWalker::new();
        let global = &backend.evaluator().global_env;
        assert!(global.get(backend.heap(), "car").is_some());
    }

    #[test]
    fn test_tree_walker_eval_self_evaluating() {
        let backend = TreeWalker::new();
        let result = eval_str(&backend, "42").unwrap();
        assert_eq!(result.as_fixnum(), Some(42));
    }

    #[test]
    fn test_tree_walker_eval_primitive() {
        let backend = TreeWalker::new();
        let result = eval_str(&backend, "(+ 1 2 3)").unwrap();
        assert_eq!(result.as_fixnum(), Some(6));
    }

    #[test]
    fn test_tree_walker_default() {
        let backend = TreeWalker::default();
        let global = &backend.evaluator().global_env;
        assert!(global.get(backend.heap(), "+").is_some());
    }

    /// A datum evaluated in a namespace a handle holds reads its bindings.
    #[test]
    fn test_tree_walker_eval_in_custom_env() {
        let backend = TreeWalker::new();
        let global = backend.global_namespace();
        let (env, value, expr) = {
            let heap = backend.heap().borrow();
            (
                heap.new_host_namespace(&heap.held_environment(&global)),
                heap.hold(TaggedValue::fixnum(99)),
                heap.hold(heap.intern_symbol("x")),
            )
        };
        backend.define_in(&env, "x", &value);
        let result = backend.eval_in(&env, &expr, None).unwrap();
        assert_eq!(backend.heap().borrow().held(&result).as_fixnum(), Some(99));
    }

    #[test]
    fn test_tree_walker_cps_arithmetic() {
        let backend = TreeWalker::new();
        let result = eval_str(&backend, "(+ 1 2 3)").unwrap();
        assert_eq!(result.as_fixnum(), Some(6));
    }

    /// An evaluation a primitive starts for itself while an embedder calls it
    /// through the detached context collects nothing (#1057): with no run
    /// above the call to hold the driver, only the call's own scope keeps the
    /// evaluation from being outermost, and its collection from freeing what
    /// the primitive's context has borrowed.
    #[test]
    fn a_detached_calls_context_defers_an_evaluation_beneath_it() {
        use patina_primitives::{ApplyContext, TaggedStep};
        let backend = TreeWalker::new();
        let evaluator = backend.evaluator();
        let collections = || backend.heap().borrow().gc_collections();
        // Held by nothing but the call's arguments.
        let list = (backend.heap().borrow()).list_from_iter([TaggedValue::fixnum(7)]);
        let before = collections();
        let step = evaluator
            .step_cx(&[list], &mut |cx, args| {
                eval_str(&backend, "(gc)").unwrap();
                Ok(TaggedStep::Done(cx.car(args[0]).tagged()))
            })
            .unwrap();
        assert!(matches!(step, TaggedStep::Done(v) if v.as_fixnum() == Some(7)));
        assert_eq!(collections(), before, "a collection beneath a context");
        // The same through `call_cx`, whose handler captures nothing: the
        // deferral window its scope opens is named by the scope's site.
        evaluator
            .call_cx(|cx, _| Ok(cx.alloc_string_fill(16 << 20, 'x')), &[])
            .unwrap();
        let window = backend.heap().borrow().deferral_high_water();
        let site = window.site.expect("a scope was open").file();
        assert!(site.ends_with("apply_context_impl.rs"), "{site}");
    }

    /// A parameter called through the detached context is applied in direct
    /// style, which reads its value and stores a new one through the funnel,
    /// after its converter if it has one (#708).
    #[test]
    fn test_tree_walker_detached_parameter_call() {
        use patina_primitives::ApplyContext;
        let backend = TreeWalker::new();
        eval_str(&backend, "(define p (make-parameter 1))").unwrap();
        eval_str(
            &backend,
            "(define q (make-parameter 1 (lambda (x) (* x 10))))",
        )
        .unwrap();
        let p = eval_str(&backend, "p").unwrap();
        let q = eval_str(&backend, "q").unwrap();
        let evaluator = backend.evaluator();
        evaluator
            .apply_proc(p, vec![TaggedValue::fixnum(5)])
            .unwrap();
        evaluator
            .apply_proc(q, vec![TaggedValue::fixnum(5)])
            .unwrap();
        assert_eq!(
            evaluator.apply_proc(p, vec![]).unwrap().as_fixnum(),
            Some(5)
        );
        assert_eq!(eval_str(&backend, "(p)").unwrap().as_fixnum(), Some(5));
        assert_eq!(eval_str(&backend, "(q)").unwrap().as_fixnum(), Some(50));
    }

    /// A call made from outside any form has a run of its own with nothing around
    /// it, so what it brings back ends there. A form's continuation gives the
    /// form's value; one of an earlier such call would return to Rust code that
    /// has gone on, and is refused (#1517). It answered the later call.
    #[test]
    fn a_detached_call_can_resume_a_form_and_not_an_earlier_call() {
        use patina_primitives::ApplyContext;
        let backend = TreeWalker::new();
        let evaluator = backend.evaluator();
        eval_str(&backend, "(define k #f)").unwrap();
        eval_str(&backend, "(+ 1 (call/cc (lambda (c) (set! k c) 1)))").unwrap();
        let grab = "(lambda () (+ 1 (call/cc (lambda (c) (set! k c) 1))))";
        let grab = eval_str(&backend, grab).unwrap();
        let again = eval_str(&backend, "(lambda () (k 10))").unwrap();
        let call = |proc| evaluator.apply_proc(proc, vec![]);
        assert_eq!(call(again).unwrap().as_fixnum(), Some(11), "the form's");
        assert_eq!(call(grab).unwrap().as_fixnum(), Some(2));
        let refused = call(again).unwrap_err().to_string();
        assert!(
            refused.contains("returned after the primitive"),
            "{refused}"
        );
    }
}
