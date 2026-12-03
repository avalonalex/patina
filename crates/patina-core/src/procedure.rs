use std::cell::Cell;
use std::rc::Rc;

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

/// A primitive procedure's heap payload.
///
/// **The raw layer** (#831): outside the embedding API's promise
/// (`docs/README.md`, "Changing the embedding API"), though
/// `patina-interpreter` re-exports it. No promised signature names it. Since
/// #990 it holds only primitives: a tree-walker closure is
/// `HeapObjectData::Closure`, a host payload holding its lambda's shared
/// shape (#989) and its environment, read through `Heap::closure_parts`.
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
}
