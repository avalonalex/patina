//! Patina Tree-Walking Interpreter
//!
//! This crate contains the tree-walking interpreter backend for Patina Scheme.
//!
//! # Components
//!
//! - **TreeWalker** - Backend trait implementation wrapping the evaluator
//! - **Evaluator** - Core evaluation engine (eval module)
//! - **Special Forms** - Built-in special forms (quote, lambda, if, etc.)
//! - **Primitives** - Built-in procedures organized by category
//!
//! # Architecture
//!
//! The tree-walking interpreter directly evaluates the AST produced by the frontend.
//! It uses lexical scoping with environment chains and supports full R7RS semantics.
//!
//! # Using as a Backend
//!
//! ```ignore
//! use patina_tree_walker::TreeWalker;
//! use patina_runtime::Backend;
//!
//! let backend = TreeWalker::new();
//! let expr = backend.heap().borrow().hold(datum);
//! let result = backend.eval_in(&backend.global_namespace(), &expr, None)?;
//! ```
#![expect(
    clippy::disallowed_macros,
    reason = "the crate's `thread_local!` statics, all in `cps_eval::types`: \
              `CURRENT_TRAMPOLINE` and `UNHANDLED_IN_CALLBACK`, which hold no value: the running \
              trampolines, and a flag of theirs. Clippy takes this lint only at a crate root, so a new \
              `thread_local!` in the crate goes on this list, which a test in \
              `reentry_lint_control.rs` holds to the crate's sources (#622)"
)]

pub mod backend;
pub mod eval;
pub mod library_support;

// Re-export main types
pub use backend::TreeWalker;
pub use eval::{CpsEvaluator, EvalError, Evaluator, eval_cps};
pub use library_support::SchemeLibraryLoader;
