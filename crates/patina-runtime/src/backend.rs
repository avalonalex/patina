//! Backend trait for pluggable interpreter implementations
//!
//! This module defines the core `Backend` trait that allows Patina to support
//! multiple evaluation strategies (tree-walker, VM, JIT) without changing the
//! high-level interpreter API.
//!
//! # Design Philosophy
//!
//! The Backend trait abstracts over evaluation strategy while maintaining access
//! to the global environment (needed for REPL, library loading, etc.). Each backend
//! is responsible for:
//!
//! - Evaluating expressions in a given environment
//! - Managing its own internal state (stack, registers, etc.)
//! - Providing a handle on its global namespace (`global_namespace`); the
//!   environment itself is the raw layer, through `heap()` and
//!   `Heap::held_environment`

use patina_core::{Owned, OwnedEnvironment, SourceMap};
use std::cell::RefCell;
use std::rc::Rc;

/// Core trait for interpreter backend implementations
///
/// This trait abstracts over different evaluation strategies:
/// - Tree-walker: Direct AST interpretation with trampoline TCO
/// - VM: Bytecode compilation and stack-based execution
/// - JIT: Native code generation with LLVM/Cranelift
///
/// Each backend must provide:
/// 1. Its heap (`heap`) and a backend-specific error type
/// 2. Evaluation of a datum in a namespace (`eval_in`)
/// 3. A handle on its global namespace (`global_namespace`)
///
/// and may override `define_in` and `call_owned`, which are written over
/// those.
///
/// # Words
///
/// The trait's methods are inside the embedding API's promise, changing only
/// by #601's convention (#831, `docs/README.md`, "Changing the embedding
/// API"). They take and answer `Owned` and `OwnedEnvironment`, which root
/// what they name through the call, so no caller keeps a bare word across one
/// (S1, 4b.12, #839). An implementor reads and makes handles through
/// `heap()`, by four of `Heap`'s methods, the ones inside the promise:
/// `held` and `held_environment` answer what a handle holds, live while the
/// handle is, and `hold` and `hold_namespace` make one. Nothing roots an
/// answer until it is held. The methods that took and answered bare words (`eval`,
/// `eval_global`, `eval_with_source_map`, `define`, `call` and `global_env`)
/// went at stage 5e (#1057); the names of these stay (question 5 (a) on
/// #839, ruled 2026-11-16).
pub trait Backend {
    /// Backend-specific error type
    ///
    /// Should implement `std::error::Error` and ideally wrap or convert
    /// `RuntimeError` for common semantic errors.
    type Error: std::error::Error + crate::HasDiagnostic + Send + Sync + 'static;

    /// The heap the backend's values live on, and its environments'. An
    /// environment keeps no handle to its heap (#704), so a host reaches
    /// the heap here.
    fn heap(&self) -> &crate::heap::SharedHeap;

    /// Evaluate the datum `expr` holds in the namespace `env` holds, and
    /// answer a handle on its value. The backend interprets it by R7RS's
    /// semantics, its tail calls proper.
    ///
    /// A driver entry: it may collect, with the datum and the namespace
    /// rooted by the caller's handles through the call. `source_map` is the
    /// map the datum was read into, when it was, so that what the evaluation
    /// reports carries its positions: a caller that reads a program with
    /// positions (a file, standard input, a session) passes it, and a backend
    /// that tracks none ignores it. The parameter list is question 1 (a) on
    /// #839, ruled 2026-11-16.
    ///
    /// Panics on a handle from another heap.
    fn eval_in(
        &self,
        env: &OwnedEnvironment,
        expr: &Owned,
        source_map: Option<&Rc<RefCell<SourceMap>>>,
    ) -> Result<Owned, Self::Error>;

    /// A handle on the backend's global namespace, which roots it until the
    /// handle is dropped: what `eval_in` and `define_in` take for the global
    /// environment. A fresh handle each call.
    ///
    /// An implementor answers `heap().borrow().hold_namespace(..)` of its
    /// global environment, which panics on a frame: a handle holds a
    /// namespace (question 4 (b) on #839, ruled 2026-11-16).
    fn global_namespace(&self) -> OwnedEnvironment;

    /// Bind `name` to the value `value` holds in the namespace `env` holds,
    /// as a program's `define` there does, so that code compiled there before
    /// the definition calls the new value as well. Evaluates nothing. Panics
    /// on a handle from another heap.
    ///
    /// The default writes the namespace's binding, which is all a backend
    /// needs that looks a name up at each call, as the tree-walker does. The
    /// VM compiles a call to a primitive's binding into a fast path, and
    /// marks the primitive before it rebinds the name, as its `Define`
    /// instruction does, so that the code compiled before stops taking the
    /// fast path (#673). A host defines through this, by way of
    /// `Interpreter::define` and `Interpreter::define_in`;
    /// `Environment::define` and `Environment::set` are the raw layer, which
    /// write the binding and nothing else.
    fn define_in(&self, env: &OwnedEnvironment, name: &str, value: &Owned) {
        let (env, value) = {
            let heap = self.heap().borrow();
            (heap.held_environment(env), heap.held(value))
        };
        patina_core::NamespaceView::of(&env).define(self.heap(), name, value);
    }

    /// Apply the procedure `f` holds to the values `args` hold as a top-level
    /// form, and answer a handle on its value: a driver entry, as `eval_in`
    /// is, which may collect while the callee runs, and in which a
    /// continuation captured behaves as one captured in a form does (#710).
    /// The handles root the callee and its arguments through the call. Panics
    /// on a handle from another heap.
    ///
    /// The default evaluates `((quote f) (quote arg) …)` in the global
    /// namespace, so it depends on what `quote` is bound to there. Both
    /// machines apply without consulting a binding: they build the
    /// application as `CoreExpr`, not as a datum to expand.
    fn call_owned(&self, f: &Owned, args: &[Owned]) -> Result<Owned, Self::Error> {
        let words: Vec<_> = {
            let heap = self.heap().borrow();
            std::iter::once(f)
                .chain(args)
                .map(|handle| heap.held(handle))
                .collect()
        };
        let form = patina_core::NoGcScope::cross_all(self.heap(), &words, |cx, values| {
            let quote = cx.intern_symbol("quote");
            let quoted: Vec<_> = values
                .iter()
                .map(|&v| {
                    let datum = cx.alloc_pair(v, patina_core::Value::NULL);
                    cx.alloc_pair(quote, datum)
                })
                .collect();
            let form = cx.list_from_iter(quoted);
            cx.hold(form)
        });
        #[expect(
            clippy::disallowed_methods,
            reason = "[may-collect][rooted] the call's own entry, outermost, so the backend's run \
                      may collect: holds the form, by a handle, and `words`, not read after the \
                      call, which the caller's handles root"
        )]
        let value = self.eval_in(&self.global_namespace(), &form, None);
        value
    }

    /// The host is about to wait, with nothing of the backend's running: run
    /// one collection first if the heap holds enough to be worth it, and give
    /// the memory it finds empty back to the system (5e.6, #1057). Answers
    /// whether a collection ran. A host asks by way of
    /// `Interpreter::notify_idle`, which says when one does.
    ///
    /// The default does nothing: a backend with no collector of its own has
    /// nothing to do before a wait.
    fn notify_idle(&self) -> bool {
        false
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "[test] unit tests of the trait's default methods against a mock backend that \
              evaluates nothing"
)]
mod tests {
    use super::*;
    use crate::Environment;
    use crate::error::RuntimeError;
    use patina_core::TaggedValue;

    /// A backend that answers the datum it is given, through the methods the
    /// trait requires alone.
    struct MockBackend {
        global: Rc<Environment>,
        heap: crate::heap::SharedHeap,
    }

    impl MockBackend {
        fn new() -> Self {
            let heap = crate::heap::new_shared_heap();
            Self {
                global: Rc::new(Environment::with_heap(&heap)),
                heap,
            }
        }

        fn hold(&self, n: i64) -> Owned {
            self.heap.borrow().hold(TaggedValue::fixnum(n))
        }
    }

    impl Backend for MockBackend {
        type Error = RuntimeError;

        fn heap(&self) -> &crate::heap::SharedHeap {
            &self.heap
        }

        fn eval_in(
            &self,
            env: &OwnedEnvironment,
            expr: &Owned,
            _: Option<&Rc<RefCell<SourceMap>>>,
        ) -> Result<Owned, Self::Error> {
            let heap = self.heap.borrow();
            heap.held_environment(env);
            Ok(heap.hold(heap.held(expr)))
        }

        fn global_namespace(&self) -> OwnedEnvironment {
            self.heap.borrow().hold_namespace(Rc::clone(&self.global))
        }
    }

    /// `define_in`'s default binds in the held namespace.
    #[test]
    fn define_in_defaults_to_the_namespace() {
        let backend = MockBackend::new();
        let ns = backend.global_namespace();
        backend.define_in(&ns, "x", &backend.hold(9));
        assert_eq!(
            patina_core::NamespaceView::of(&backend.global).get(backend.heap(), "x"),
            Some(TaggedValue::fixnum(9))
        );
    }

    /// `call_owned`'s default evaluates the quoted application, and leaves
    /// no handle of its own behind.
    #[test]
    fn call_owned_defaults_to_a_quoted_application() {
        let backend = MockBackend::new();
        let (f, args) = (backend.hold(5), [backend.hold(1), backend.hold(2)]);
        let before = backend.heap().borrow().handle_count();
        let form = backend.call_owned(&f, &args).unwrap();
        let heap = backend.heap().borrow();
        assert_eq!(
            patina_core::format_tagged(heap.held(&form), &heap),
            "((quote 5) (quote 1) (quote 2))"
        );
        assert_eq!(heap.handle_count(), before + 1);
    }

    /// A handle holds a namespace: a backend whose global environment is a
    /// frame, which a handle held until stage 5e, gets none (question 4 (b)
    /// on #839, ruled 2026-11-16).
    #[test]
    #[should_panic(expected = "a handle holds only a namespace")]
    fn a_frame_is_no_global_namespace() {
        let mut backend = MockBackend::new();
        backend.global = Rc::new(Environment::child_frame(Rc::clone(&backend.global)));
        let _ = backend.global_namespace();
    }
}
