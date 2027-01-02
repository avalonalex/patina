//! 5-pass compiler pipeline: `CoreExpr → CodeObject`.
//!
//! Each pass is a pure stateless transformation. Passes are run sequentially;
//! each feeds its output into the next.
//!
//! ```text
//! CoreExpr
//!   → Pass1Analysis  (NodeId assignment + free-var analysis + mutation detection)
//!   → Pass2Closure   (closure conversion: explicit capture lists, Box/Unbox)
//!   → Pass3Tail      (tail-position annotation)
//!   → Pass4Registers (linear-scan register allocation)
//!   → Pass5Codegen   (code generation → CodeObject)
//! ```
//!
//! See VM_COMPILER.md for the full specification.

pub(crate) mod alpha_rename;
mod body_defines;
pub(crate) mod liveness;
pub mod pass1_analysis;
pub mod pass2_closure;
pub mod pass3_tail;
pub mod pass4_registers;
pub mod pass5_codegen;
pub mod primitive_calls;

pub(crate) use body_defines::for_each_define;

use crate::error::CompileError;
use crate::types::CodeObject;
use patina_core::core_expr::{CoreExpr, Symbol};
use patina_core::environment::Environment;
use patina_core::heap::SharedHeap;
use patina_core::{BindingLink, Link, LinkKind, NamespaceView};
use patina_core::{Lit, LiteralPool};
use patina_primitives::PrimitiveRegistry;
use std::rc::Rc;

/// A linked operand as the passes carry it from pass 2 on (#837): the
/// record the desugarer linked, and whether relinking linked it
/// ([`LinkKind::Relinked`]) rather than early binding. Pass 2 reads both out
/// of the compilation's literal pool, which roots the record until the
/// unit's link table does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LinkedOperand {
    /// The record the operand reads and writes.
    pub link: BindingLink,
    /// Whether relinking linked it: such an operand takes no fast path,
    /// whatever its record's cell holds (`resolve_primitive_calls`).
    pub relinked: bool,
}

impl LinkedOperand {
    /// The operand the pooled `link` stands for: its record, read out of
    /// `literals`, and its kind.
    pub fn of(literals: &LiteralPool, link: Link) -> Self {
        LinkedOperand {
            link: literals.link(link),
            relinked: link.kind() == LinkKind::Relinked,
        }
    }
}

/// What identifies a global operand within one compilation (#837): its
/// spelling, or for an operand the desugarer linked, its record and what
/// linked it. A linked `car` and the unit's own `car` never share an entry,
/// in pass 5's link table or in `primitive_calls`' map: sharing one would
/// give one site the other's binding once the program defines `car`. Nor do
/// an early-bound and a relinked operand over one record: the first keeps
/// its fast paths and the second takes none, so one entry of the map could
/// not answer for both. Their two entries of the link table are pinned to
/// the same record.
///
/// A `Record` or `Relinked` key is the record's identity less a check
/// build's stamp (`BindingLink::key`), sound because the compilation's
/// literal pool roots every linked record for the maps' whole life.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum OperandKey {
    /// An operand looked up by its spelling.
    Name(Symbol),
    /// An operand early binding linked to a binding record.
    Record(u64),
    /// An operand relinking linked to a binding record.
    Relinked(u64),
}

impl OperandKey {
    /// The key of the operand spelled `name`, linked as `link` says if set.
    pub fn of(name: &Symbol, link: Option<LinkedOperand>) -> Self {
        match link {
            Some(operand) if operand.relinked => OperandKey::Relinked(operand.link.key()),
            Some(operand) => OperandKey::Record(operand.link.key()),
            None => OperandKey::Name(Rc::clone(name)),
        }
    }
}

/// The global environment + registry a compilation unit resolves primitive
/// callees against. `None` disables `CallPrimitive` emission entirely.
type PrimitiveResolver<'a> = Option<(&'a SharedHeap, &'a Rc<Environment>, &'a PrimitiveRegistry)>;

/// The constructor resolver [`patina_frontend::lower_quasiquotes`] needs, over
/// this backend's registry.
///
/// Built the way `VmState::install_primitives` builds every primitive,
/// registry index included, so a call through it dispatches by index like a
/// call through the global of the same name would. It differs from that
/// global in one way only: nothing the program imports or defines can
/// redirect it — which is the whole reason the lowering references these as
/// values rather than by name (Larceny triage family 34).
/// The quasiquote constructors, each the heap's one shared primitive of its
/// name (5c.5, #1055), added to `literals`, by which the lowered form names
/// it (#705): a program can compile forms with a quasiquote without end, and
/// a primitive is immortal.
fn registry_constructors<'a>(
    heap: &'a SharedHeap,
    registry: &'a PrimitiveRegistry,
    literals: &'a LiteralPool,
) -> impl Fn(&str) -> Option<Lit> + 'a {
    move |name| {
        let qualified_name = format!("scheme.base/{name}");
        let index = registry.resolve_index(&qualified_name)?;
        let prim = registry.get_by_index(index)?;
        let word = heap.borrow().shared_primitive(
            prim.name,
            prim.arity.clone(),
            &qualified_name,
            Some(index),
        );
        // SAFETY: a primitive of this heap, which no collection frees.
        Some(unsafe { literals.add_word(word) })
    }
}

fn compile_pipeline(
    expr: &CoreExpr,
    literals: &LiteralPool,
    resolver: PrimitiveResolver<'_>,
) -> Result<(CodeObject, Vec<CodeObject>), CompileError> {
    patina_ir::validate_executable(expr).map_err(CompileError::Internal)?;
    let alpha_rename::Renamed {
        expr: renamed,
        introduced_globals,
    } = alpha_rename::alpha_rename(expr, resolver.map(|(_, env, _)| env));

    let analysis = pass1_analysis::Pass1Analysis::run(&renamed);
    let closed = pass2_closure::Pass2Closure::run(&renamed, &analysis, literals);
    let tailed = pass3_tail::Pass3Tail::run(&closed);
    let allocated = pass4_registers::Pass4Registers::run(&tailed)?;
    let prim_calls = resolver
        .map(|(heap, env, registry)| {
            primitive_calls::resolve_primitive_calls(&allocated, heap, env, registry)
        })
        .unwrap_or_default();
    let code = pass5_codegen::Pass5Codegen::run(&allocated, prim_calls)?;

    // Install last, so the passes above stay a pure function of their input
    // and a compile that fails leaves the environment untouched. See
    // `Renamed::introduced_globals` for the identities later forms resolve.
    //
    // Without an environment there is nothing to install into; that path
    // (`compile`) compiles hand-built `CoreExpr` trees, which have no macro
    // expansion and so no such definitions.
    match resolver {
        Some((_, env, _)) => {
            // The environment compiled against holds these identities: a
            // root namespace, or a host namespace, whose parent is the global
            // one (#620, #835). Lexical definitions are resolved within the
            // form being compiled, and never reach here.
            let view = NamespaceView::of(env);
            for (name, renamed) in introduced_globals {
                view.define_introduced_global(name, renamed.scopes, renamed.name);
            }
            // The unit's primitive calls and introduced names were resolved
            // in `env`, so it is linked there, which a debug build checks at
            // `load_unit`'s link (#836). An id: the table holds no namespace
            // until it is linked.
            code.0.links.set_compiled_in(env.env_id());
        }
        None => debug_assert!(
            introduced_globals.is_empty(),
            "compile() has no environment to record introduced globals in, and its \
             hand-built CoreExpr trees are not macro-expanded — a tree that \
             introduced globals came from somewhere that needs compile_with_qq_resolving"
        ),
    }
    Ok(code)
}

/// Record `introduced`, the top-level definitions that macros introduced in a
/// library, before its first form is compiled, if all its forms were read by
/// then: a form can name one that a later form defines, which
/// [`compile_pipeline`] records as well.
pub(crate) fn expect_introduced(
    env: &Rc<Environment>,
    introduced: Vec<(patina_core::core_expr::Symbol, patina_core::ScopeSet)>,
) {
    for (name, scopes) in introduced {
        let renamed = alpha_rename::scoped_global_name(&name, &scopes);
        NamespaceView::of(env).define_introduced_global(name, scopes, renamed);
    }
}

/// Compile a `CoreExpr` into a `CodeObject` (plus any nested `CodeObject`s).
///
/// Returns `(top_level_code, nested_codes)`. The caller should load them
/// together with `VmState::load_unit` before executing. No environment is
/// available, so primitive calls stay on the generic `Call` path.
/// Compile `expr`, whose literals are `literals`' entries.
pub fn compile(
    expr: &CoreExpr,
    literals: &LiteralPool,
) -> Result<(CodeObject, Vec<CodeObject>), CompileError> {
    compile_pipeline(expr, literals, None)
}

/// Compile with quasiquote lowering *and* compile-time primitive resolution:
/// `Quasiquote` nodes are first lowered into equivalent `App` calls of the
/// registry's `list`, `append` and `list->vector` (allocated on `heap`), then
/// callees that resolve to registry primitives in `env` emit `CallPrimitive`
/// (see `primitive_calls`). This is the entry the VM backend uses.
/// Compile `expr`, whose literals are `literals`' entries, with its
/// quasiquotes lowered over `registry`'s constructors and its primitive calls
/// resolved in `env`. The words of the literals reach the code's constants,
/// which nothing traces until the code is loaded: the caller keeps the pool
/// and hands it to `load_unit` with the code, which drops it once the code
/// store holds it, before the code runs (#869). Code compiled and never
/// loaded keeps its pool as long as anything reads its constants.
pub fn compile_with_qq_resolving(
    expr: &CoreExpr,
    literals: &LiteralPool,
    heap: &SharedHeap,
    env: &Rc<Environment>,
    registry: &PrimitiveRegistry,
) -> Result<(CodeObject, Vec<CodeObject>), CompileError> {
    let expanded =
        patina_frontend::lower_quasiquotes(expr, &registry_constructors(heap, registry, literals))
            .map_err(|e| CompileError::Internal(e.0))?;
    compile_pipeline(&expanded, literals, Some((heap, env, registry)))
}

/// A pool for a test's hand-built tree, whose literals are all immediates:
/// none needs an entry (#705), so the pool's heap can go at once.
#[cfg(test)]
pub(crate) fn no_literals() -> LiteralPool {
    LiteralPool::new(&patina_core::new_shared_heap().borrow())
}

/// A link to the record `ns`'s walk finds for `name`, pooled in `literals`,
/// built by hand as the desugarer will build one (#837): through
/// `Cx::early_link` beneath a context, then the pool.
#[cfg(test)]
pub(crate) fn link_to(
    heap: &SharedHeap,
    ns: &Environment,
    name: &str,
    literals: &LiteralPool,
) -> patina_core::Link {
    patina_core::NoGcScope::with_cx(heap, |cx| {
        let (_, linkable) = cx
            .early_link(NamespaceView::of(ns), name)
            .unwrap_or_else(|| panic!("{name} names a record"));
        literals.add_link(linkable)
    })
}

/// [`link_to`] for a relinked reference (#837's second PR): the record
/// `Cx::relink_link` answers for `name` by name in `ns`, pooled in
/// `literals`, of [`LinkKind::Relinked`].
#[cfg(test)]
pub(crate) fn relink_to(
    heap: &SharedHeap,
    ns: &Environment,
    name: &str,
    literals: &LiteralPool,
) -> patina_core::Link {
    patina_core::NoGcScope::with_cx(heap, |cx| {
        let linkable = cx
            .relink_link(
                NamespaceView::of(ns),
                name,
                patina_core::RelinkTarget::ByName,
            )
            .unwrap_or_else(|| panic!("{name} names a record"));
        literals.add_link(linkable)
    })
}

/// Each pass grows its stack with the depth of the code, and each tree a pass
/// builds drops a level at a time on a stack that grows (#617).
#[cfg(test)]
mod depth_tests {
    use super::*;
    use patina_core::core_expr::CoreExprKind;
    use patina_core::tagged_value::TaggedValue;

    #[test]
    fn code_deeper_than_the_stack_compiles() {
        std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(|| {
                let literal = |n| {
                    Rc::new(CoreExpr::new(CoreExprKind::Literal(Lit::immediate(
                        TaggedValue::fixnum(n),
                    ))))
                };
                let mut nested = CoreExpr::new(CoreExprKind::Literal(Lit::immediate(
                    TaggedValue::fixnum(1),
                )));
                for _ in 0..10_000 {
                    nested = CoreExpr::new(CoreExprKind::If {
                        test: Rc::new(CoreExpr::new(CoreExprKind::Literal(Lit::immediate(
                            TaggedValue::TRUE,
                        )))),
                        then: Rc::new(nested),
                        else_: literal(0),
                    });
                }
                compile(&nested, &no_literals()).expect("compiles");
            })
            .expect("spawn")
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    }
}

/// The lowering itself lives in `patina_frontend`, which cannot name
/// `PrimitiveRegistry` — `patina-primitives` depends on it. These exercise it
/// through this backend's resolver, which is the only place both are in scope.
#[cfg(test)]
mod quasiquote_lowering_tests {
    use super::*;
    use patina_core::core_expr::{CoreExpr, CoreExprKind};
    use patina_core::procedure::Procedure;
    use patina_core::tagged_value::TaggedValue;
    use patina_core::{QuasiConstructor, QuasiTemplate};
    use patina_frontend::lower_quasiquotes;

    fn make_heap() -> SharedHeap {
        patina_core::new_shared_heap()
    }

    fn make_registry() -> PrimitiveRegistry {
        let mut registry = PrimitiveRegistry::new();
        patina_primitives::register_all(&mut registry);
        registry
    }

    /// Lower `template`, whose literals are `literals`' entries, through the
    /// backend's constructors.
    fn lower(heap: &SharedHeap, literals: &LiteralPool, template: QuasiTemplate) -> CoreExpr {
        let expr = CoreExpr::new(CoreExprKind::Quasiquote(template));
        lower_quasiquotes(
            &expr,
            &registry_constructors(heap, &make_registry(), literals),
        )
        .expect("the constructors resolve")
    }

    /// The symbol `name`, as a literal of `literals`.
    fn symbol(heap: &SharedHeap, literals: &LiteralPool, name: &str) -> Lit {
        let symbol = heap.borrow().intern_symbol(name);
        // SAFETY: interned just now, and nothing has collected.
        unsafe { literals.add_word(symbol) }
    }

    #[test]
    fn lower_self_evaluating() {
        let heap = make_heap();
        let literals = LiteralPool::new(&heap.borrow());
        let datum = QuasiTemplate::Datum(Lit::immediate(TaggedValue::fixnum(42)));
        let lowered = lower(&heap, &literals, datum);

        match &lowered.kind {
            CoreExprKind::Quote(v) => assert_eq!(literals.word(*v).as_fixnum(), Some(42)),
            other => panic!("expected Quote, got {:?}", other),
        }
    }

    #[test]
    fn lower_symbol() {
        let heap = make_heap();
        let literals = LiteralPool::new(&heap.borrow());
        let sym = symbol(&heap, &literals, "foo");
        let lowered = lower(&heap, &literals, QuasiTemplate::Datum(sym));

        match &lowered.kind {
            CoreExprKind::Quote(v) => assert!(heap.borrow().is_symbol(literals.word(*v))),
            other => panic!("expected Quote, got {:?}", other),
        }
    }

    #[test]
    fn lower_list_no_unquotes() {
        let heap = make_heap();
        let literals = LiteralPool::new(&heap.borrow());
        let parts = ["a", "b", "c"]
            .iter()
            .map(|name| QuasiTemplate::Datum(symbol(&heap, &literals, name)))
            .collect();
        let lowered = lower(
            &heap,
            &literals,
            QuasiTemplate::Build(QuasiConstructor::List, parts),
        );

        // Should become (<list primitive> 'a 'b 'c) — the primitive itself,
        // not a reference to whatever `list` names where the template sits.
        match &lowered.kind {
            CoreExprKind::App { func, args } => {
                assert_eq!(args.len(), 3);
                match &func.kind {
                    CoreExprKind::Literal(v) => {
                        let proc = heap
                            .borrow()
                            .get_procedure(literals.word(*v))
                            .expect("a procedure");
                        let Procedure::Primitive { qualified_name, .. } = proc.as_ref();
                        assert_eq!(&**qualified_name, "scheme.base/list")
                    }
                    other => panic!("expected Literal(<list primitive>), got {:?}", other),
                }
            }
            other => panic!("expected App, got {:?}", other),
        }
    }
}
