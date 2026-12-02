use std::cell::Cell;
use std::rc::Rc;

use crate::cps_expr::LambdaShape;
use crate::environment::Environment;

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum Arity {
    Exact(usize),
    Min(usize),
    Range(usize, usize),
}

impl Procedure {
    /// A registry primitive as a procedure value. `registry_index` is the
    /// entry's index when the caller has it (the VM installs primitives
    /// eagerly), `None` to resolve lazily on first call.
    pub fn primitive(
        name: &'static str,
        arity: Arity,
        qualified_name: Rc<str>,
        registry_index: Option<usize>,
    ) -> Rc<Self> {
        Rc::new(Procedure::Primitive {
            name,
            arity,
            qualified_name,
            registry_index: Cell::new(registry_index),
        })
    }
}

/// A procedure's heap payload, by kind.
///
/// **The raw layer** (#831): outside the embedding API's promise
/// (`docs/README.md`, "Changing the embedding API"), though
/// `patina-interpreter` re-exports it. No promised signature names it; its
/// `CpsLambda` arm holds the lambda's shared shape since 4f.4 (#989), and
/// 4f.5 replaces the `Rc<Procedure>` around this arm with a host-payload
/// slab entry that keeps the shape's and the environment's `Rc`s.
#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum Procedure {
    /// Built-in primitive procedure
    Primitive {
        name: &'static str,
        arity: Arity,
        /// Pre-computed "library/name" key for PrimitiveRegistry lookup.
        /// Computed once at registration time to avoid format!() on every call.
        qualified_name: Rc<str>,
        /// Cached index into the primitive registry (opaque to this crate).
        /// Backends resolve it eagerly at install time or lazily on first
        /// call, so hot call paths dispatch by index instead of hashing the
        /// qualified name on every call.
        registry_index: Cell<Option<usize>>,
    },

    /// CPS-style lambda: a closure of a lambda node, for the CPS evaluator.
    /// Everything but its environment is the node's shape, shared by every
    /// closure of that lambda (#989), so making one copies nothing out of
    /// the node; stage 4f.5 puts the pair in a host-payload slab in place of
    /// this `Rc<Procedure>`.
    CpsLambda {
        /// Parameters, continuation name, body and binding scopes, shared.
        shape: Rc<LambdaShape>,
        /// Captured environment for closures.
        env: Rc<Environment>,
    },
}
