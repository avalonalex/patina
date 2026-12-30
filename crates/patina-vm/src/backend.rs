//! `Backend` trait implementation for the VM.
//!
//! `VmBackend` wraps `VmState` and implements the `patina_runtime::Backend`
//! trait so the VM can be used anywhere a `TreeWalker` is accepted, including
//! `Interpreter<VmBackend>` and the REPL.
//!
//! ## Error bridging
//!
//! `Backend::Error` must be `Send + Sync + 'static`, but `VmError` holds
//! `Symbol = Rc<str>` which is not `Send`. We define `VmBackendError` — a
//! thin wrapper that converts all variable names to `String` on construction.

use crate::compiler::compile_with_qq_resolving;
use crate::error::VmError;
use crate::runtime::vm_state::{
    collect_ahead_of_form, collect_for_loader, collect_idle, collect_if_pending, define_global,
    import_export,
};
use crate::runtime::{VmState, execute};
use patina_core::environment::Environment;
use patina_core::error::SourceLocation;
use patina_core::heap::SharedHeap;
use patina_core::heap::handles::{Owned, OwnedEnvironment};
use patina_core::tagged_value::TaggedValue;
use patina_frontend::{Desugarer, SchemeLibraryLoader};
use patina_runtime::HasDiagnostic;
use patina_runtime::library_loader::{ImportSet, build_library, parse_again_after_collecting};
use patina_runtime::library_registry::{LibraryError, Loading};
use patina_runtime::{
    Backend, Library, LibraryLoaderRegistry, LibraryRegistry, RustLibraryLoader, stdlib,
};
use std::cell::RefCell;
use std::rc::Rc;

// ─────────────────────────────────────────────────────────────────────────────
// VmBackendError — Send + Sync wrapper around VmError
// ─────────────────────────────────────────────────────────────────────────────

/// Backend-visible error: all variable names converted to `String` so the type
/// is `Send + Sync + 'static` as required by the `Backend` trait.
///
/// Source locations are preserved for error formatting with caret context.
#[derive(Debug, thiserror::Error)]
pub enum VmBackendError {
    #[error(
        "{error}{}",
        patina_runtime::abandoned_form::show_while_leaving(&diagnostic.while_leaving)
    )]
    WithDiagnostic {
        error: Box<VmBackendError>,
        diagnostic: Box<patina_runtime::Diagnostic>,
    },

    #[error("compile error: {0}")]
    Compile(String),

    #[error("{message}")]
    Runtime {
        message: String,
        location: Option<SourceLocation>,
    },

    /// Rejected before it ran. `location` is the form the desugarer was in
    /// when it refused, where it knew one (#432).
    #[error("desugar error: {message}")]
    Desugar {
        message: String,
        location: Option<SourceLocation>,
    },
}

impl VmBackendError {
    fn with_diagnostic(self, diagnostic: patina_runtime::Diagnostic) -> Self {
        Self::WithDiagnostic {
            error: Box::new(self),
            diagnostic: Box::new(diagnostic),
        }
    }

    /// Return the source location attached to this error, if any.
    pub fn source_location(&self) -> Option<&SourceLocation> {
        match self {
            VmBackendError::Runtime { location, .. } | VmBackendError::Desugar { location, .. } => {
                location.as_ref()
            }
            VmBackendError::Compile(_) => None,
            VmBackendError::WithDiagnostic { error, .. } => error.source_location(),
        }
    }
}

impl patina_core::error::HasSourceLocation for VmBackendError {
    fn source_location(&self) -> Option<&SourceLocation> {
        self.source_location()
    }

    /// Without the errors raised as the form was left, which
    /// [`Self::while_leaving`] answers and `Display` has.
    fn message_without_location(&self) -> String {
        match self {
            VmBackendError::WithDiagnostic { error, .. } => error.message_without_location(),
            other => other.to_string(),
        }
    }

    fn while_leaving(&self) -> &[String] {
        match self {
            VmBackendError::WithDiagnostic { diagnostic, .. } => &diagnostic.while_leaving,
            _ => &[],
        }
    }
}

impl From<VmError> for VmBackendError {
    fn from(e: VmError) -> Self {
        let location = e.source_location().cloned();
        VmBackendError::Runtime {
            message: e.to_string(),
            location,
        }
        .with_diagnostic(e.diagnostic())
    }
}

impl From<patina_frontend::DesugarError> for VmBackendError {
    fn from(e: patina_frontend::DesugarError) -> Self {
        VmBackendError::Desugar {
            message: e.to_string(),
            location: e.source_location().cloned(),
        }
        .with_diagnostic(e.diagnostic())
    }
}

impl From<crate::error::CompileError> for VmBackendError {
    fn from(e: crate::error::CompileError) -> Self {
        VmBackendError::Compile(e.to_string()).with_diagnostic(e.diagnostic())
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// VmBackend
// ─────────────────────────────────────────────────────────────────────────────

/// VM backend implementing the `Backend` trait.
///
/// Holds a `VmState` and compiles + executes each expression on demand.
/// The heap is shared with the parser so `TaggedValue` indices remain valid.
///
/// **In the embedding API's promise** (#831, `docs/README.md`, "Changing the
/// embedding API"): the type's name and `new`, `with_fs`, `Default`,
/// `add_library_search_path`, `prepend_library_search_path` and
/// `bootstrap_error` are inside, changing only by #601's convention, and so
/// is `LibraryError`, which `bootstrap_error` answers. Its other inherent
/// methods are the raw layer, `#[doc(hidden)]` ones included: they change
/// without a deprecated twin.
pub struct VmBackend {
    state: RefCell<VmState>,
    /// The heap the machine's values live on, its global environment's
    /// among them: an environment keeps no handle to its heap (#704).
    heap: SharedHeap,
    global_env: Rc<Environment>,
    library_registry: Rc<RefCell<LibraryRegistry>>,
    /// The registry's registration with the heap's root set, which keeps it
    /// a root of every collection while the backend lives (#682). Here, not
    /// in `VmState`, whose layout the dispatch loop is measured against.
    #[expect(
        dead_code,
        reason = "held for its drop, which unregisters the registry"
    )]
    library_roots: patina_core::RootToken,
    loader_registry: Rc<RefCell<LibraryLoaderRegistry>>,
    /// Why `(scheme base)` could not be loaded at construction, if it could
    /// not: see [`VmBackend::bootstrap_error`].
    bootstrap_error: Option<LibraryError>,
}

impl VmBackend {
    /// The machine, for the tests of the compiled tier.
    #[cfg(all(test, feature = "jit"))]
    pub(crate) fn machine(&self) -> &RefCell<VmState> {
        &self.state
    }

    /// Why the base library, `(scheme base)`, could not be loaded when this
    /// backend was made — `lib/` not found, most often. Every program then
    /// runs in an environment with nothing in it, so the CLI says this once,
    /// up front, instead (#436).
    pub fn bootstrap_error(&self) -> Option<&LibraryError> {
        self.bootstrap_error.as_ref()
    }

    /// How many compiled code objects the VM is holding: what a test checks to
    /// see the code of finished forms let go (#338). Not an interface.
    #[doc(hidden)]
    pub fn loaded_code_objects(&self) -> usize {
        self.state.borrow().loaded_code_objects()
    }

    /// How many slots the VM's code store has, holding code or not: what a
    /// test checks to see slots given to later code rather than added (#352).
    /// Not an interface.
    #[doc(hidden)]
    pub fn code_store_slots(&self) -> usize {
        self.state.borrow().code_store_slots()
    }

    /// What the register maps of the code the VM holds take (#905): what a
    /// test reads to measure their memory. Not an interface.
    #[doc(hidden)]
    pub fn register_map_census(&self) -> crate::types::code_object::RegisterMapCensus {
        self.state.borrow().register_map_census()
    }

    /// Create a new VM backend with a fresh environment and primitive registry.
    pub fn new() -> Self {
        Self::with_fs(std::sync::Arc::new(patina_core::NativeFs))
    }

    /// Create a VM backend with a custom filesystem.
    pub fn with_fs(fs: std::sync::Arc<dyn patina_core::FileSystem>) -> Self {
        Self::with_fs_and_gc_mode(fs, patina_core::GcMode::from_env())
    }

    /// A VM backend under `config` (#907): its stack's cap and its heap's
    /// limit are the configuration's
    /// ([`HeapConfig::stack_cap`](patina_core::HeapConfig::stack_cap),
    /// [`HeapConfig::heap_limit`](patina_core::HeapConfig::heap_limit)),
    /// whatever `PATINA_STACK_MAX` and `PATINA_HEAP_MAX` say. [`Self::new`]
    /// and [`Self::with_fs`] take
    /// [`HeapConfig::from_env`](patina_core::HeapConfig::from_env),
    /// which reads the variables. The configuration is read here and not
    /// kept.
    pub fn with_config(config: &patina_core::HeapConfig) -> Self {
        Self::with_fs_and_config(std::sync::Arc::new(patina_core::NativeFs), config)
    }

    /// [`Self::with_config`] over a custom filesystem.
    pub fn with_fs_and_config(
        fs: std::sync::Arc<dyn patina_core::FileSystem>,
        config: &patina_core::HeapConfig,
    ) -> Self {
        Self::build(fs, patina_core::GcMode::from_env(), config)
    }

    /// A VM backend collecting in `mode`, whatever `PATINA_GC`,
    /// `PATINA_GC_STRESS` or `PATINA_GC_ZEAL` say: for a test that compares
    /// collecting with not collecting, whose not-collecting side a stress
    /// lane's variable would otherwise turn into a collecting one (#626).
    /// Not an interface: Patina always collects.
    #[doc(hidden)]
    pub fn with_gc_mode(mode: patina_core::GcMode) -> Self {
        Self::with_fs_and_gc_mode(std::sync::Arc::new(patina_core::NativeFs), mode)
    }

    /// [`Self::with_gc_mode`] over a custom filesystem. Not an interface.
    #[doc(hidden)]
    pub fn with_fs_and_gc_mode(
        fs: std::sync::Arc<dyn patina_core::FileSystem>,
        mode: patina_core::GcMode,
    ) -> Self {
        Self::build(fs, mode, &patina_core::HeapConfig::from_env())
    }

    /// A VM backend collecting in `mode` under `config`: for a test of the
    /// stack's cap that must hold with a collection at every safe point
    /// (#907). Not an interface.
    #[doc(hidden)]
    pub fn with_gc_mode_and_config(
        mode: patina_core::GcMode,
        config: &patina_core::HeapConfig,
    ) -> Self {
        Self::build(std::sync::Arc::new(patina_core::NativeFs), mode, config)
    }

    /// Every constructor's work: a backend over `fs`, collecting in `mode`,
    /// under `config`.
    fn build(
        fs: std::sync::Arc<dyn patina_core::FileSystem>,
        mode: patina_core::GcMode,
        config: &patina_core::HeapConfig,
    ) -> Self {
        let heap = patina_core::new_shared_heap_with(config);
        let global_env = Rc::new(Environment::with_heap(&heap));
        // Name this backend to `cond-expand` and `(features)`, once, on the
        // heap they both read. `crates/patina-tests/tests/backend_feature.rs`
        // covers every shape that reaches a `cond-expand` — a program, `eval`,
        // a library body, a `.sld` declaration, a quasiquote — because a
        // missed one does not error, it silently takes the `else` branch.
        heap.borrow().add_feature("patina-vm");
        // The interpreter's file system, on its instance too (#704), for the
        // code that reaches it through a `Cx`.
        heap.borrow().instance().set_fs(fs.clone());
        // The stack's cap (#907) is the machine's from its construction,
        // which reserves the register stack for it (#908's 7c): the
        // bootstrap below is held to it like any program.
        let mut state = VmState::with_gc_mode_and_stack_cap(
            heap.clone(),
            Rc::clone(&global_env),
            mode,
            config.stack_cap(),
        );
        #[cfg(feature = "jit")]
        state.start_compiled_tier(config.code_cap());
        // Deliberately *not* `install_primitives()` — that bound every
        // registered primitive into globals regardless of the import set
        // (`cadddr` was callable with only `(scheme base)` imported).
        // `load_bootstrap()` below defines exactly the exports a fresh top
        // level starts with, as the tree-walker already did. The primitive
        // fast path is unaffected: library-bound primitives resolve their
        // registry index on first call via `resolve_index_cached`. Guarded by
        // `import_set_is_enforced.rs`; history in
        // `PRD/ARCHIVE/TRACK_L_SNOW_LIBRARIES_PRD.md` §6.

        // Set up library loading infrastructure (Rc-shared with VmState)
        let mut lib_registry = LibraryRegistry::with_default_paths();
        lib_registry.set_fs(fs.clone());
        let library_registry = Rc::new(RefCell::new(lib_registry));
        let loader_registry = Rc::new(RefCell::new(LibraryLoaderRegistry::new()));

        // Share registries with VmState so eval primitives can load libraries
        state.configure_libraries(
            fs,
            Rc::clone(&library_registry),
            Rc::clone(&loader_registry),
        );

        let library_roots = LibraryRegistry::register_roots(&library_registry, &heap.borrow());
        let mut backend = VmBackend {
            state: RefCell::new(state),
            heap,
            global_env,
            library_registry,
            library_roots,
            loader_registry,
            bootstrap_error: None,
        };

        // Initialize library loaders
        backend.init_loaders();
        LibraryLoaderRegistry::install_availability_checker(
            &backend.heap,
            &backend.library_registry,
            &backend.loader_registry,
        );

        // Load bootstrap libraries (scheme base, etc.)
        backend.bootstrap_error = backend.load_bootstrap();

        backend
    }

    /// Attach a structured tracer for instruction-level debugging.
    pub fn set_tracer(&self, tracer: Option<crate::tracer::TracerHandle>) {
        self.state.borrow_mut().set_tracer(tracer);
    }

    /// `eval_in`'s work, over the words its handles hold.
    ///
    /// Evaluates in `env`, a namespace, as the tree-walker does: the datum is
    /// expanded and compiled there, its imports bind there, and its code is
    /// linked there, and reads and defines there through its unit's table
    /// (#836). Its code runs as a top-level frame with no closure, wherever
    /// it was compiled (`execute`, #620, #836).
    ///
    /// A handle holds no frame (#831), so none reaches here. One reaches the
    /// VM's compile through a specifier a host makes over it, by Scheme
    /// `eval` and `load`, or in a host primitive's `Step::Eval`: those go
    /// through `compile_for_eval`, which refuses it with an error naming its
    /// kind (`frame_refusal`, #835, #853). The tree-walker evaluates in one
    /// by name.
    fn eval_datum(
        &self,
        expr: TaggedValue,
        env: &Rc<Environment>,
        source_map: Option<&Rc<RefCell<patina_frontend::SourceMap>>>,
    ) -> Result<TaggedValue, VmBackendError> {
        debug_assert!(
            env.frame_kind().is_none(),
            "a handle holds only a namespace"
        );
        let heap = self.heap.clone();

        // An inline (define-library ...) is a library definition, not an
        // expression — route it to the library loader before desugaring.
        if patina_frontend::is_define_library_form(expr, env, &self.heap) {
            #[expect(
                clippy::disallowed_methods,
                reason = "[may-collect][holds-nothing] the backend's top level, so the load may \
                          collect (#677). Holds the `define-library` datum, not read after the \
                          call: the library's body forms are in its `ParsedLibrary`, under its \
                          `GcDeferGuard::holding`, until its registry entry roots them, and a \
                          parse it repeats after a collection reads the datum from a handle it \
                          holds (#783)"
            )]
            self.eval_inline_define_library(expr).map_err(|e| {
                VmBackendError::Runtime {
                    message: e.to_string(),
                    location: None,
                }
                .with_diagnostic(e.diagnostic())
            })?;
            return Ok(TaggedValue::UNSPECIFIED);
        }

        // A bare `import` loads its libraries here rather than inside the
        // expansion's guard, so that each load collects at its points: inside
        // its body forms and where it ends (#677, #658).
        if let Some(import_sets) = patina_frontend::top_level_import_sets(expr, env, &self.heap) {
            for import_set in &import_sets {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "[may-collect][rooted] the backend's top level, so the load may \
                              collect (#677). Holds the parsed import sets, which hold no value, \
                              and `env`, which the machine or a host's handle roots; the `import` \
                              datum is not read after its sets were parsed"
                )]
                self.process_import_set(import_set, env)
                    .map_err(import_error)?;
                // Point B, between this set's libraries and the next set's.
                self.collect_if_pending();
            }
            return Ok(TaggedValue::UNSPECIFIED);
        }

        // Desugar: TaggedValue → CoreExpr.
        let desugarer = match source_map {
            Some(sm) => Desugarer::with_env_and_source_map(Rc::clone(env), sm.clone())
                .with_fs(self.state.borrow().fs().clone()),
            None => Desugarer::with_env(Rc::clone(env)).with_fs(self.state.borrow().fs().clone()),
        };
        // The form's literals, rooted from its expansion until its code is
        // loaded (#705, #869).
        let literals = patina_core::LiteralPool::new(&heap.borrow());
        #[expect(
            clippy::disallowed_methods,
            reason = "[cx] the import callback loads libraries during the expansion, which holds \
                      the datum and the partial expansion: values of the context the expansion \
                      runs in (`NoGcScope::cross`), beneath which nothing collects"
        )]
        let core_expr = patina_core::NoGcScope::cross(&heap, [expr], |cx, [form]| {
            desugarer.desugar_with_imports(
                form,
                cx,
                &literals,
                |set, env| self.process_import_set(set, env).map_err(import_error),
                VmBackendError::from,
            )
        })?;

        // Compile: CoreExpr → CodeObject (5-pass pipeline + quasiquote expansion).
        let registry = Rc::clone(self.state.borrow().primitive_registry());
        let (top, nested) =
            compile_with_qq_resolving(&core_expr, &literals, &heap, env, &registry)?;
        drop(core_expr);

        let mut state = self.state.borrow_mut();
        // The pool roots the literals' words until the code holding them is
        // in the store, which the unit's window and then the code store
        // cover from there: it goes with the load, before the form runs
        // (#869, M2).
        let unit = state.load_unit(top, nested, env, literals);
        let top_id = unit.id();

        // Execute, then let go of the form's code unless something it left
        // behind can run it again (#338).
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][rooted] the backend's top level, outermost, so the run may \
                      collect. Holds the form's datum, not read after the call, which a caller of \
                      `eval_in` holds besides; the form's constants are in its descriptor, which \
                      its frame roots while it runs (#942). `env` is the global environment, which \
                      the machine's `globals` hold, or a namespace the caller's handle holds \
                      (`eval_in`: a host namespace, or one `Heap::hold_namespace` held), and the \
                      records the code uses are held by its unit, which its frame, a marked \
                      closure or the running code reports, and which holds and traces the \
                      namespace it was linked in. A namespace that nothing rooted for a while (a \
                      `with_heap` namespace, or a host namespace whose handles were all dropped), \
                      held again after a collection that ran while no handle held it, is none of \
                      these (#857)"
        )]
        let result = execute(&mut state, unit);
        state.release_unit_if_unescaped(top_id);
        Ok(result?)
    }

    /// [`Backend::call_owned`]'s work: the application of `f` to `args` as a form of the
    /// global environment, built as `CoreExpr` from literals, so no binding
    /// is consulted, and compiled and run as [`Self::eval_datum`] runs a form
    /// (#710).
    fn call_procedure(
        &self,
        f: TaggedValue,
        args: &[TaggedValue],
    ) -> Result<TaggedValue, VmBackendError> {
        use patina_core::{CoreExpr, CoreExprKind};

        let heap = self.heap.clone();
        // The application's literals, rooted until its code is loaded, as a
        // form's are (#705, #869).
        let literals = patina_core::LiteralPool::new(&heap.borrow());
        // SAFETY: the words are live, on this backend's heap: `call_owned`
        // read them from the caller's handles, which root them through the
        // call.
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

        let registry = Rc::clone(self.state.borrow().primitive_registry());
        let (top, nested) =
            compile_with_qq_resolving(&core_expr, &literals, &heap, &self.global_env, &registry)?;
        drop(core_expr);

        let mut state = self.state.borrow_mut();
        // The pool goes with the load, before the call runs (#869, M2).
        let unit = state.load_unit(top, nested, &self.global_env, literals);
        let top_id = unit.id();
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][rooted] the call's entry, outermost, so the run may collect. \
                      Holds nothing it reads afterwards: the callee and its arguments are in the \
                      loaded unit's descriptor's constants, which its frame roots while it runs \
                      (#942), and the host's handles root them besides"
        )]
        let result = execute(&mut state, unit);
        state.release_unit_if_unescaped(top_id);
        Ok(result?)
    }

    /// Initialize library loaders (Rust internal libs + Scheme .sld loader).
    fn init_loaders(&self) {
        let mut loaders = self.loader_registry.borrow_mut();

        let mut rust_loader = RustLibraryLoader::with_standard_libraries();

        // === Internal libraries (patina internal ...) ===
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "numbers".into()],
            stdlib::build_internal_numbers,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "lists".into()],
            stdlib::build_internal_lists,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "chars".into()],
            stdlib::build_internal_chars,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "strings".into()],
            stdlib::build_internal_strings,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "vectors".into()],
            stdlib::build_internal_vectors,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "bytevectors".into()],
            stdlib::build_internal_bytevectors,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "bitwise".into()],
            stdlib::build_internal_bitwise,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "control".into()],
            stdlib::build_internal_control,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "errors".into()],
            stdlib::build_internal_errors,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "io".into()],
            stdlib::build_internal_io,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "predicates".into()],
            stdlib::build_internal_predicates,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "records".into()],
            stdlib::build_internal_records,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "params".into()],
            stdlib::build_internal_params,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "time".into()],
            stdlib::build_internal_time,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "system".into()],
            stdlib::build_internal_system,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "lazy".into()],
            stdlib::build_internal_lazy,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "ephemeron".into()],
            stdlib::build_internal_ephemeron,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "syntax".into()],
            stdlib::build_internal_syntax,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "eval".into()],
            stdlib::build_internal_eval,
        );
        rust_loader.register(
            vec!["patina".into(), "internal".into(), "r5rs".into()],
            stdlib::build_internal_r5rs,
        );

        // === Patina extensions ===
        rust_loader.register(
            vec!["patina".into(), "debug".into()],
            stdlib::build_patina_debug,
        );

        // Add Rust loader first (highest priority)
        loaders.add_loader(Box::new(rust_loader));

        // Add Scheme loader for .sld files
        loaders.add_evaluating_loader(Box::new(SchemeLibraryLoader::new(
            self.state.borrow().fs().clone(),
        )));
    }

    /// Load bootstrap libraries and import them into the global environment,
    /// returning why `(scheme base)` could not be loaded, if it could not.
    fn load_bootstrap(&self) -> Option<LibraryError> {
        // Load (scheme base)
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][holds-nothing] bootstrap, from outside any loop, so the load \
                      may collect: holds nothing. `(scheme base)` is an `.sld`, whose body and \
                      environment its registry entry roots while it loads (#677)"
        )]
        let base = self.load_library(&["scheme".into(), "base".into()]).err();

        // Load Patina debug utilities
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][holds-nothing] bootstrap, from outside any loop: holds nothing. \
                      `(patina debug)` is built in Rust and runs no Scheme, but the loader's \
                      point B (`collect_if_pending` after registering) runs for every library, \
                      so a collection its environment's allocation posted may run here"
        )]
        let _ = self.load_library(&["patina".into(), "debug".into()]);

        // Import (scheme base) into global environment
        if let Ok(lib) = self.get_loaded_library(&["scheme".into(), "base".into()]) {
            for name in lib.export_names() {
                lib.import_into(&self.heap, &self.global_env, name, name);
            }
        }

        // Import (patina debug) into global environment
        if let Ok(lib) = self.get_loaded_library(&["patina".into(), "debug".into()]) {
            for name in lib.export_names() {
                lib.import_into(&self.heap, &self.global_env, name, name);
            }
        }

        // `import` and the reserved `expand` keyword are not `(scheme base)`
        // exports. Seed them so the frontend can handle or diagnose them.
        stdlib::seed_top_level_syntax(&self.global_env, &self.heap);
        base
    }

    /// Get an already-loaded library by name.
    fn get_loaded_library(&self, name: &[String]) -> Result<Library, LibraryError> {
        self.library_registry
            .borrow()
            .get(name)
            .cloned()
            .ok_or_else(|| LibraryError::not_found(name))
    }

    /// Return library search paths from the library registry.
    fn library_search_paths(&self) -> Vec<std::path::PathBuf> {
        self.library_registry.borrow().search_paths().to_vec()
    }

    /// Add a library search path (for testing).
    ///
    /// Counterpart of `Evaluator::add_library_search_path` on the
    /// tree-walker, so tests that resolve libraries outside `lib/` (the
    /// upstream SRFI suites) can run on both backends.
    pub fn add_library_search_path(&self, path: std::path::PathBuf) {
        self.library_registry.borrow_mut().add_search_path(path);
    }

    /// Add a library search path ahead of every existing one (the CLI's `-I`).
    pub fn prepend_library_search_path(&self, path: std::path::PathBuf) {
        self.library_registry.borrow_mut().prepend_search_path(path);
    }

    /// Evaluate an inline `(define-library ...)` form.
    ///
    /// Parses the datum with the same loader the `.sld` path uses (includes
    /// resolve against the current directory), evaluates the body, and
    /// registers the library — replacing a previous same-named one, so
    /// re-evaluating the form at the REPL redefines it.
    fn eval_inline_define_library(&self, form: TaggedValue) -> Result<(), LibraryError> {
        let heap = self.heap.clone();
        let instance = Rc::clone(heap.borrow().instance());
        let can_load_library = |lib_name: &[String]| {
            patina_frontend::cond_expand::library_available(&instance, lib_name)
        };
        let loader = SchemeLibraryLoader::new(self.state.borrow().fs().clone());
        let parse = |form| {
            loader.parse_inline_form(form, std::path::Path::new("."), &heap, &can_load_library)
        };
        let parsed = match parse(form) {
            // A read that ran out of descriptors collects and parses again
            // (#783). The datum is a word in this frame, so a handle roots it
            // across the collection, and the parse reads it back.
            Err(error @ LibraryError::OutOfDescriptors(_)) => {
                let held = heap.borrow().hold(form);
                if !self.collect_for_loader() {
                    return Err(error);
                }
                let form = heap.borrow().held(&held);
                parse(form)?
            }
            parsed => parsed?,
        };

        let loading = LibraryRegistry::begin_loading_scoped(
            &self.library_registry,
            &parsed.name,
            patina_core::ThreadId::PRIMORDIAL,
        )?;
        let result = self.evaluate_parsed_library(parsed, &loading);
        drop(loading);
        let lib = result?;
        self.library_registry.borrow_mut().register_or_replace(lib);
        // Point B: a run of `define-library` forms runs no other code that
        // could collect (#614).
        self.collect_if_pending();
        Ok(())
    }

    /// Compile a source string to bytecode and disassemble it to stdout.
    ///
    /// Used by the `(vm-compile ...)` REPL special form.
    pub fn disasm_source(&self, source: &str) -> Result<(), VmBackendError> {
        // Each form is printed as soon as it compiles, so a form that fails
        // to desugar or compile follows the code of the forms before it,
        // and each form's pool is dropped with its code.
        self.compile_each(source, |(top, nested), _literals| {
            crate::disasm::disassemble(&top, &nested);
        })
    }

    /// Desugar and compile each form of `source` in the global environment,
    /// as [`disasm_source`](Self::disasm_source) prints them, and answer
    /// the code, never loaded or run: for tests that assert what a form
    /// compiles to on the real path, its link tables' pinned operands among
    /// it (#837). The forms are compiled one after another, none run, so a
    /// form sees the environment as it was before `source`, but for the
    /// identities an earlier form's macro-introduced definitions record.
    #[doc(hidden)]
    pub fn compile_for_inspection(&self, source: &str) -> Result<Inspected, VmBackendError> {
        let mut inspected = Inspected {
            units: Vec::new(),
            literals: Vec::new(),
        };
        self.compile_each(source, |unit, literals| {
            inspected.units.push(unit);
            inspected.literals.push(literals);
        })?;
        Ok(inspected)
    }

    /// Desugar and compile each form of `source` in the global environment,
    /// none loaded or run, and hand `each` a form's code with the literal
    /// pool that roots the words its constants and its link table copied
    /// (#869, #837) as soon as that form has compiled, before the next is
    /// desugared: the caller keeps the pool as long as the code, or drops
    /// both. A form that fails ends the walk with its error, after `each`
    /// has had every form before it.
    fn compile_each(
        &self,
        source: &str,
        mut each: impl FnMut(
            (crate::types::CodeObject, Vec<crate::types::CodeObject>),
            patina_core::LiteralPool,
        ),
    ) -> Result<(), VmBackendError> {
        use patina_frontend::Parser;

        let heap = self.heap.clone();
        let parsed = Parser::new(source)
            .and_then(|mut parser| {
                patina_core::NoGcScope::with_cx(&heap, |cx| {
                    let forms = parser.parse_all(cx)?;
                    Ok(forms
                        .into_iter()
                        .map(patina_core::Value::tagged)
                        .collect::<Vec<_>>())
                })
            })
            .map_err(|e| VmBackendError::Compile(e.to_string()).with_diagnostic(e.diagnostic()))?;

        let desugarer = Desugarer::with_env(Rc::clone(&self.global_env))
            .with_fs(self.state.borrow().fs().clone());
        for tv in parsed {
            let literals = patina_core::LiteralPool::new(&heap.borrow());
            let core_expr = patina_core::NoGcScope::cross(&heap, [tv], |cx, [form]| {
                desugarer.desugar_tagged(form, cx, &literals)
            })
            .map_err(VmBackendError::from)?;

            let registry = Rc::clone(self.state.borrow().primitive_registry());
            let unit = compile_with_qq_resolving(
                &core_expr,
                &literals,
                &heap,
                &self.global_env,
                &registry,
            )?;
            each(unit, literals);
        }
        Ok(())
    }

    /// Load a library by name (shared heap variant for TaggedValue compatibility).
    pub fn load_library(&self, name: &[String]) -> Result<Library, LibraryError> {
        // Check if already loaded
        {
            let registry = self.library_registry.borrow();
            if let Some(lib) = registry.get(name) {
                return Ok(lib.clone());
            }
        }

        // Circular dependency detection, ended on every way out (#436).
        let loading = LibraryRegistry::begin_loading_scoped(
            &self.library_registry,
            name,
            patina_core::ThreadId::PRIMORDIAL,
        )?;

        let search_paths = self.library_search_paths();
        let heap = self.heap.clone();

        // Try simple (Rust) loaders first
        let rust_result = {
            let loaders = self.loader_registry.borrow();
            loaders.try_simple_load_with_heap(name, &search_paths, &heap)?
        };

        let lib = if let Some(lib) = rust_result {
            lib
        } else {
            // Try evaluating (Scheme .sld) loaders
            let instance = Rc::clone(heap.borrow().instance());
            let can_load_library = |lib_name: &[String]| {
                patina_frontend::cond_expand::library_available(&instance, lib_name)
            };

            // A read that ran out of descriptors collects where this load
            // may and parses again (#783). Nothing in this frame is a heap
            // value: the parse's are garbage until it returns.
            let parsed = parse_again_after_collecting(
                || self.collect_for_loader(),
                || {
                    let loaders = self.loader_registry.borrow();
                    loaders.try_parse_with_heap_and_library_checker(
                        name,
                        &search_paths,
                        &heap,
                        &can_load_library,
                    )
                },
            )?;

            match parsed {
                Some(parsed) => self.evaluate_parsed_library(parsed, &loading)?,
                None => return Err(LibraryError::not_found_in(name, &search_paths)),
            }
        };

        // End loading tracking
        drop(loading);

        // Register the library
        let _ = self.library_registry.borrow_mut().register(lib);
        // Point B, between this library and the next the importer loads.
        self.collect_if_pending();

        // Return from registry
        self.library_registry
            .borrow()
            .get(name)
            .cloned()
            .ok_or_else(|| LibraryError::not_found(name))
    }

    /// Evaluate a parsed library (from a .sld file) using the VM.
    ///
    /// Instead of creating a temporary VmState, we execute body expressions
    /// directly in the main state, each linked in `lib_env` and run with no
    /// closure (`execute`), the main state's globals left the program's
    /// (#823).
    /// This ensures continuations, code objects, and closures all live in the
    /// single real execution context.
    ///
    /// The body and `lib_env` go into `loading`'s registry entry first,
    /// which roots them until the load ends, so the load collects where it
    /// runs outermost: inside each body form, and between the forms and the
    /// libraries it imports (#677). A load under a guard, an `import` met
    /// while a form is expanded, collects at none of these.
    fn evaluate_parsed_library(
        &self,
        parsed: patina_runtime::library_loader::ParsedLibrary,
        loading: &Loading,
    ) -> Result<Library, LibraryError> {
        // Create a fresh environment for this library, sharing the global heap
        // so TaggedValue indices are compatible with the global environment.
        let lib_env = Rc::new(Environment::with_heap(&self.heap));
        let declarations = parsed.hand_to(loading, &lib_env);

        // Step 1: Resolve imports into lib_env
        for import_set in &declarations.imports {
            #[expect(
                clippy::disallowed_methods,
                reason = "[may-collect][rooted] holds `lib_env` and the body across each import's \
                          load, which this load's registry entry roots (#677); the declarations \
                          hold no value"
            )]
            self.process_import_set(import_set, &lib_env)?;
        }

        // Step 2: compile and execute each body expression in the main
        // VmState, its unit linked in lib_env: its frames read and define
        // the library's bindings through the unit's table, even when a
        // continuation resumes them after the load (#779, #836), and run with
        // no closure (`execute`); the closures they make read it through the
        // same unit's table, so no seeding or merge is needed. The
        // main state's globals stay the program's environment, which
        // `interaction-environment` answers during the load as after it
        // (#823).

        // A relative `include` in the body resolves beside the `.sld`.
        let source = declarations.source.as_deref();
        let desugarer = Desugarer::with_env(lib_env.clone())
            .with_fs(self.state.borrow().fs().clone())
            .with_include_base_of(source);
        let shared_heap = self.heap.clone();

        {
            let mut state = self.state.borrow_mut();
            let run = |state: &mut VmState| -> Result<(), LibraryError> {
                loop {
                    collect_ahead_of_form(state, None);
                    let Some(form) = loading.next_form() else {
                        break;
                    };
                    // The form's literals, rooted until its code is loaded
                    // (#705, #869).
                    let literals = patina_core::LiteralPool::new(&shared_heap.borrow());
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "[cx] the import callback loads libraries during the expansion, \
                                  which holds the form and the partial expansion: values of the \
                                  context the expansion runs in (`NoGcScope::cross`), beneath \
                                  which nothing collects"
                    )]
                    let core_expr =
                        patina_core::NoGcScope::cross(&shared_heap, [form], |cx, [form]| {
                            desugarer.desugar_with_imports(
                                form,
                                cx,
                                &literals,
                                |set, env| {
                                    crate::runtime::vm_state::vm_process_import_set(
                                        state, set, env, None,
                                    )
                                },
                                |e| {
                                    patina_runtime::LibraryError::processing(
                                        source,
                                        format!("desugar error: {e}"),
                                        e.diagnostic(),
                                    )
                                    .at_opt(e.source_location().cloned())
                                },
                            )
                        })?;

                    let (top, nested) = compile_with_qq_resolving(
                        &core_expr,
                        &literals,
                        &shared_heap,
                        &lib_env,
                        state.primitive_registry(),
                    )
                    .map_err(|e| {
                        patina_runtime::LibraryError::processing(
                            source,
                            format!("compile error: {}", e),
                            e.diagnostic(),
                        )
                    })?;
                    drop(core_expr);

                    // The pool goes with the load, before the form runs
                    // (#869, M2).
                    let unit = state.load_unit(top, nested, &lib_env, literals);
                    let top_id = unit.id();
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "[may-collect][rooted] outermost when the load is, so the run may \
                                  collect (point D, #677). Holds `lib_env` and the body's later \
                                  forms, which this load's registry entry roots, and the program's \
                                  environment, which the machine's `globals` hold. The form's \
                                  constants are in its descriptor, which its frame roots (#942), \
                                  and the records the code uses are held by its unit, which its \
                                  frame, a marked closure or the running code reports"
                    )]
                    let result = execute(state, unit);
                    state.release_unit_if_unescaped(top_id);

                    result.map_err(|e| {
                        patina_runtime::LibraryError::processing(
                            source,
                            format!("runtime error: {}", e),
                            e.diagnostic(),
                        )
                        .at_opt(e.source_location().cloned())
                    })?;
                }
                Ok(())
            };
            run(&mut state)?;
        }

        // Step 3: Assemble the library and resolve its exports
        build_library(&self.heap, declarations, lib_env)
    }

    /// Resolve an import set into the given environment.
    fn process_import_set(
        &self,
        import_set: &ImportSet,
        lib_env: &Rc<Environment>,
    ) -> Result<(), LibraryError> {
        // Loading may re-enter Scheme. Borrow state only after it completes.
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][holds-nothing] holds nothing of its own: `lib_env` is the \
                      caller's, and its call site gives the reason; the state is borrowed only \
                      after the load"
        )]
        let library = patina_core::walk::ensure_sufficient_stack(|| {
            self.load_library(import_set.library_name())
        })?;
        let mut state = self.state.borrow_mut();
        for binding in import_set.resolve_bindings(library.export_names()) {
            let (name, export) = binding?;
            import_export(&mut state, lib_env, name, &library, &export);
        }
        Ok(())
    }

    /// Point B (#677): a collection pending where a load ends runs now, if
    /// nothing defers here (`vm_state::collect_if_pending`). Inside a run, the
    /// state is borrowed and the run's own safe points will service it.
    fn collect_if_pending(&self) {
        if let Ok(mut state) = self.state.try_borrow_mut() {
            collect_if_pending(&mut state);
        }
    }

    /// The collection a library read that ran out of descriptors asks for
    /// (`vm_state::collect_for_loader`, #783). Inside a run, which borrows
    /// the state, it is posted and counted for the run's safe points.
    /// Returns whether a collection ran.
    fn collect_for_loader(&self) -> bool {
        match self.state.try_borrow_mut() {
            Ok(mut state) => collect_for_loader(&mut state),
            Err(_) => {
                patina_core::GcController::post_at_call(
                    &self.heap,
                    patina_core::AtCall::Asked(patina_core::CollectKind::Major),
                );
                false
            }
        }
    }
}

impl Default for VmBackend {
    fn default() -> Self {
        Self::new()
    }
}

/// What a program's `import` reports when one of its libraries cannot be
/// loaded or bound, whether the backend loads it (`top_level_import_sets`)
/// or the expansion does.
fn import_error(error: LibraryError) -> VmBackendError {
    VmBackendError::Runtime {
        message: error.to_string(),
        location: error.source_location().cloned(),
    }
    .with_diagnostic(error.diagnostic())
}

/// The backend made the heap, so dropping it tears the heap down: the
/// objects' environments hold the heap, which otherwise outlived its
/// interpreter with everything in it, unwritten port output among it
/// (`patina_core::heap::teardown`, #604). The file ports are written out
/// once the heap's borrow is released (#785). A heap someone still holds a
/// borrow of is left as it is, leaking rather than freeing what the borrow
/// may read, and so is one a [`NoGcScope`](patina_core::NoGcScope) is open
/// over.
///
/// The driver goes back first: the machine still has it where a panic
/// unwound a run and the host caught it.
impl Drop for VmBackend {
    fn drop(&mut self) {
        self.state.get_mut().give_back_driver();
        patina_core::heap::teardown(&self.heap);
    }
}

impl patina_primitives::HostPrimitives for VmBackend {
    fn register_host_primitive(
        &mut self,
        library: &[String],
        primitive: patina_primitives::PrimitiveFn,
    ) -> Result<(), patina_runtime::RegisterError> {
        let (name, arity) = (primitive.name, primitive.arity.clone());
        let qualified: Rc<str> = Rc::from(primitive.qualified_name());
        self.library_registry
            .borrow()
            .check_host_export(library, name)?;
        let index = self
            .state
            .borrow_mut()
            .register_primitive(primitive)
            .ok_or(patina_runtime::RegisterError::Running)?;
        let procedure = patina_core::Procedure::primitive(name, arity, qualified, Some(index));
        // The library's namespace roots it from the export on, and nothing
        // collects before.
        let value = self.heap.borrow().alloc_procedure(procedure);
        self.library_registry
            .borrow_mut()
            .export_from_host_library(library, name, value, &self.heap);
        Ok(())
    }
}

impl Backend for VmBackend {
    type Error = VmBackendError;

    fn heap(&self) -> &SharedHeap {
        &self.heap
    }

    /// If an idle collection is due (`docs/GC_DESIGN.md` §6). Beneath a run
    /// it does nothing.
    fn notify_idle(&self) -> bool {
        self.state
            .try_borrow_mut()
            .is_ok_and(|mut state| collect_idle(&mut state))
    }

    /// The source map's positions are attached to CoreExpr nodes during
    /// desugaring, then threaded through the compiler pipeline into
    /// CodeObject source maps.
    fn eval_in(
        &self,
        env: &OwnedEnvironment,
        expr: &Owned,
        source_map: Option<&Rc<RefCell<patina_frontend::SourceMap>>>,
    ) -> Result<Owned, Self::Error> {
        let (env, word) = {
            let heap = self.heap.borrow();
            (heap.held_environment(env), heap.held(expr))
        };
        let value = self.eval_datum(word, &env, source_map)?;
        Ok(self.heap.borrow().hold(value))
    }

    /// Marks the primitive the definition rebinds, as the `Define`
    /// instruction does (`define_global`), so that code compiled before it
    /// calls the new value (#673).
    fn define_in(&self, env: &OwnedEnvironment, name: &str, value: &Owned) {
        let (env, value) = {
            let heap = self.heap.borrow();
            (heap.held_environment(env), heap.held(value))
        };
        define_global(&mut self.state.borrow_mut(), &env, Rc::from(name), value);
    }

    /// Builds the application as `CoreExpr` and runs it as a form, consulting
    /// no binding (`call_procedure`, #710).
    fn call_owned(&self, f: &Owned, args: &[Owned]) -> Result<Owned, Self::Error> {
        let (callee, operands) = {
            let heap = self.heap.borrow();
            (
                heap.held(f),
                args.iter().map(|arg| heap.held(arg)).collect::<Vec<_>>(),
            )
        };
        let value = self.call_procedure(callee, &operands)?;
        Ok(self.heap.borrow().hold(value))
    }

    /// The VM's global environment is always a namespace.
    fn global_namespace(&self) -> OwnedEnvironment {
        self.heap
            .borrow()
            .hold_namespace(Rc::clone(&self.global_env))
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Tests
// ─────────────────────────────────────────────────────────────────────────────

impl patina_runtime::HasDiagnostic for VmBackendError {
    fn diagnostic(&self) -> patina_runtime::Diagnostic {
        match self {
            Self::WithDiagnostic { diagnostic, .. } => (**diagnostic).clone(),
            Self::Desugar { message, .. } => {
                patina_runtime::Diagnostic::new(patina_runtime::DiagnosticKind::Syntax, message)
            }
            _ => patina_runtime::Diagnostic::new(
                patina_runtime::DiagnosticKind::Runtime,
                self.to_string(),
            ),
        }
    }
}

/// What [`VmBackend::compile_for_inspection`] answers: each form's code,
/// never loaded, with the literal pools that root the words its constants
/// and its link tables' pinned entries copied (#869, #837), held as long as
/// the code. Nothing may load this code. The code is lent, never moved out
/// ([`Inspected::units`]): a caller that took it and dropped the pools
/// would hold code whose constants and pinned entries nothing roots, and a
/// collection could free what they name.
#[doc(hidden)]
pub struct Inspected {
    /// Each form's top-level code object and the lambdas compiled with it.
    units: Vec<(crate::types::CodeObject, Vec<crate::types::CodeObject>)>,
    /// The forms' pools, one per unit.
    literals: Vec<patina_core::LiteralPool>,
}

impl Inspected {
    /// Each form's top-level code object and the lambdas compiled with it,
    /// borrowed from this, which holds the pools that root them.
    pub fn units(&self) -> &[(crate::types::CodeObject, Vec<crate::types::CodeObject>)] {
        &self.units
    }

    /// The pools of the forms, one per unit, which a test may read a
    /// constant's literal through.
    pub fn literals(&self) -> &[patina_core::LiteralPool] {
        &self.literals
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "[test] unit tests evaluate through the interpreter from outside any loop, as an \
              embedder does"
)]
mod tests {
    use super::*;
    use crate::types::instruction::ControlForm;
    use patina_interpreter::Interpreter;

    fn eval(code: &str) -> TaggedValue {
        let backend = VmBackend::new();
        let interp = Interpreter::new(backend);
        // Use eval_program to handle multiple top-level expressions.
        let value = interp.eval_program(code).expect("eval failed");
        interp.raw_value(&value)
    }

    /// A built-in that a program takes from a name is marked, for every site
    /// of it, only where code compiled before relies on the name (#1482): a
    /// program with a `car` of its own leaves its libraries' `car` fast. By a
    /// definition over the import, by an import over it, and for the two
    /// control forms, whose marks are apart. What is written into the cell that
    /// holds the built-in is marked whether or not the program relies on it,
    /// since others may name the cell.
    #[test]
    fn a_built_in_is_marked_where_code_relies_on_its_name() {
        const CDR_AS_CAR: &str = "(import (rename (only (scheme base) cdr) (cdr car)))";
        let marked = |before: &str, change: &str| {
            let interp = Interpreter::new(VmBackend::new());
            interp.eval_program(before).expect("evaluates");
            let marks = |interp: &Interpreter<VmBackend>| {
                let state = interp.backend().state.borrow();
                let index = state.primitive_registry().resolve_index("scheme.base/car");
                let car = state.is_primitive_shadowed(index.expect("`car` is registered"));
                (car, state.is_control_shadowed(ControlForm::DynamicWind))
            };
            assert_eq!(marks(&interp), (false, false), "{before}");
            interp.eval_program(change).expect("evaluates");
            marks(&interp)
        };
        let car = "(define (car x) x)";
        let of_program = "(define-syntax first (syntax-rules () ((_ p) (car p))))";
        for (before, change, expected) in [
            ("1", car, false),
            ("(define (f p) (cdr p))", car, false),
            ("(define (f p) (car p))", car, true),
            ("(define-values (f) (lambda (p) (car p)))", car, true),
            (
                "1",
                "(begin (define (f p) (car p)) (define (car x) x))",
                true,
            ),
            (
                of_program,
                "(define (f p) (first p)) (define (car x) x)",
                true,
            ),
            ("1", CDR_AS_CAR, false),
            ("(define (f p) (car p))", CDR_AS_CAR, true),
            // The new binding is the program's own, or `cdr`'s.
            (car, "(define (f p) (car p)) (define (car y) y)", false),
            (
                CDR_AS_CAR,
                "(define (f p) (car p)) (define (car y) y)",
                false,
            ),
            ("1", "(set! car cdr)", true),
            ("(define first car)", "(define first cdr)", true),
        ] {
            assert_eq!(marked(before, change).0, expected, "{before} {change}");
        }
        let wind = "(define (dynamic-wind a b c) (b))";
        let use_it = "(define (f t) (dynamic-wind t t t))";
        assert_eq!(marked("1", wind), (false, false));
        assert_eq!(marked(use_it, wind), (false, true));
    }

    /// The interpreter's source-named evaluation is generic over backends, so
    /// a program run on the VM gets its errors placed and quoted from the
    /// source map, and `-k`'s outcome counts them, as on the tree-walker.
    #[test]
    fn source_named_evaluation_places_and_counts_vm_errors() {
        let interp = Interpreter::new(VmBackend::new());
        let (result, source_map) =
            interp.eval_program_with_source_name("(define x 1)\n\n(no-such x)\n", "t.scm");
        let error = result.expect_err("an unbound variable");
        let rendered =
            patina_interpreter::format_backend_error_with_source(&error, &source_map.borrow());
        assert!(rendered.contains("t.scm:3:2"), "{rendered}");
        assert!(rendered.contains("3 | (no-such x)"), "{rendered}");

        let (_, outcome) =
            interp.eval_program_resilient_with_source_name("(no-such)\n(also-no-such)\n", "k.scm");
        assert_eq!(outcome.eval_errors, 2);
        assert!(outcome.read_to_end);
    }

    /// `compile_for_inspection` answers each form's code on the real path,
    /// none of it loaded or run (#837), and `disasm_source` prints what it
    /// answers: here a form defining `g` compiles, after the program's
    /// import, to the inline `car` on the global `car`, and `g` stays
    /// unbound since nothing ran.
    #[test]
    fn compile_for_inspection_answers_each_forms_code_unloaded() {
        let interp = Interpreter::new(VmBackend::new());
        interp
            .eval_program("(import (scheme base))")
            .expect("imports");
        let backend = interp.backend();
        let inspected = backend
            .compile_for_inspection("(define (g p) (car p)) (g '(1 2))")
            .expect("compiles");
        assert_eq!(inspected.units().len(), 2, "a unit per form");
        assert_eq!(inspected.literals().len(), 2, "and its pool");
        let (_, nested) = &inspected.units()[0];
        let code = &nested[0];
        let car = code
            .instructions
            .iter()
            .find_map(|instr| match instr {
                crate::types::Instruction::Car { link, .. } => Some(*link),
                _ => None,
            })
            .expect("the inline car");
        assert_eq!(&**code.links.name(car), "car");
        assert!(code.links.pinned().is_empty(), "nothing links yet");
        assert!(code.links.namespace().is_none(), "never loaded");
        assert!(backend.global_env.get(&backend.heap, "g").is_none());
        backend
            .disasm_source("(car '(1 2))")
            .expect("prints what it compiles");
    }

    /// `disasm_source` (`--dump`, the REPL's `vm-compile`) prints each form
    /// as soon as it compiles, so the forms before one that fails are
    /// printed ahead of its error, as they were before #837 shared the
    /// walk with `compile_for_inspection`: `compile_each` hands over the
    /// first form's code before the second fails to desugar.
    #[test]
    fn each_form_is_handed_over_before_a_later_form_fails() {
        let backend = VmBackend::new();
        let mut handed = 0;
        let error = backend
            .compile_each("(define x 1) (if)", |(top, _), literals| {
                assert!(!top.instructions.is_empty());
                drop(literals);
                handed += 1;
            })
            .expect_err("the second form fails");
        assert_eq!(handed, 1, "the first form, before the error: {error}");
        assert!(error.to_string().contains("if"), "{error}");
    }

    #[test]
    fn let_simple() {
        assert_eq!(eval("(let ((x 5)) (+ x 1))").as_fixnum(), Some(6));
    }

    #[test]
    fn addition() {
        assert_eq!(eval("(+ 1 2)").as_fixnum(), Some(3));
    }

    #[test]
    fn conditional() {
        assert_eq!(eval("(if #t 42 0)").as_fixnum(), Some(42));
    }

    #[test]
    fn define_and_ref() {
        assert_eq!(eval("(begin (define x 10) x)").as_fixnum(), Some(10));
    }

    #[test]
    fn lambda_call() {
        assert_eq!(eval("((lambda (x) (+ x 1)) 41)").as_fixnum(), Some(42));
    }

    #[test]
    fn closure_capture() {
        assert_eq!(
            eval("((lambda (x) ((lambda () x))) 99)").as_fixnum(),
            Some(99)
        );
    }

    #[test]
    fn tail_recursive_fibonacci() {
        let code = "(define (fib-iter n a b)
                      (if (= n 0)
                          a
                          (fib-iter (- n 1) b (+ a b))))
                    (fib-iter 10 0 1)";
        assert_eq!(eval(code).as_fixnum(), Some(55));
    }

    /// The operations the machine runs inline on two flonums (5f.2, #1058),
    /// the comparisons as a value and as a test too, where one is fused with
    /// its branch.
    const FLONUM_OPS: &str = "
        (define (add a b) (+ a b))
        (define (sub a b) (- a b))
        (define (mul a b) (* a b))
        (define (lt a b) (< a b))
        (define (gt a b) (> a b))
        (define (le a b) (<= a b))
        (define (ge a b) (>= a b))
        (define (eq a b) (= a b))
        (define (if-lt a b) (if (< a b) #t #f))
        (define (if-gt a b) (if (> a b) #t #f))
        (define (if-le a b) (if (<= a b) #t #f))
        (define (if-ge a b) (if (>= a b) #t #f))
        (define (if-eq a b) (if (= a b) #t #f))";

    /// Operands of every kind a number has, and of some that are none, and
    /// `answers`, which gives the answer or the error of a procedure for each
    /// pair of them. An operation that code runs inline is held to the
    /// registry's handler by it, which is called through the variable that
    /// holds it.
    struct Operands {
        interp: Interpreter<VmBackend>,
    }

    impl Operands {
        const ALL: [&str; 29] = [
            "0.0",
            "-0.0",
            "1.0",
            "-1.5",
            "0.1",
            "1e308",
            "-1e308",
            "5e-324",
            "4503599627370497.5",
            "1152921504606846976.0",
            "+inf.0",
            "-inf.0",
            "+nan.0",
            "odd-nan",
            "0",
            "1",
            "-7",
            "1152921504606846975",
            "(expt 2 80)",
            "1/3",
            "(make-rectangular 1 2)",
            "(make-rectangular 1.5 -0.0)",
            "'a",
            "\"1.0\"",
            "'()",
            "#f",
            "(list 1 2)",
            "(vector 1)",
            "32767",
        ];

        fn new() -> Self {
            let mut interp = Interpreter::new(VmBackend::new());
            let odd_nan = f64::from_bits(0xFFF8_0000_0000_0001);
            let odd_nan = interp.with(|cx| {
                let nan = cx.alloc_real(odd_nan);
                cx.hold(nan)
            });
            interp
                .eval_program("(import (scheme base) (scheme complex) (scheme write))")
                .unwrap();
            interp.define("odd-nan", &odd_nan);
            interp
                .eval_program(&format!(
                    "(define operands (list {}))
                     (define (answer f . arguments)
                       (guard (e (#t (error-object-message e))) (apply f arguments)))
                     (define (answers f as bs)
                       (map (lambda (a) (map (lambda (b) (answer f a b)) bs)) as))
                     (define (answers-of-one f)
                       (list (map (lambda (a) (answer f a)) operands)))",
                    Self::ALL.join(" ")
                ))
                .unwrap();
            Self { interp }
        }

        /// The answers of the lists of `lists`, a flonum by its bits.
        fn answers(&self, lists: &str) -> Vec<String> {
            let rows = self.interp.eval_program(lists).unwrap();
            let heap = self.interp.backend().heap().borrow();
            let list = |mut tv: TaggedValue| {
                let mut items = Vec::new();
                while tv.is_pair() {
                    items.push(heap.car(tv));
                    tv = heap.cdr(tv);
                }
                items
            };
            list(self.interp.raw_value(&rows))
                .into_iter()
                .flat_map(list)
                .map(|answer| match heap.get_real(answer) {
                    Some(real) => format!("flonum {:#x}", real.to_bits()),
                    None => patina_core::debug_format::format_tagged(answer, &heap),
                })
                .collect()
        }
    }

    /// Every operation answers what the registry's handler does, bit for
    /// bit, over each pair of operands of these: flonums of every class,
    /// with a box and without (5f.4), two NaNs among them, and every other
    /// kind of number, and what is no number, whose error is the handler's.
    #[test]
    fn inline_arithmetic_answers_as_the_handler_does_for_every_kind_of_operand() {
        let operands = Operands::new();
        operands.interp.eval_program(FLONUM_OPS).unwrap();
        let answers = |f: &str| operands.answers(&format!("(answers {f} operands operands)"));
        const COUNT: usize = Operands::ALL.len();
        for (handler, inline) in [
            ("+", &["add"][..]),
            ("-", &["sub"]),
            ("*", &["mul"]),
            ("<", &["lt", "if-lt"]),
            (">", &["gt", "if-gt"]),
            ("<=", &["le", "if-le"]),
            (">=", &["ge", "if-ge"]),
            ("=", &["eq", "if-eq"]),
        ] {
            let handled = answers(handler);
            assert_eq!(handled.len(), COUNT * COUNT);
            for inline in inline {
                for (i, (inlined, handled)) in answers(inline).iter().zip(&handled).enumerate() {
                    let (a, b) = (Operands::ALL[i / COUNT], Operands::ALL[i % COUNT]);
                    assert_eq!(inlined, handled, "({inline} {a} {b})");
                }
            }
        }
    }

    /// So does a comparison with a literal, one that the instruction holds
    /// (#1425) and one just too large for it, and every predicate of one
    /// operand: as a value, and as a test fused with its branch.
    #[test]
    fn inline_tests_answer_as_the_handler_does_for_every_kind_of_operand() {
        let operands = Operands::new();
        let same = |handled: &str, call: &str| {
            let handled = operands.answers(handled);
            assert_eq!(handled.len(), Operands::ALL.len());
            for form in [call, &format!("(if {call} #t #f)")] {
                let inlined = format!("(answers-of-one (lambda (a) {form}))");
                for (i, inlined) in operands.answers(&inlined).iter().enumerate() {
                    assert_eq!(inlined, &handled[i], "{form} of {}", Operands::ALL[i]);
                }
            }
        };
        for comparison in ["<", ">", "<=", ">=", "="] {
            for literal in ["0", "1", "-7", "32767", "-32768", "32768", "-32769"] {
                same(
                    &format!("(answers {comparison} operands (list {literal}))"),
                    &format!("({comparison} a {literal})"),
                );
            }
        }
        for predicate in ["zero?", "not", "null?", "pair?", "vector?", "symbol?"] {
            same(
                &format!("(answers-of-one {predicate})"),
                &format!("({predicate} a)"),
            );
        }
    }

    /// A primitive that a host puts in the place of another is the one that
    /// code loaded before calls, though that code was given the other's
    /// handler (#1425), and by the new one's count of arguments.
    #[test]
    fn code_loaded_before_calls_the_primitive_a_host_replaced_one_with() {
        fn count<'gc>(
            _: &mut patina_core::Cx<'gc>,
            args: &[patina_core::Value<'gc>],
        ) -> Result<patina_core::Value<'gc>, patina_primitives::EvalError> {
            Ok(patina_core::Value::fixnum(args.len() as i64))
        }
        let interp = Interpreter::new(VmBackend::new());
        let eval = |code: &str| {
            let answer = interp.eval_program(code);
            answer.map(|answer| interp.display_tagged(&answer))
        };
        eval(
            "(import (scheme base))
             (define (one s) (string-length s))
             (define (two s) (string-length s s))",
        )
        .unwrap();
        assert_eq!(eval("(one \"abcd\")").unwrap(), "4");
        let refused = eval("(two \"abcd\")").unwrap_err().to_string();
        assert!(refused.contains("exactly 1 argument"), "{refused}");
        let replace = |name, handler| {
            let arity = patina_core::procedure::Arity::Exact(2);
            let primitive =
                patina_primitives::PrimitiveFn::new_cx("scheme.base", name, arity, "", handler);
            let mut state = interp.backend().state.borrow_mut();
            let (before, index) = (
                state.primitive_registry().len(),
                state.register_primitive(primitive).unwrap(),
            );
            index < before
        };
        // A primitive that is new replaces nothing.
        assert!(!replace(
            "a-new-name",
            count as patina_primitives::CxHandler
        ));
        assert_eq!(eval("(one \"abcd\")").unwrap(), "4");
        assert!(replace("string-length", count));
        assert_eq!(eval("(two \"abcd\")").unwrap(), "2");
        let refused = eval("(one \"abcd\")").unwrap_err().to_string();
        assert!(refused.contains("exactly 2 argument"), "{refused}");
        // Another primitive's sites are as they were.
        assert_eq!(eval("(vector-length (vector 1 2 3))").unwrap(), "3");
    }

    /// Two flonums never reach the handler: with one in its place that
    /// refuses every call, a loop of each operation runs, and a flonum with
    /// a fixnum does not.
    #[test]
    fn arithmetic_on_two_flonums_calls_no_handler() {
        fn refuse<'gc>(
            _: &mut patina_core::Cx<'gc>,
            _: &[patina_core::Value<'gc>],
        ) -> Result<patina_core::Value<'gc>, patina_primitives::EvalError> {
            Err(patina_primitives::EvalError::TypeError(
                "the handler".to_string(),
            ))
        }
        let interp = Interpreter::new(VmBackend::new());
        interp
            .eval_program(&format!(
                "(import (scheme base))
                 {FLONUM_OPS}
                 (define (loop f i)
                   (if (if-lt i 100.0) (begin (f i 2.0) (loop f (add i 1.0))) i))"
            ))
            .unwrap();
        for op in ["+", "-", "*", "<", ">", "<=", ">=", "="] {
            let replaced = interp.backend().state.borrow_mut().register_primitive(
                patina_primitives::PrimitiveFn::new_cx(
                    "scheme.base",
                    op,
                    patina_core::procedure::Arity::Min(0),
                    "",
                    refuse,
                ),
            );
            assert!(replaced.is_some(), "{op}");
        }
        for op in [
            "add", "sub", "mul", "lt", "gt", "le", "ge", "eq", "if-lt", "if-gt", "if-le", "if-ge",
            "if-eq",
        ] {
            let answer = interp.eval_program(&format!("(loop {op} 0.0)"));
            let answer = answer.unwrap_or_else(|e| panic!("{op} called its handler: {e}"));
            assert_eq!(interp.display_tagged(&answer), "100.0", "{op}");
            let error = interp.eval_program(&format!("({op} 1.0 2)"));
            let error = error.expect_err("a fixnum operand is the handler's");
            assert!(error.to_string().contains("the handler"), "{op}: {error}");
        }
    }
}
