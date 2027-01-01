//! Sentinel tests for patina-core's trace code (#623): one per traced
//! structure, each built by a struct literal, with a fresh value in every
//! field that can hold one and the structure as the only root. See
//! `heap/sentinels.rs` for what a test asserts and why.
//!
//! `Environment`'s and `Library`'s tests live beside their private fields, in
//! `environment.rs` and `library.rs`; the backends' records are tested on
//! their own backend.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::binders::Address;
use super::block_syntax::SyntaxData;
use super::documents::SourceId;
use super::gc::{DynSlotVisitor, MajorGc, RootPass, RootProvider};
use super::layouts::CoreModel;
use super::sentinels::Sentinels;
use super::syntax_sets::SetId;
use super::trace::Trace;
use super::{Heap, PromiseState, SharedHeap, new_shared_heap};
use crate::compiled_macro::{CompiledMacro, CompiledRule, LiteralId, Pattern, Template};
use crate::cont_value::{ContEnv, ContValue, PromptFrame, SharedCont};
use crate::continuation::{CpsContinuation, DynamicWindRecord};
use crate::cps_expr::{CpsExpr, CpsExprKind, CpsParam, CpsPrimitive, LambdaShape};
use crate::environment::Environment;
use crate::handler_chain::HandlerChain;
use crate::link_table::LinkTable;
use crate::scope::{Scope, ScopeId, ScopeSet};
use crate::tagged_value::TaggedValue;

/// A root provider that runs one closure: the structure under test.
struct Only<F>(F);

// SAFETY: test-only. It reports what its closure reports, which each test
// writes to report the values it roots: the tests of this module, and those
// that call `collect_only` from other modules (binding_record, environment,
// handles, library, link_table, placeholder_store), or `collect_from`, whose
// closure pins every value it is given (binding_record, cont_value,
// placeholder_store, and the heap's account, host payloads and scope sets).
// It lends the visitor to the closure only, which keeps nothing of it.
unsafe impl<F: Fn(&mut DynSlotVisitor<'_>)> RootProvider<CoreModel> for Only<F> {
    fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
        (self.0)(visitor)
    }
}

/// Collect `heap` with `trace` as the only root.
pub(crate) fn collect_only(heap: &mut Heap, trace: impl Fn(&mut DynSlotVisitor<'_>)) {
    MajorGc::new().collect(heap, &[&Only(trace)]);
}

/// Collect with these values as the only roots.
pub(crate) fn collect_from(heap: &mut Heap, roots: &[TaggedValue]) {
    collect_only(heap, |visitor| {
        for &value in roots {
            visitor.pinned(value.to_word());
        }
    });
}

/// An environment on `heap` whose one binding holds `value`.
pub(crate) fn env_holding(heap: &SharedHeap, value: TaggedValue) -> Rc<Environment> {
    let env = Rc::new(Environment::with_heap(heap));
    env.define(heap, "held", value);
    env
}

/// [`env_holding`] for a test that has the heap whole, `held`:
/// the namespace takes its account from it rather than borrowing it again,
/// and its binding is defined through the namespace step's core.
fn env_holding_on(held: &mut Heap, value: TaggedValue) -> Rc<Environment> {
    let env = Rc::new(Environment::namespace(held));
    env.define_in(held, "held", value);
    env
}

/// A macro object, every edge: each literal of the vector its patterns and
/// templates name by index (#718), and through its host payload (#1026)
/// its body's `definition_env` (#38), each of two `foreign_expansions`
/// environments (#462), and a carried relink's record (#837), in no slot
/// and reachable only through the object: a record over a free cell that
/// holds the sentinel.
#[test]
fn compiled_macro_fields() {
    let shared = new_shared_heap();
    let mut heap = shared.borrow_mut();
    let mut s = Sentinels::new(&heap);
    let h = &mut *heap;
    let literals = vec![
        s.pair(h, "Macro.literals[0]: a pattern's"),
        s.vector(h, "Macro.literals[1]: a template's"),
        s.string(h, "Macro.literals[2]: rule 2's pattern's"),
        s.object(h, "Macro.literals[3]: rule 2's template's"),
    ];
    let definition_value = s.pair(h, "MacroPayload.body: CompiledMacro.definition_env");
    let foreign_first = s.vector(h, "MacroPayload.body: CompiledMacro.foreign_expansions[0]");
    let foreign_second = s.string(h, "MacroPayload.body: CompiledMacro.foreign_expansions[1]");
    let carried = s.pair(h, "MacroPayload.relinks[0].link: a carried relink's");
    let relinks = vec![carried_relink(h, carried)];
    drop(heap);

    let rule = |pattern, template| CompiledRule {
        pattern,
        template,
        num_pvars: 0,
        max_level: 0,
        pvar_names: HashMap::new(),
    };
    let compiled = CompiledMacro {
        written_by: None,
        name: Rc::from("m"),
        rules: vec![
            rule(
                Pattern::List(vec![Pattern::Literal(LiteralId::new(0))]),
                Template::List(vec![Template::Literal(LiteralId::new(1))]),
            ),
            rule(
                Pattern::Literal(LiteralId::new(2)),
                Template::Literal(LiteralId::new(3)),
            ),
        ],
        max_pvars: 0,
        definition_scopes: ScopeSet::new(),
        template_symbols: HashSet::new(),
        inherited_identifiers: HashMap::new(),
        definition_env: Some(env_holding(&shared, definition_value)),
        foreign_expansions: vec![
            (ScopeId(1), env_holding(&shared, foreign_first)),
            (ScopeId(2), env_holding(&shared, foreign_second)),
        ],
    };

    let mut heap = shared.borrow_mut();
    let root = heap.alloc_macro_with_relinks(Rc::new(compiled), literals, relinks);
    collect_from(&mut heap, &[root]);
    s.assert_survived(&heap);
}

/// A carried relink over a fresh record over a fresh free cell that holds
/// `value`: three pairs' worth of edge, none in any slot.
fn carried_relink(h: &mut Heap, value: TaggedValue) -> crate::binding_record::CarriedRelink {
    use crate::binding_record::{BindingCell, BindingLink, CarriedRelink, Record};
    let cell = BindingCell::free(h, value);
    let record = Record::new(h, cell);
    CarriedRelink::new(
        Rc::from("secret.1"),
        ScopeId(7),
        Rc::from("secret"),
        BindingLink::new(record),
    )
}

/// A macro's carried relinks live exactly as long as the macro (#837):
/// while it is rooted, the record, its cell and the value the cell holds
/// are kept, and the object reads them back; once it is unreachable, the
/// same sweep frees all three with it. So the edge cannot keep a replaced
/// library's binding past the last macro that carries it. A macro made by
/// `alloc_macro` carries none.
#[test]
fn a_macros_relinks_die_with_the_macro() {
    let shared = new_shared_heap();
    let mut heap = shared.borrow_mut();
    let h = &mut *heap;
    let compiled = || {
        Rc::new(CompiledMacro {
            written_by: None,
            name: Rc::from("m"),
            rules: vec![],
            max_pvars: 0,
            definition_scopes: ScopeSet::new(),
            template_symbols: HashSet::new(),
            inherited_identifiers: HashMap::new(),
            definition_env: None,
            foreign_expansions: vec![],
        })
    };
    let held = h.alloc_pair(TaggedValue::fixnum(7), TaggedValue::NULL);
    let relink = carried_relink(h, held);
    let link = relink.link();
    let root = h.alloc_macro_with_relinks(compiled(), vec![], vec![relink]);
    let plain = h.alloc_macro(compiled(), vec![]);
    assert!(h.macro_relinks(plain).is_empty());
    assert!(h.macro_relinks(held).is_empty(), "no macro, no relinks");

    let collect = |h: &mut Heap, roots: &[TaggedValue]| {
        MajorGc::new()
            .collect(
                h,
                &[&Only(|visitor: &mut DynSlotVisitor<'_>| {
                    for &value in roots {
                        visitor.pinned(value.to_word());
                    }
                })],
            )
            .last_swept
    };
    let swept = collect(h, &[root]);
    assert_eq!(swept, 1, "the macro is rooted: only the plain one is swept");
    let carried = h.macro_relinks(root);
    assert_eq!(carried.len(), 1);
    assert_eq!(carried[0].link(), link);
    assert_eq!(&**carried[0].spelling(), "secret.1");
    assert_eq!(link.value(h), Some(held));

    let swept = collect(h, &[]);
    assert_eq!(
        swept, 4,
        "the macro was swept, and its relink's record, cell and value with it"
    );
}

/// The same edge through a context (#837), which is how a safe crate
/// stores and reads a macro's relinks: `Cx::relink_link` finds two records,
/// a snapshot of a frame's keyword and a library's slot; they cross the
/// brand into the object as `Carried` (`Cx::alloc_macro_with_relinks`),
/// and, once the frame, the program and the library are dropped and two
/// collections have run with the macro as the only root, come back branded
/// by a second context (`Cx::macro_relinks`) with the spellings and the
/// guard they were stored with, in order, of kind `Relinked`, each reading
/// what its record held, and the object's literal beside them. One pooled
/// from there is a relinked link that
/// `Cx::linkable` reads back at the same location. A macro that carries
/// none, and a value that is no macro, answer none. The macro's arm in
/// `trace_host` deleted, or `CarriedRelink::link` skipped, and the first read is of a freed
/// record, which a check build refuses.
#[test]
fn a_macros_relinks_cross_a_context_and_a_collection() {
    use crate::binding_record::Carried;
    use crate::environment::RelinkTarget;
    use crate::literal_pool::{LinkKind, LiteralPool};
    use crate::namespace_view::NamespaceView;
    use crate::{NoGcScope, Value};

    let compiled = |name: &str| {
        Rc::new(CompiledMacro {
            written_by: None,
            name: Rc::from(name),
            rules: vec![],
            max_pvars: 0,
            definition_scopes: ScopeSet::new(),
            template_symbols: HashSet::new(),
            inherited_identifiers: HashMap::new(),
            definition_env: None,
            foreign_expansions: vec![],
        })
    };
    let shared = new_shared_heap();
    let program = Rc::new(Environment::with_heap(&shared));
    let frame = Rc::new(Environment::child_frame(Rc::clone(&program)));
    let keyword = shared.borrow_mut().alloc_macro(compiled("kw"), vec![]);
    frame.define(&shared, "kw", keyword);
    let library = Rc::new(Environment::with_heap(&shared));
    library.define(&shared, "secret", TaggedValue::fixnum(42));

    let (carrying, plain) = NoGcScope::with_cx(&shared, |cx| {
        let snapshot = cx
            .relink_link(NamespaceView::of(&frame), "kw", RelinkTarget::ByName)
            .expect("a frame's keyword is linked by a snapshot");
        let slot = cx
            .relink_link(NamespaceView::of(&library), "secret", RelinkTarget::ByName)
            .expect("the library's slot");
        let relinks = vec![
            Carried {
                spelling: Rc::from("kw.1"),
                guard: ScopeId(7),
                written: Rc::from("kw"),
                link: snapshot,
            },
            Carried {
                spelling: Rc::from("secret.2"),
                guard: ScopeId(8),
                written: Rc::from("secret"),
                link: slot,
            },
        ];
        let carrying = cx.alloc_macro_with_relinks(compiled("g"), vec![Value::fixnum(5)], relinks);
        let plain = cx.alloc_macro_with_relinks(compiled("p"), vec![], vec![]);
        (carrying.tagged(), plain.tagged())
    });
    // The macro is now the only holder of the snapshot and of the
    // library's record.
    drop(frame);
    drop(program);
    drop(library);
    collect_from(&mut shared.borrow_mut(), &[carrying, plain]);
    collect_from(&mut shared.borrow_mut(), &[carrying, plain]);

    let pool = LiteralPool::new(&shared.borrow());
    NoGcScope::cross(&shared, [carrying, plain], |cx, [carrying, plain]| {
        let back = cx.macro_relinks(carrying);
        let keys: Vec<(&str, ScopeId, &str)> = back
            .iter()
            .map(|carried| (&*carried.spelling, carried.guard, &*carried.written))
            .collect();
        assert_eq!(
            keys,
            [
                ("kw.1", ScopeId(7), "kw"),
                ("secret.2", ScopeId(8), "secret")
            ],
            "each key as it was stored, in order"
        );
        assert!(
            (back.iter()).all(|carried| carried.link.kind() == LinkKind::Relinked),
            "a carried relink comes back relinked"
        );
        let held: Value<'_> = cx.linked_value(back[0].link).expect("the snapshot's cell");
        assert_eq!(held.tagged(), keyword);
        assert!(cx.get_macro(held).is_some(), "the keyword is live");
        assert_eq!(
            cx.linked_value(back[1].link).map(|v| v.tagged()),
            Some(TaggedValue::fixnum(42))
        );

        let link = pool.add_link(back[1].link);
        assert_eq!(link.kind(), LinkKind::Relinked);
        let again = cx.linkable(&pool, link);
        assert_eq!(again.link(), back[1].link.link());
        assert_eq!(cx.linked_location(again), cx.linked_location(back[1].link));

        assert_eq!(
            cx.macro_literal(carrying, crate::LiteralId::new(0))
                .map(|v| v.tagged()),
            Some(TaggedValue::fixnum(5)),
            "its literals are stored beside its relinks"
        );
        assert!(cx.macro_relinks(plain).is_empty(), "a macro with none");
        assert!(cx.macro_relinks(held).is_empty(), "nor the keyword's");
        let fixnum = cx.linked_value(back[1].link).unwrap();
        assert!(cx.macro_relinks(fixnum).is_empty(), "no macro, no relinks");
    });
}

/// Tracing `foreign_expansions` keeps an environment no longer than its
/// macro: once the macro is unreachable, the collection queues its host
/// payload and the drain drops it, and with it the environment's last `Rc`
/// (#1026), where the sweep that freed the slot dropped it before. So the
/// edge cannot keep a replaced library's environment alive past the last
/// macro it generated (#614).
#[test]
fn a_foreign_expansion_environment_dies_with_its_macro() {
    let shared = new_shared_heap();
    let held = shared
        .borrow_mut()
        .alloc_pair(TaggedValue::fixnum(0), TaggedValue::NULL);
    let foreign = env_holding(&shared, held);
    let weak = Rc::downgrade(&foreign);
    let compiled = CompiledMacro {
        written_by: None,
        name: Rc::from("m"),
        rules: vec![],
        max_pvars: 0,
        definition_scopes: ScopeSet::new(),
        template_symbols: HashSet::new(),
        inherited_identifiers: HashMap::new(),
        definition_env: None,
        foreign_expansions: vec![(ScopeId(1), foreign)],
    };

    let mut heap = shared.borrow_mut();
    let root = heap.alloc_macro(Rc::new(compiled), vec![]);
    collect_from(&mut heap, &[root]);
    assert!(
        weak.upgrade().is_some(),
        "the macro is rooted, so its foreign expansion environment lives"
    );
    collect_from(&mut heap, &[]);
    assert!(
        weak.upgrade().is_some(),
        "the macro was swept, but its payload waits for the drain"
    );
    heap.finalize_queued();
    assert!(
        weak.upgrade().is_none(),
        "the drain dropped the macro's payload, and its foreign expansion environment is still alive"
    );
}

/// Every walk of `CpsExpr::for_each_literal`, each with a literal of its
/// own: a lambda's body, both parts of a `LetVal` and of a `LetCont`, the
/// operator and an argument of an `App` and of an `Apply`, a `Continue`'s
/// value, the three parts of an `If`, both parts of a `Set` and of a
/// `Define`, and a `PrimOp`'s arguments, all under a `Halt`. The other tests
/// put a bare literal in each expression field; this one roots the tree
/// through `walks::expr_literals`, the collector's one entry to the walk, for
/// procedures, continuations, continuation values and the tree-walker's
/// steps alike.
#[test]
fn expression_literals_under_every_node() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let h = &mut heap;
    let lambda_body = s.pair(h, "LambdaShape.body (through its node)");
    let let_value = s.vector(h, "CpsExprKind::LetVal.value");
    let let_body = s.string(h, "CpsExprKind::LetVal.body");
    let cont_body = s.object(h, "CpsExprKind::LetCont.cont_body");
    let let_cont_body = s.pair(h, "CpsExprKind::LetCont.body");
    let app_func = s.vector(h, "CpsExprKind::App.func");
    let app_arg = s.string(h, "CpsExprKind::App.args");
    let apply_func = s.object(h, "CpsExprKind::Apply.func");
    let apply_arg = s.pair(h, "CpsExprKind::Apply.args");
    let continue_value = s.vector(h, "CpsExprKind::Continue.value");
    let test = s.string(h, "CpsExprKind::If.test");
    let consequent = s.object(h, "CpsExprKind::If.consequent");
    let alternate = s.pair(h, "CpsExprKind::If.alternate");
    let set_value = s.vector(h, "CpsExprKind::Set.value");
    let set_cont = s.string(h, "CpsExprKind::Set.cont");
    let linked_set_value = s.pair(h, "CpsExprKind::LinkedSet.value");
    let linked_set_cont = s.object(h, "CpsExprKind::LinkedSet.cont");
    let define_value = s.object(h, "CpsExprKind::Define.value");
    let define_cont = s.pair(h, "CpsExprKind::Define.cont");
    let primop_arg = s.vector(h, "CpsExprKind::PrimOp.args");
    // A linked node's record, which `expression_links_under_var_and_set`
    // holds to its trace; here it is only what the variants carry.
    let link = {
        let cell = crate::binding_record::BindingCell::free(h, TaggedValue::fixnum(0));
        crate::binding_record::BindingLink::new(crate::binding_record::Record::new(h, cell))
    };

    let node = CpsExpr::new;
    let literal = |value| CpsExpr::new(CpsExprKind::Literal(value));
    let shared = |value| Rc::new(literal(value));
    let name = || -> Rc<str> { Rc::from("x") };
    // A leaf first in each argument list, so a walk that stopped after the
    // first argument would miss the literal.
    let var = || node(CpsExprKind::var(name(), ScopeSet::new()));
    let every_node = vec![
        var(),
        node(CpsExprKind::LinkedVar(Rc::new(
            crate::cps_expr::LinkedRef {
                name: name(),
                scopes: ScopeSet::from_iter([ScopeId(1)]),
                link,
            },
        ))),
        literal(primop_arg),
        node(CpsExprKind::ContRef(name())),
        node(CpsExprKind::Lambda(Rc::new(LambdaShape {
            params: vec![CpsParam::simple("x")],
            variadic: None,
            cont_param: name(),
            body: shared(lambda_body),
            binding_scopes: Rc::new(ScopeSet::new()),
            charge: Default::default(),
        }))),
        node(CpsExprKind::LetVal {
            name: name(),
            value: shared(let_value),
            body: shared(let_body),
        }),
        node(CpsExprKind::LetCont {
            name: name(),
            param: Some(name()),
            cont_body: shared(cont_body),
            body: shared(let_cont_body),
        }),
        node(CpsExprKind::App {
            func: shared(app_func),
            args: vec![var(), literal(app_arg)],
            cont: name(),
        }),
        node(CpsExprKind::Apply {
            func: shared(apply_func),
            args: vec![var(), literal(apply_arg)],
            cont: name(),
        }),
        node(CpsExprKind::Continue {
            cont: name(),
            value: shared(continue_value),
        }),
        node(CpsExprKind::If {
            test: shared(test),
            consequent: shared(consequent),
            alternate: shared(alternate),
        }),
        node(CpsExprKind::Set {
            var: name(),
            scopes: ScopeSet::new(),
            value: shared(set_value),
            cont: shared(set_cont),
        }),
        node(CpsExprKind::LinkedSet(Rc::new(
            crate::cps_expr::LinkedAssign {
                var: name(),
                scopes: ScopeSet::from_iter([ScopeId(1)]),
                value: shared(linked_set_value),
                cont: shared(linked_set_cont),
                link,
            },
        ))),
        node(CpsExprKind::Define {
            name: name(),
            scopes: ScopeSet::new(),
            visible_by_name: true,
            value: shared(define_value),
            cont: shared(define_cont),
        }),
    ];
    let expr = node(CpsExprKind::Halt(Rc::new(node(CpsExprKind::PrimOp {
        op: CpsPrimitive::Cons,
        args: every_node,
        cont: name(),
    }))));

    collect_only(&mut heap, |visitor| {
        crate::heap::walks::expr_literals(visitor, &expr)
    });
    s.assert_survived(&heap);
}

/// A `LinkedVar`'s and a `LinkedSet`'s record (#837): each a record over
/// a free cell holding a fresh value, reachable only through the node's
/// `link`, and the nodes rooted through `walks::expr_literals`, as a closure's
/// body, a continuation's and the trampoline's step are. A collection keeps
/// each record, its cell and the value, so the tree-walker's read by record
/// never meets a swept pair.
#[test]
fn expression_links_under_var_and_set() {
    use crate::binding_record::{BindingCell, BindingLink, Record};

    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let h = &mut heap;
    let var_value = s.pair(h, "CpsExprKind::LinkedVar.link: its record's cell's value");
    let set_value = s.vector(h, "CpsExprKind::LinkedSet.link: its record's cell's value");
    let link_to = |value| {
        let cell = BindingCell::free(h, value);
        Some(BindingLink::new(Record::new(h, cell)))
    };
    let (var_link, set_link) = (link_to(var_value), link_to(set_value));
    let scopes = ScopeSet::from_iter([ScopeId(1)]);
    let unspecified = || Rc::new(CpsExpr::new(CpsExprKind::Literal(TaggedValue::UNSPECIFIED)));
    let set = CpsExpr::new(CpsExprKind::linked_set(
        Rc::from("x"),
        scopes.clone(),
        unspecified(),
        unspecified(),
        set_link,
    ));
    let var = CpsExpr::new(CpsExprKind::linked_var(Rc::from("x"), scopes, var_link));
    let expr = CpsExpr::new(CpsExprKind::App {
        func: Rc::new(set),
        args: vec![var],
        cont: Rc::from("k"),
    });

    collect_only(&mut heap, |visitor| {
        crate::heap::walks::expr_literals(visitor, &expr)
    });
    s.assert_survived(&heap);
}

/// A visitor that marks nothing reaches core's walks through its own walk
/// state (D1 (b), #1053): a structure holding an environment by `Rc` and,
/// the same one, by `Weak`, a continuation, a continuation environment and
/// code leaves the environment queued once though it was reported twice,
/// and the continuation and the continuation environment queued, none of
/// them walked: no value behind them is reported. Code's literal is reported
/// at once, as the walk of code runs for every visitor.
#[test]
fn a_visitors_walks_queue_into_its_own_state() {
    /// The values it is shown, and a walk state it never drains.
    #[derive(Default)]
    struct Recording {
        values: Vec<TaggedValue>,
        walks: super::TreeWalks,
    }
    // SAFETY: test-only. It stores into no slot, answers its own walk
    // state, and lends no heap.
    unsafe impl patina_gc::SlotVisitor<crate::CoreModel> for Recording {
        fn slot(&mut self, slot: &patina_gc::HeapSlot) {
            // SAFETY: the word the traced cell holds, one core made; the
            // test only compares it.
            self.values
                .push(unsafe { TaggedValue::from_word(slot.load()) });
        }
        fn pinned(&mut self, word: patina_gc::Word) {
            // SAFETY: a value's word, which its trace made with `to_word`;
            // the test only compares it.
            self.values.push(unsafe { TaggedValue::from_word(word) });
        }
        fn host(&mut self, _: super::HostId) {
            unreachable!("no heap object is traced here")
        }
        fn ephemeron(
            &mut self,
            _: patina_gc::Address,
            _: &patina_gc::HeapSlot,
            _: &patina_gc::HeapSlot,
        ) {
            unreachable!("no heap object is traced here")
        }
        fn walks(&mut self) -> &mut super::TreeWalks {
            &mut self.walks
        }
    }

    let shared = new_shared_heap();
    let env = env_holding(&shared, TaggedValue::fixnum(11));
    let k = continuation_holding(&shared, TaggedValue::fixnum(12));
    let cont_env = ContEnv::new().insert(
        Rc::from("k"),
        ContValue::CallWithValuesConsumer {
            consumer: TaggedValue::fixnum(13),
            original_cont: SharedCont::new(ContValue::Halt),
        },
    );
    let code = literal(TaggedValue::fixnum(14));
    let held = (
        Rc::clone(&env),
        Rc::clone(&env),
        (Rc::clone(&k), cont_env.clone(), code),
    );
    let mut recording = Recording::default();
    held.trace(&mut recording);
    assert_eq!(
        recording.values,
        [TaggedValue::fixnum(14)],
        "only code's literal"
    );
    let walks = &recording.walks;
    assert!(
        matches!(walks.queued_envs(), [queued] if Rc::ptr_eq(queued, &env)),
        "the environment, once"
    );
    assert!(matches!(walks.queued_continuations(), [queued] if Rc::ptr_eq(queued, &k)));
    assert!(
        matches!(walks.queued_cont_envs(), [queued] if queued.gc_identity() == cont_env.gc_identity())
    );
}

/// A charged frame reported three times by a root, as the parent of two
/// children reported apart, and through a specifier's payload, is walked
/// once (D1 (b), #1053): its binding survives, though only its first report
/// queued it, and its frame is counted once. A second walk in one marking
/// would clear the frame's stamp, as `Environment::count_at_mark` does for
/// a frame already counted, and the next collection would count it nothing:
/// so the account and the stamp are read after each of two collections.
#[test]
fn a_root_environment_reported_thrice_is_walked_once() {
    use crate::environment::{STAMP_CHARGED, STAMP_SHIFT};
    let shared = new_shared_heap();
    let global = Rc::new(Environment::with_heap(&shared));
    let mut heap = shared.borrow_mut();
    let mut s = Sentinels::new(&heap);
    let held = s.pair(&heap, "a root frame's binding");
    let frame = Environment::child_frame(Rc::clone(&global));
    frame.bind_scoped_definition("x", ScopeSet::singleton(ScopeId(3)), held);
    let frame = Rc::new(frame);
    let children = [
        Rc::new(Environment::child_frame(Rc::clone(&frame))),
        Rc::new(Environment::child_frame(Rc::clone(&frame))),
    ];
    let fb = frame.frame_bytes();
    let specifier = heap.alloc_environment_specifier(Rc::clone(&frame), false);
    assert_eq!(heap.frame_account(), (0, fb));
    for _ in 0..2 {
        collect_only(&mut heap, |visitor| {
            visitor.pinned(specifier.to_word());
            for _ in 0..3 {
                super::walks::env(visitor, &frame);
            }
            for child in &children {
                super::walks::env(visitor, child);
            }
        });
        s.assert_survived(&heap);
        assert_eq!(heap.frame_account(), (fb, 0), "counted once");
        assert_eq!(
            heap.bytes_allocated() - heap.bytes_freed(),
            heap.live_bytes() as u64,
            "allocated = reclaimed + L"
        );
        assert_eq!(
            frame.stamp(),
            heap.frame_epoch() << STAMP_SHIFT | STAMP_CHARGED,
            "re-stamped for the epoch the sweep began"
        );
    }
}

/// An expression whose one literal is `value`.
fn literal(value: TaggedValue) -> Rc<CpsExpr> {
    Rc::new(CpsExpr::new(CpsExprKind::Literal(value)))
}

/// A wind record of these thunks and this one handler, in a link of its own.
fn wind_holding(
    heap: &SharedHeap,
    before: TaggedValue,
    after: TaggedValue,
    handler: TaggedValue,
) -> DynamicWindRecord {
    DynamicWindRecord {
        id: 0,
        before,
        after,
        handlers: HandlerChain::EMPTY.install(&heap.borrow(), handler),
        prompts: 0,
    }
}

/// A continuation whose only value is the binding in its environment, for the
/// variants that hold one. `cps_continuation_fields` covers the rest.
fn continuation_holding(heap: &SharedHeap, value: TaggedValue) -> Rc<CpsContinuation> {
    Rc::new(CpsContinuation {
        body: Rc::new(CpsExpr::new(CpsExprKind::ContRef(Rc::from("k")))),
        param: Some(Rc::from("v")),
        env: env_holding(heap, value),
        boundary: None,
        trampoline: crate::Trampoline::new(crate::TrampolineKind::Form, None),
        crosses_callback: false,
        dynamic_winds: vec![],
        prompt_stack: vec![],
        exception_handlers: HandlerChain::EMPTY,
        captured_cont_env: ContEnv::new(),
        resume: None,
    })
}

/// `CpsContinuation`, every edge, with `resume` holding a value that
/// `captured_cont_env` does **not** also hold: every reify site stores the
/// two aliased, which is what hid `resume` untraced for 1.6 days (#47).
/// Rooted through a `Continuation` heap object.
#[test]
fn cps_continuation_fields() {
    let shared = new_shared_heap();
    let heap = shared.borrow_mut();
    let mut sentinels = Sentinels::new(&heap);
    let body = sentinels.pair(&heap, "CpsContinuation.body");
    let env = sentinels.vector(&heap, "CpsContinuation.env");
    let before = sentinels.pair(&heap, "CpsContinuation.dynamic_winds: WindRecord.before");
    let after = sentinels.string(&heap, "CpsContinuation.dynamic_winds: WindRecord.after");
    let wind_handler =
        sentinels.object(&heap, "CpsContinuation.dynamic_winds: WindRecord.handlers");
    let prompt_handler = sentinels.pair(&heap, "CpsContinuation.prompt_stack: PromptFrame.handler");
    let prompt_cont = sentinels.vector(&heap, "CpsContinuation.prompt_stack: PromptFrame.cont");
    let prompt_tag = sentinels.object(&heap, "CpsContinuation.prompt_stack: PromptFrame.tag");
    let prompt_exceptions =
        sentinels.string(&heap, "CpsContinuation.prompt_stack: PromptFrame.handlers");
    let handler = sentinels.string(&heap, "CpsContinuation.exception_handlers");
    let cont_env = sentinels.object(&heap, "CpsContinuation.captured_cont_env");
    let resume = sentinels.pair(&heap, "CpsContinuation.resume");
    let handlers = HandlerChain::EMPTY.install(&heap, handler);
    let prompt_handlers = HandlerChain::EMPTY.install(&heap, prompt_exceptions);
    drop(heap);

    let k = CpsContinuation {
        body: literal(body),
        param: Some(Rc::from("v")),
        env: env_holding(&shared, env),
        boundary: None,
        trampoline: crate::Trampoline::new(crate::TrampolineKind::Form, None),
        crosses_callback: false,
        dynamic_winds: vec![wind_holding(&shared, before, after, wind_handler)],
        prompt_stack: vec![PromptFrame {
            id: 0,
            tag: Some(prompt_tag),
            handler: prompt_handler,
            cont: ContValue::ForceCache {
                promise: prompt_cont,
                original_cont: SharedCont::new(ContValue::Halt),
            },
            wind_depth: 0,
            trampoline: crate::Trampoline::new(crate::TrampolineKind::Form, None),
            handlers: prompt_handlers,
        }],
        exception_handlers: handlers,
        captured_cont_env: ContEnv::new().insert(
            Rc::from("k"),
            ContValue::CallWithValuesConsumer {
                consumer: cont_env,
                original_cont: SharedCont::new(ContValue::Halt),
            },
        ),
        resume: Some(ContValue::DynamicWindAfterDone {
            result_value: resume,
            original_cont: SharedCont::new(ContValue::Halt),
        }),
    };

    let mut heap = shared.borrow_mut();
    // Its payload in the host payload table (#988), reported by the
    // object's arm and traced by `trace_host`.
    let root = heap.alloc_continuation(Rc::new(k));
    collect_from(&mut heap, &[root]);
    sentinels.assert_survived(&heap);
}

/// Every `ContValue` variant that holds a value, each field with a sentinel,
/// chained through each variant's inner continuation so the walk down
/// `original_cont` and `cont` is covered too.
#[test]
fn cont_value_variants() {
    let shared = new_shared_heap();
    let mut heap = shared.borrow_mut();
    let mut s = Sentinels::new(&heap);
    let h = &mut *heap;
    let consumer = s.pair(h, "ContValue::CallWithValuesConsumer.consumer");
    let promise = s.vector(h, "ContValue::ForceCache.promise");
    let state = s.string(h, "ContValue::ResumePrimitive.state");
    let cleanup_after = s.object(h, "ContValue::DynamicWindCleanup.after");
    let setup_before = s.pair(h, "ContValue::DynamicWindSetup.before");
    let setup_after = s.vector(h, "ContValue::DynamicWindSetup.after");
    let setup_body = s.object(h, "ContValue::DynamicWindSetup.body");
    let result_value = s.pair(h, "ContValue::DynamicWindAfterDone.result_value");
    let original_exception = s.vector(h, "ContValue::RaiseHandlerReturn.original_exception");
    let abort_handler = s.object(h, "ContValue::AbortLanding.handler");
    let abort_tag = s.pair(h, "ContValue::AbortLanding.tag");
    let invoke_target = s.vector(h, "ContValue::ComposableInvokeStep.target");
    let invoke_value = s.string(h, "ContValue::ComposableInvokeStep.value");
    let local_body = s.object(h, "ContValue::Local.body");
    let local_env = s.pair(h, "ContValue::Local.env");
    let local_cont_env = s.vector(h, "ContValue::Local.cont_env");
    let jump_before = s.string(h, "ContValue::Jump.entered: WindRecord.before");
    let jump_after = s.object(h, "ContValue::Jump.entered: WindRecord.after");
    let jump_handler = s.pair(h, "ContValue::Jump.entered: WindRecord.handlers");
    let jump_value = s.vector(h, "ContValue::Jump.value");
    let jump_target = s.string(h, "ContValue::Jump.target");
    let captured = s.object(h, "ContValue::Captured");
    drop(heap);

    let halt = || SharedCont::new(ContValue::Halt);
    let local = ContValue::Local {
        param: Some(Rc::from("v")),
        body: literal(local_body),
        env: env_holding(&shared, local_env),
        cont_env: ContEnv::new().insert(
            Rc::from("k"),
            ContValue::ForceCache {
                promise: local_cont_env,
                original_cont: halt(),
            },
        ),
    };
    let invoke = ContValue::ComposableInvokeStep {
        target: continuation_holding(&shared, invoke_target),
        value: invoke_value,
        index: 0,
        cont: SharedCont::new(local),
    };
    let abort = ContValue::AbortLanding {
        handler: abort_handler,
        tag: abort_tag,
        one: true,
        cont: SharedCont::new(invoke),
    };
    let raise = ContValue::RaiseHandlerReturn {
        continuable: false,
        original_exception: Some(original_exception),
        original_cont: SharedCont::new(abort),
    };
    let handler_cleanup = ContValue::ExceptionHandlerCleanup {
        original_cont: SharedCont::new(raise),
    };
    let after_done = ContValue::DynamicWindAfterDone {
        result_value,
        original_cont: SharedCont::new(handler_cleanup),
    };
    let setup = ContValue::DynamicWindSetup {
        before: setup_before,
        after: setup_after,
        body: setup_body,
        original_cont: SharedCont::new(after_done),
    };
    let cleanup = ContValue::DynamicWindCleanup {
        after: cleanup_after,
        wind_id: 0,
        original_cont: SharedCont::new(setup),
    };
    let resume = ContValue::ResumePrimitive {
        index: 0,
        state,
        original_cont: SharedCont::new(cleanup),
    };
    let force = ContValue::ForceCache {
        promise,
        original_cont: SharedCont::new(resume),
    };
    let chain = ContValue::CallWithValuesConsumer {
        consumer,
        original_cont: SharedCont::new(force),
    };
    let jump = ContValue::Jump {
        entered: Some(wind_holding(&shared, jump_before, jump_after, jump_handler)),
        value: jump_value,
        target: continuation_holding(&shared, jump_target),
    };
    let captured = ContValue::Captured(continuation_holding(&shared, captured));
    // The variants that hold no value, so that every variant is rooted here.
    let leaves = [
        ContValue::Halt,
        ContValue::ReturnToRust {
            trampoline: crate::Trampoline::new(crate::TrampolineKind::Callback, None),
        },
        ContValue::PromptBoundary { id: 0 },
        ContValue::ExitLanding { status: 0 },
    ];
    let roots: Vec<ContValue> = [chain, jump, captured].into_iter().chain(leaves).collect();

    let mut heap = shared.borrow_mut();
    collect_only(&mut heap, |visitor| {
        for cont in &roots {
            cont.trace(visitor);
        }
    });
    s.assert_survived(&heap);
}

/// A complex number's parts (5c.10, #1055), with a pair and a vector in
/// them, whose sweep a sentinel reads.
#[test]
fn complex_parts() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let real = s.pair(&heap, "Complex.real");
    let imag = s.vector(&heap, "Complex.imag");
    let complex = heap.alloc_complex(real, imag);
    collect_from(&mut heap, &[complex]);
    s.assert_survived(&heap);
    assert_eq!(heap.get_complex(complex), Some((real, imag)));
}

/// A ratnum's parts (5d.4, #1056), with a pair and a vector in them, whose
/// sweep a sentinel reads; and as they are, two bignums that only it holds.
#[test]
fn ratnum_parts() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let num = s.pair(&heap, "Ratnum.num");
    let den = s.vector(&heap, "Ratnum.den");
    let ratnum = heap.ratnum_of_words(num, den);
    let number = num_rational::BigRational::new(
        num_bigint::BigInt::from(3).pow(200),
        num_bigint::BigInt::from(2).pow(300),
    );
    let real = heap.alloc_rational(number.clone());
    collect_from(&mut heap, &[ratnum, real]);
    s.assert_survived(&heap);
    assert_eq!(heap.ratnum_parts(ratnum), Some((num, den)));
    let (num, den) = heap.ratnum_parts(real).expect("a ratnum");
    assert!(!heap.was_swept(num) && !heap.was_swept(den));
    assert!(heap.is_bigint(num) && heap.is_bigint(den));
    assert_eq!(heap.get_rational(real), Some(number));
}

/// An error object's three words (5c.10, #1055), a sentinel in each, which
/// the object's one maker takes as words; and an irritant through the list.
#[test]
fn condition_words() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let message = s.string(&heap, "Condition.message");
    let irritant = s.vector(&heap, "Condition.irritants' first");
    let irritants = heap.alloc_pair(irritant, TaggedValue::NULL);
    let extra = s.string(&heap, "Condition.extra");
    let condition = heap.alloc_condition(5, message, irritants, extra);
    collect_from(&mut heap, &[condition]);
    s.assert_survived(&heap);
    assert_eq!(
        heap.condition_words(condition),
        Some((message, irritants, extra))
    );
}

/// A tree-walker closure's host payload (#990), both its fields: the
/// shape's body literal and the frame's binding, each reachable only through
/// the payload, rooted through the `Closure` heap object.
#[test]
fn closure_shape_and_environment() {
    let shared = new_shared_heap();
    let mut heap = shared.borrow_mut();
    let mut s = Sentinels::new(&heap);
    let body = s.pair(&heap, "HostPayload::Closure.shape.body");
    let env = s.vector(&heap, "HostPayload::Closure.env");
    let shape = Rc::new(LambdaShape {
        params: vec![],
        variadic: None,
        cont_param: Rc::from("k"),
        body: literal(body),
        binding_scopes: Rc::new(ScopeSet::new()),
        charge: Default::default(),
    });
    let env = env_holding_on(&mut heap, env);
    let closure = heap.alloc_closure(shape, env);
    collect_from(&mut heap, &[closure]);
    s.assert_survived(&heap);
}

/// A shape two closures share keeps its body's literals for each (#989).
/// One collection reaches the shape through both closures; the next, on the
/// same heap, through the second alone, after the first has died: the
/// literal survives each, so marking does not take the shape as traced
/// because a holder of it was seen, in the same collection or an earlier
/// one. With neither reachable it is freed, so the survival was the
/// closures' doing.
#[test]
fn a_shared_shape_keeps_its_body_for_each_closure() {
    let shared = new_shared_heap();
    let mut heap = shared.borrow_mut();
    let mut s = Sentinels::new(&heap);
    let held = s.pair(&heap, "LambdaShape.body (the second closure's)");
    let env = Rc::new(Environment::namespace(&heap));
    let shape = Rc::new(LambdaShape {
        params: vec![CpsParam::simple("x")],
        variadic: None,
        cont_param: Rc::from("k"),
        body: literal(held),
        binding_scopes: Rc::new(ScopeSet::new()),
        charge: Default::default(),
    });
    let first = heap.alloc_closure(Rc::clone(&shape), env.clone());
    let second = heap.alloc_closure(Rc::clone(&shape), env.clone());
    drop(shape);
    collect_from(&mut heap, &[first, second]);
    s.assert_survived(&heap);
    collect_from(&mut heap, &[second]);
    super::sentinels::assert_freed(&heap, first, "the first closure, unrooted");
    s.assert_survived(&heap);
    collect_from(&mut heap, &[]);
    super::sentinels::assert_freed(&heap, held, "a shape no closure reaches");
}

/// A shape is charged once, at its first closure, and each lambda inside it
/// on its own account (#1354): one that outlives the lambda around it stays
/// charged for itself alone.
#[test]
fn a_shape_and_the_lambdas_inside_it_are_charged_apart() {
    let shape = |body| {
        Rc::new(LambdaShape {
            params: vec![CpsParam::simple("x")],
            variadic: None,
            cont_param: Rc::from("k"),
            body,
            binding_scopes: Rc::new(ScopeSet::new()),
            charge: Default::default(),
        })
    };
    let shared = new_shared_heap();
    let mut heap = shared.borrow_mut();
    let env = Rc::new(Environment::namespace(&heap));
    let inner = shape(literal(TaggedValue::NULL));
    let outer = shape(CpsExpr::rc(CpsExprKind::Lambda(Rc::clone(&inner))));
    let weak = Rc::downgrade(&outer);
    assert_eq!(heap.code_bytes(), 0, "no closure yet");
    let first = heap.alloc_closure(Rc::clone(&outer), env.clone());
    let both = heap.code_bytes();
    let second = heap.alloc_closure(Rc::clone(&outer), env.clone());
    let within = heap.alloc_closure(inner, env);
    assert_eq!(heap.code_bytes(), both, "each once");
    drop(outer);
    collect_from(&mut heap, &[first, within]);
    super::sentinels::assert_freed(&heap, second, "the second closure");
    assert_eq!(heap.code_bytes(), both, "a closure of it is left");
    collect_from(&mut heap, &[within]);
    drop(heap);
    super::finalize::finalize_after_collection(&shared);
    assert!(weak.upgrade().is_none(), "the outer shape has gone");
    let mut heap = shared.borrow_mut();
    let alone = heap.code_bytes();
    assert!(
        size_of::<LambdaShape>() < alone && alone < both,
        "{alone} of {both}"
    );
    collect_from(&mut heap, &[]);
    drop(heap);
    super::finalize::finalize_after_collection(&shared);
    assert_eq!(shared.borrow().code_bytes(), 0);
}

/// A record type's name and its fields' names (4g.5, #1023; 5c.10), a
/// sentinel in place of each symbol, so that the trace alone keeps it.
#[test]
fn record_type_name_and_fields() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let name = s.pair(&heap, "RecordType.name");
    let fields = vec![
        s.pair(&heap, "RecordType.field_names' first"),
        s.vector(&heap, "RecordType.field_names' second"),
    ];
    let names = heap.alloc_vector(fields.clone());
    let record_type = heap.alloc_record_type_over(name, names);
    collect_from(&mut heap, &[record_type]);
    s.assert_survived(&heap);
    assert_eq!(
        heap.record_type_parts(record_type)
            .map(|(name, fields)| (name, fields.to_vec())),
        Some((name, fields))
    );
}

/// A record's type and its fields (4g.4; 5d.5, #1056): the first, the last
/// and one between, of a record of a few fields, of one over a line, and of
/// one of the large-object space, whose last field is past a marker's first
/// range entry.
#[test]
fn record_type_and_fields() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let mut roots = Vec::new();
    // The longest is large (over 8 KiB) under Miri too.
    for len in [3, 200, if cfg!(miri) { 1_100 } else { 20_000 }] {
        let names = vec!["f"; len];
        let record_type = s.record_type(&heap, format!("Record.record_type of {len}"), &names);
        let mut fields = vec![TaggedValue::NULL; len];
        fields[0] = s.pair(&heap, format!("Record.fields[0] of {len}"));
        fields[len / 2] = s.object(&heap, format!("Record.fields[mid] of {len}"));
        fields[len - 1] = s.vector(&heap, format!("Record.fields[last] of {len}"));
        roots.push(heap.alloc_record(record_type, &fields));
    }
    collect_from(&mut heap, &roots);
    s.assert_survived(&heap);
}

/// A parameter object, in the blocks since 5c.5 (#1055), both its fields,
/// and its value as the funnel's store left it. Made by `alloc_parameter`,
/// the one way to make one; every traced field is an argument or stored.
#[test]
fn parameter_value_and_converter() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let value = s.pair(&heap, "Parameter.value");
    let converter = s.vector(&heap, "Parameter.converter");
    let stored = s.pair(&heap, "Parameter.value, written");
    let made = heap.alloc_parameter(value, Some(converter));
    let written = heap.alloc_parameter(TaggedValue::NULL, None);
    assert!(heap.write_parameter(written, stored));
    collect_from(&mut heap, &[made, written]);
    s.assert_survived(&heap);
    assert_eq!(heap.parameter_parts(made), Some((value, Some(converter))));
    assert_eq!(heap.parameter_parts(written), Some((stored, None)));
}

/// Both states: the thunk of a delayed promise and the value of a forced one,
/// each in a box only its promise reaches (4g.3, #1021), so the promise's
/// edge to its box and the box's to its state are both under test; and a box
/// as `promise-update!` leaves it, which two promises share. In the blocks
/// since 5c.10 (#1055), each made by the one way there is to make one.
#[test]
fn promise_states() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let delayed = s.pair(&heap, "PromiseBox.value: PromiseState::Delayed");
    let forced = s.string(&heap, "PromiseBox.value: PromiseState::Forced");
    let taken = s.vector(&heap, "PromiseBox.value, taken by promise-update!");
    let by_delayed = heap.alloc_promise(PromiseState::Delayed(delayed));
    let by_forced = heap.alloc_promise(PromiseState::Forced(forced));
    let outer = heap.alloc_promise(PromiseState::Delayed(TaggedValue::NULL));
    let inner = heap.alloc_promise(PromiseState::Delayed(taken));
    let let_go = heap.promise_box(inner).expect("its own box");
    heap.promise_update(outer, inner);
    collect_from(&mut heap, &[by_delayed, by_forced, inner]);
    s.assert_survived(&heap);
    assert!(matches!(
        heap.promise_state(by_delayed),
        Some(PromiseState::Delayed(thunk)) if thunk == delayed
    ));
    assert!(matches!(
        heap.promise_state(by_forced),
        Some(PromiseState::Forced(value)) if value == forced
    ));
    super::sentinels::assert_freed(&heap, let_go, "the box the inner promise let go");
}

/// A vector's elements (5d.2, #1056): the first, the last and one between,
/// of a vector of the small-object space's lines, of one over a line, and of
/// one of the large-object space, whose last element is past a marker's
/// first range entry.
#[test]
fn vector_elements() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let mut roots = Vec::new();
    for len in [3, 200, 20_000] {
        let mut elements = vec![TaggedValue::NULL; len];
        elements[0] = s.pair(&heap, format!("Vector.values[0] of {len}"));
        elements[len / 2] = s.string(&heap, format!("Vector.values[mid] of {len}"));
        elements[len - 1] = s.vector(&heap, format!("Vector.values[last] of {len}"));
        roots.push(heap.alloc_vector(elements));
    }
    collect_from(&mut heap, &roots);
    s.assert_survived(&heap);
}

/// A `values` object's values (5d.5, #1056), as a record's fields.
#[test]
fn values_elements() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let mut roots = Vec::new();
    for len in [3, 200, 20_000] {
        let mut values = vec![TaggedValue::NULL; len];
        values[0] = s.pair(&heap, format!("Values.values[0] of {len}"));
        values[len / 2] = s.object(&heap, format!("Values.values[mid] of {len}"));
        values[len - 1] = s.vector(&heap, format!("Values.values[last] of {len}"));
        roots.push(heap.alloc_values(values));
    }
    collect_from(&mut heap, &roots);
    s.assert_survived(&heap);
}

/// A VM continuation's payload, full and delimited (#945; in the blocks
/// since 5d.6, #1056): every word is visited, a value of each kind among
/// fixnums, as a frame's header holds, and a retired register, which the
/// marker passes over; and so is every word of one over 8 KiB, in the
/// large-object space. What the words mean is the VM's, whose sentinels put
/// a value in each part of the layout (`patina-vm`'s
/// `trace_sentinel_tests.rs`).
#[test]
fn vm_continuation_words() {
    let shared = new_shared_heap();
    let mut heap = shared.borrow_mut();
    let mut s = Sentinels::new(&heap);
    let mut roots = Vec::new();
    for gap in [0, 1_500] {
        for field in ["VmContinuation.words", "VmDelimitedContinuation.words"] {
            let heap = &mut *heap;
            let mut frames = vec![
                TaggedValue::DEAD_SLOT,
                s.vector(heap, field),
                TaggedValue::fixnum(40),
                s.string(heap, field),
            ];
            frames.extend(std::iter::repeat_n(TaggedValue::DEAD_SLOT, gap));
            frames.push(s.object(heap, field));
            let head = [TaggedValue::fixnum(5), s.pair(heap, field)];
            let stack = crate::ValueSlot::from_mut_slice(&mut frames);
            roots.push(if field.starts_with("VmDelimited") {
                heap.alloc_vm_delimited_continuation(head, stack, |_, _| {})
            } else {
                let ids = std::iter::once(TaggedValue::fixnum(6));
                heap.alloc_vm_continuation(head, ids, stack, |_, _| {})
            });
        }
    }
    collect_from(&mut heap, &roots);
    s.assert_survived(&heap);
}

/// An environment specifier's host payload (#992): the environment's
/// binding, reachable only through the payload, rooted through the
/// `EnvironmentSpecifier` heap object.
#[test]
fn environment_specifier_environment() {
    let shared = new_shared_heap();
    let mut heap = shared.borrow_mut();
    let mut s = Sentinels::new(&heap);
    let held = s.pair(&heap, "HostPayload::Environment");
    let env = env_holding_on(&mut heap, held);
    let spec = heap.alloc_environment_specifier(env, false);
    collect_from(&mut heap, &[spec]);
    s.assert_survived(&heap);
}

/// A cell's value (5c.10, #1055), as made and as the funnel's store left it.
#[test]
fn mutable_cell_contents() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let made = s.object(&heap, "MutableCell.value");
    let stored = s.pair(&heap, "MutableCell.value, written");
    let first = heap.alloc_mutable_cell(made);
    let second = heap.alloc_mutable_cell(TaggedValue::NULL);
    assert!(heap.write_mutable_cell(second, stored));
    collect_from(&mut heap, &[first, second]);
    s.assert_survived(&heap);
    assert_eq!(heap.read_mutable_cell(first), Some(made));
    assert_eq!(heap.read_mutable_cell(second), Some(stored));
}

/// A link table linked in a namespace of its own that binds `x` to `value`:
/// the table's entry is the namespace's record for `x`, and the table holds
/// the namespace, which nothing else holds. Made with no borrow of `shared`
/// open, as `link_in` needs.
fn table_linking(shared: &SharedHeap, value: TaggedValue) -> Rc<LinkTable> {
    let table = Rc::new(LinkTable::new(Box::new([Rc::from("x")])));
    let ns = Rc::new(Environment::with_heap(shared));
    ns.define(shared, "x", value);
    table.link_in(shared, &ns);
    table
}

/// A VM closure, every word (5c.4, #1055): its free variables, the kind's
/// tail, as many as its descriptor counts, are visited, the last one
/// included, and so is its code's descriptor (#942), reachable only
/// through it, whose trace reports the unit's link table (#943), which
/// keeps the value it links. It holds no environment: the namespace its
/// code reads is its unit's link table's. A closure of more free variables
/// than the space holds in place spills them into a vector, its one word,
/// which is visited too. Made by `alloc_vm_closure`, the one way to make
/// one; every traced word is an argument.
#[test]
fn vm_closure_free_variables() {
    let shared = new_shared_heap();
    let (s, first, last, spilled, linked) = {
        let heap = shared.borrow_mut();
        let mut s = Sentinels::new(&heap);
        let first = s.pair(&heap, "Closure's first free variable");
        let last = s.vector(&heap, "Closure's last free variable");
        let spilled = s.pair(&heap, "a spilled Closure's free variable");
        let linked = s.vector(&heap, "Closure.code: its unit's table");
        (s, first, last, spilled, linked)
    };
    let links = table_linking(&shared, linked);
    let mut heap = shared.borrow_mut();
    let code = vm_code_linking_capturing(&mut heap, 7, links, 3);
    let closure = heap.alloc_vm_closure(code, &[first, TaggedValue::fixnum(5), last]);
    let most = super::block_code::ClosureCounts::MAX_INLINE + 1;
    let wide = vm_code_linking_capturing(&mut heap, 8, LinkTable::empty(), most as u16);
    let mut free = vec![TaggedValue::NULL; most];
    free[most - 1] = spilled;
    let spilling = heap.alloc_vm_closure(wide, &free);
    MajorGc::new().collect(&mut heap, &[&Rooting(vec![closure, spilling])]);
    s.assert_survived(&heap);
    assert!(
        heap.vm_code_parts(code).is_some() && heap.vm_code_parts(wide).is_some(),
        "Closure.code: the descriptor survives"
    );
    assert_eq!(heap.get_vm_closure_free_var(closure, 2), Some(last));
    assert_eq!(
        heap.get_vm_closure_free_var(spilling, most - 1),
        Some(spilled)
    );
}

/// A VM code descriptor, every field (#942, #943): its constants, the
/// kind's tail, are visited, a nested descriptor among them, and so is its
/// unit's link table, which its code store entry holds (5c.3, #1055), and
/// which keeps the value it links and the namespace it was linked in. Its
/// body's address, its count, its unit and its host word hold no value.
/// Made by `alloc_vm_code`, which alone can give it a code store entry;
/// every traced field is an argument.
#[test]
fn vm_code_constants_and_link_table() {
    let shared = new_shared_heap();
    let (s, constant, linked) = {
        let heap = shared.borrow_mut();
        let mut s = Sentinels::new(&heap);
        let constant = s.vector(&heap, "a code descriptor's constants");
        let linked = s.pair(&heap, "a code descriptor's link table");
        (s, constant, linked)
    };
    let links = table_linking(&shared, linked);
    let mut heap = shared.borrow_mut();
    let nested = vm_code(&mut heap, 8, Vec::new());
    let code = heap.alloc_vm_code(
        Box::new(TestBody),
        0,
        vec![constant, nested].into_boxed_slice(),
        7,
        links,
        0,
    );
    MajorGc::new().collect(&mut heap, &[&Rooting(vec![code])]);
    s.assert_survived(&heap);
    assert!(
        heap.vm_code_parts(nested).is_some() && heap.vm_code_is_stored::<TestBody>(nested),
        "a code descriptor's constants: the nested descriptor survives, with its body"
    );
}

/// The members of a unit share one link table, which a collection traces
/// once however many of them it marks (#943): two descriptors of one
/// table, both rooted, keep what it links, and a third of another table
/// keeps its own.
#[test]
fn a_units_members_share_their_link_table() {
    let shared = new_shared_heap();
    let (s, first, second) = {
        let heap = shared.borrow_mut();
        let mut s = Sentinels::new(&heap);
        let first = s.pair(&heap, "the table two descriptors share");
        let second = s.pair(&heap, "another unit's table");
        (s, first, second)
    };
    let (shared_table, other) = (
        table_linking(&shared, first),
        table_linking(&shared, second),
    );
    let mut heap = shared.borrow_mut();
    let a = vm_code_linking(&mut heap, 1, Vec::new(), Rc::clone(&shared_table));
    let b = vm_code_linking(&mut heap, 2, Vec::new(), shared_table);
    let c = vm_code_linking(&mut heap, 3, Vec::new(), other);
    MajorGc::new().collect(&mut heap, &[&Rooting(vec![a, b, c])]);
    s.assert_survived(&heap);
}

/// A descriptor's body and link table are dropped only after the
/// descriptor dies, and not in the sweep that frees it: the store's pass
/// moves the body to the pending list with its unit and its table, and the drain's caller drops both (#942, #943, the code-release
/// hook). Meanwhile its entry is free, and taken by the next descriptor.
#[test]
fn a_code_body_drops_after_its_descriptor_and_outside_the_sweep() {
    let shared = new_shared_heap();
    let mut heap = shared.borrow_mut();
    let dropped = Rc::new(std::cell::Cell::new(false));
    let links = LinkTable::empty();
    let table = Rc::downgrade(&links);
    let code = heap.alloc_vm_code(
        Box::new(DropFlag(Rc::clone(&dropped))),
        1000,
        Vec::new().into_boxed_slice(),
        3,
        links,
        0,
    );
    let external = heap.external_bytes();
    MajorGc::new().collect(&mut heap, &[&Rooting(vec![code])]);
    assert_eq!((heap.code_bytes(), heap.external_bytes()), (1000, external));
    assert!(
        heap.vm_code_is_stored::<DropFlag>(code),
        "a live descriptor keeps its entry"
    );
    assert!(
        !heap.vm_code_is_stored::<TestBody>(code),
        "the check refuses a body of another type"
    );
    assert_eq!(heap.vm_code_store_counts(), (1, 0));
    assert!(heap.take_dead_vm_code().is_empty());
    assert!(!dropped.get(), "a live descriptor's body");

    MajorGc::new().collect(&mut heap, &[]);
    assert!(
        !dropped.get() && table.upgrade().is_some(),
        "the sweep that freed the descriptor dropped its body or its table"
    );
    assert_eq!(
        heap.vm_code_store_counts(),
        (0, 1),
        "the body waits for a drain"
    );
    // Its bytes do not (#1354): they are out of the L the sweep set.
    assert_eq!(heap.code_bytes(), 0);
    assert_eq!(heap.external_bytes(), external - 1000);
    let dead = heap.take_dead_vm_code();
    drop(heap);
    assert_eq!(dead.bodies.len(), 1);
    assert_eq!(
        dead.bodies[0].0, 3,
        "the hook reports the descriptor's unit"
    );
    assert_eq!(dead.links.len(), 1);
    drop(dead);
    assert!(dropped.get(), "the drain's caller drops the body");
    assert!(table.upgrade().is_none(), "and the table");
}

/// A descriptor whose body the VM released before it died (#942, the
/// eager release of #338, #943) owns no entry and no table: every reader
/// refuses it, and the sweep that frees it finds nothing of its in the
/// store, so the body and the table, which the release answered, are
/// dropped by its caller alone. Its constants stay until a sweep frees it;
/// nothing references it here, which a check build would refuse
/// (`a_check_build_refuses_a_released_descriptor_marking_reaches`).
#[test]
fn a_released_descriptor_owns_nothing_and_its_sweep_takes_nothing() {
    let shared = new_shared_heap();
    let mut heap = shared.borrow_mut();
    let dropped = Rc::new(std::cell::Cell::new(false));
    let body: Box<dyn std::any::Any> = Box::new(DropFlag(Rc::clone(&dropped)));
    let links = LinkTable::empty();
    let table = Rc::downgrade(&links);
    let constant = heap.alloc_bytevector(vec![1]);
    let external = heap.external_bytes();
    let code = heap.alloc_vm_code(body, 1000, vec![constant].into_boxed_slice(), 3, links, 0);
    assert_eq!(heap.external_bytes(), external + 1000);
    // The body's address as the store took it, read back from the
    // descriptor, as `store_loaded` reads it (#943).
    let at = heap.vm_code_parts(code).expect("stored").body;
    let other: Box<dyn std::any::Any> = Box::new(TestBody);
    assert!(
        heap.release_vm_code(code, super::code_store::body_address(&*other))
            .is_none(),
        "a release names the body it lets go"
    );
    assert_eq!(heap.code_bytes(), 1000, "a refused one gives nothing back");
    let released = heap.release_vm_code(code, at).expect("released");
    assert!(heap.release_vm_code(code, at).is_none(), "released once");
    assert_eq!((heap.code_bytes(), heap.external_bytes()), (0, external));
    assert!(heap.is_vm_code(code), "a descriptor still");
    assert!(heap.is_released_vm_code(code), "and released");
    assert!(heap.vm_code_parts(code).is_none());
    assert!(!heap.vm_code_is_stored::<DropFlag>(code));
    assert_eq!(heap.vm_code_store_counts(), (0, 0));

    MajorGc::new().collect(&mut heap, &[]);
    super::sentinels::assert_freed(&heap, constant, "a released descriptor's constant");
    assert!(
        heap.take_dead_vm_code().is_empty(),
        "its sweep took nothing"
    );
    assert_eq!((heap.code_bytes(), heap.external_bytes()), (0, external));
    drop(heap);
    assert!(!dropped.get(), "the release's caller holds the body");
    assert!(table.upgrade().is_some(), "and the table");
    drop(released);
    assert!(dropped.get());
    assert!(table.upgrade().is_none());
}

/// The control of the poison check (#943, `PRD/GC_PRD.md` §9.7): a
/// descriptor the VM released, its unit having never escaped, is still
/// reached by a root, which is what a holder the escape bit missed would
/// leave. A check build refuses it as marking reaches it; with the check
/// gone (`CorePayloads::id_of`'s test of `RELEASED_STORE`, on blocks since
/// 5c.3, #1055) the collection passes, and this fails.
#[test]
#[cfg_attr(
    not(any(debug_assertions, feature = "gc-check")),
    ignore = "needs a check build"
)]
#[should_panic(expected = "which the VM released at its form's end")]
fn a_check_build_refuses_a_released_descriptor_marking_reaches() {
    let shared = new_shared_heap();
    let mut heap = shared.borrow_mut();
    let body: Box<dyn std::any::Any> = Box::new(TestBody);
    let code = heap.alloc_vm_code(body, 0, Box::new([]), 3, LinkTable::empty(), 0);
    let at = heap.vm_code_parts(code).expect("stored").body;
    let released = heap.release_vm_code(code, at).expect("released");
    drop(released);
    MajorGc::new().collect(&mut heap, &[&Rooting(vec![code])]);
}

/// The release-build property the descriptors' own free list gave (O4 on
/// #1055, PRD §19), as the non-moving space keeps it (5c.3): a stale word
/// of another kind never reads as a new descriptor, and a descriptor takes
/// no other object's room. In every build: the descriptor is in a block of
/// the descriptors' class, whose holes nothing else is allocated in; a stale
/// flonum's word and a stale pair's are no descriptor, whatever
/// descriptors are made after their collection; and a dead
/// descriptor's own word, read before anything reuses its granules, has no
/// parts (step 8's `DEAD_STORE` in a plain build, whether or not a slice of
/// the sweep has found its block empty yet, 5e.5), and names no descriptor
/// at all once one has. A check build refuses a stale `1111` word, by the
/// poisoning sweep's word.
#[test]
fn a_stale_word_never_reads_as_a_new_descriptor() {
    let shared = new_shared_heap();
    let mut heap = shared.borrow_mut();
    let dead_code = vm_code(&mut heap, 1, vec![TaggedValue::fixnum(1)]);
    let object = heap.alloc_real(1e300);
    let pair = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
    let regions = heap.regions();
    let block = regions
        .block_of(patina_gc::Address::of_word(dead_code.to_word()))
        .expect("a block of the data");
    assert_eq!(
        regions.entry(block).space(),
        patina_gc::space::blocks::space_id::CODE,
        "a descriptor is in the descriptors' class"
    );
    MajorGc::new().collect(&mut heap, &[]);
    drop(heap.take_dead_vm_code());
    let refused = |read: &dyn Fn() -> bool| match std::panic::catch_unwind(
        std::panic::AssertUnwindSafe(read),
    ) {
        Ok(found) => !super::GC_CHECK && !found,
        Err(_) => super::GC_CHECK,
    };
    let names_no_descriptor = |heap: &Heap, stale| {
        refused(&|| heap.vm_code_parts(stale).is_some() || heap.is_vm_code(stale))
    };
    assert!(
        refused(&|| heap.vm_code_parts(dead_code).is_some()),
        "names no entry"
    );
    if !super::GC_CHECK {
        assert!(!heap.is_released_vm_code(dead_code));
    }
    while heap.mutator().sweep_posted() {
        heap.sweep_slice();
    }
    assert!(names_no_descriptor(&heap, dead_code), "of an empty block");
    let made: Vec<TaggedValue> = (2..40)
        .map(|unit| vm_code(&mut heap, unit, vec![TaggedValue::fixnum(unit as i64)]))
        .collect();
    for &code in &made {
        assert!(code.is_object() && heap.is_vm_code(code));
    }
    assert!(names_no_descriptor(&heap, object));
    assert!(!heap.is_vm_code(pair) && heap.vm_code_parts(pair).is_none());
}

/// A body for a test's descriptor: the VM's `CodeBody` stands here.
#[derive(Debug)]
struct TestBody;

/// A body that records its drop.
struct DropFlag(Rc<std::cell::Cell<bool>>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

/// A VM code descriptor of unit `unit` over `constants`, of a unit with no
/// global operand.
fn vm_code(heap: &mut Heap, unit: u64, constants: Vec<TaggedValue>) -> TaggedValue {
    vm_code_linking(heap, unit, constants, LinkTable::empty())
}

/// A VM code descriptor of unit `unit` over `constants`, whose unit's link
/// table is `links`.
fn vm_code_linking(
    heap: &mut Heap,
    unit: u64,
    constants: Vec<TaggedValue>,
    links: Rc<LinkTable>,
) -> TaggedValue {
    heap.alloc_vm_code(
        Box::new(TestBody),
        0,
        constants.into_boxed_slice(),
        unit,
        links,
        0,
    )
}

/// [`vm_code_linking`] of no constants, for closures of `nfree` free
/// variables.
fn vm_code_linking_capturing(
    heap: &mut Heap,
    unit: u64,
    links: Rc<LinkTable>,
    nfree: u16,
) -> TaggedValue {
    heap.alloc_vm_code(Box::new(TestBody), 0, Box::new([]), unit, links, nfree)
}

/// A provider that roots its values, standing in for the VM.
struct Rooting(Vec<TaggedValue>);

// SAFETY: test-only. It reports every value it holds, pinned, and keeps
// nothing of the visitor.
unsafe impl RootProvider<CoreModel> for Rooting {
    fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
        for &value in &self.0 {
            visitor.pinned(value.to_word());
        }
    }
}

/// An ephemeron keeps its datum while its key is reachable some other way:
/// here the key is a root of its own, and the datum is reachable only through
/// the pair, by the fixpoint in `mark_by_rounds`.
#[test]
fn ephemeron_datum_under_a_live_key() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let key = s.pair(&heap, "Ephemeron.key, rooted elsewhere");
    let datum = s.vector(&heap, "Ephemeron.datum");
    let ephemeron = heap.alloc_ephemeron(key, datum);
    collect_from(&mut heap, &[ephemeron, key]);
    s.assert_survived(&heap);
}

/// A prompt tag's name (4g.2, #1020), with a pair in the field, whose sweep
/// a sentinel reads; in the blocks since 5c.10 (#1055).
#[test]
fn prompt_tag_name() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let name = s.pair(&heap, "PromptTag.name");
    let tag = heap.alloc_prompt_tag_named(3, name);
    collect_from(&mut heap, &[tag]);
    s.assert_survived(&heap);
    assert_eq!(heap.prompt_tag_parts(tag), Some((3, name)));
}

/// What a collection does with the two kinds that hold no value (5c.10,
/// #1055): it keeps a reached placeholder's label and frees one nothing
/// reaches, and every marker is still its form's after a collection with no
/// roots at all, no root keeping their table.
#[test]
fn placeholders_and_markers_across_a_collection() {
    use crate::core_syntax::ALL_CORE_FORMS;
    let mut heap = Heap::new();
    let markers: Vec<TaggedValue> = (ALL_CORE_FORMS.iter())
        .map(|&form| heap.core_syntax(form))
        .collect();
    let kept = heap.alloc_label_placeholder(7);
    let dead = heap.alloc_label_placeholder(8);
    for _ in 0..2 {
        collect_from(&mut heap, &[kept]);
    }
    assert_eq!(heap.label_placeholder(kept), Some(7));
    super::sentinels::assert_freed(&heap, dead, "a placeholder nothing reaches");
    for (&form, &marker) in ALL_CORE_FORMS.iter().zip(&markers) {
        assert_eq!(heap.get_core_syntax(marker), Some(form));
        assert_eq!(heap.core_syntax(form), marker);
    }
}

/// An ephemeron keyed by a syntactic keyword's marker never breaks, since
/// the form's marker asked for again is the key (PRD §9.5; 5c.12, #1055),
/// for each form, with nothing but the ephemeron and a table that is no root
/// naming the marker. Tested here and not by a program, to which no marker
/// is a value.
#[test]
fn an_ephemerons_marker_is_its_forms_marker_again() {
    use crate::core_syntax::ALL_CORE_FORMS;
    let mut heap = Heap::new();
    let made: Vec<(TaggedValue, TaggedValue)> = (ALL_CORE_FORMS.iter())
        .map(|&form| {
            let marker = heap.core_syntax(form);
            let datum = heap.alloc_pair(marker, TaggedValue::NULL);
            (heap.alloc_ephemeron(marker, datum), datum)
        })
        .collect();
    let roots: Vec<TaggedValue> = made.iter().map(|&(ephemeron, _)| ephemeron).collect();
    for _ in 0..2 {
        collect_from(&mut heap, &roots);
        for (&form, &(ephemeron, datum)) in ALL_CORE_FORMS.iter().zip(&made) {
            let again = heap.core_syntax(form);
            assert_eq!(heap.ephemeron_state(ephemeron), Some(Some((again, datum))));
        }
    }
}

/// A tag made by `alloc_prompt_tag` keeps its name, and a dead tag's name is
/// swept with it: the name is a symbol no table holds (the review of 4g's
/// stack S), where an interned one stayed a root after its tag was gone.
#[test]
fn a_dead_prompt_tags_name_is_swept_with_it() {
    let mut heap = Heap::new();
    let kept = heap.alloc_prompt_tag("kept-tag");
    let dead = heap.alloc_prompt_tag("a-name-no-program-interns");
    let (_, dead_name) = heap.prompt_tag_parts(dead).expect("a prompt tag");
    collect_from(&mut heap, &[kept]);
    super::sentinels::assert_freed(&heap, dead_name, "a dead prompt tag's name");
    assert!(
        heap.prompt_tag_text(kept)
            .is_some_and(|text| text.starts_with("#<prompt-tag:kept-tag/"))
    );
}

// ----------------------------------------------------------------------------
// The scope-set table (#788): an identifier's set lives while the identifier
// does, and an entry no marked identifier holds is recycled. A set's id
// carries no generation stamp, so a test of reuse asserts that the new set
// took the freed id, which holds in a check build as in any other.
// ----------------------------------------------------------------------------

/// The set made of these scope ids. Not minted (`ScopeId::fresh`), so the
/// tests leave the process's scope counter as it was.
fn scope_set_of(ids: &[usize]) -> ScopeSet {
    let mut set = ScopeSet::new();
    for &id in ids {
        set.add_scope(ScopeId(id));
    }
    set
}

/// The id of `identifier`'s set in its heap's table.
fn scope_set_id(heap: &Heap, identifier: TaggedValue) -> super::scope_sets::ScopeSetId {
    heap.identifier(identifier).expect("an identifier").scopes
}

/// A set only one identifier carries, the identifier reachable only through
/// a pair, keeps its entry across a collection: its id, and its contents. A
/// new set interned after the collection takes another entry, which it would
/// not if the sweep had freed this one. Fails with the identifier's arm in
/// `trace_object_children` recording nothing (#164's rule).
#[test]
fn an_identifiers_scope_set_lives_with_it() {
    let mut heap = Heap::new();
    let decoy = heap.alloc_pair(TaggedValue::fixnum(-1), TaggedValue::NULL);
    // Four scopes, so the set spills past the inline three.
    let set = scope_set_of(&[901, 902, 903, 904]);
    let identifier = heap.alloc_identifier(Rc::from("x"), set.clone());
    let id = scope_set_id(&heap, identifier);
    let root = heap.alloc_pair(identifier, TaggedValue::NULL);
    collect_from(&mut heap, &[root]);
    super::sentinels::assert_freed(&heap, decoy, "the decoy");
    assert_eq!(scope_set_id(&heap, identifier), id);
    let newcomer = heap
        .scope_sets
        .with_mut(|table| table.intern(scope_set_of(&[905])));
    assert_ne!(newcomer, id, "the live identifier's entry was reused");
    assert_eq!(heap.scope_set(id), set);
    assert_eq!(heap.get_identifier_data(identifier).unwrap().1, set);
    assert_eq!(heap.scope_sets.with_mut(|table| table.intern(set)), id);
}

/// A located identifier (#791), reachable only through a pair, keeps its
/// entry in the document tables across a collection: its id, its location,
/// and a new entry interned after the collection takes another id, which it
/// would not if the sweep had freed this one. Fails with the identifier's
/// arm in `trace_object_children` recording no source id (#164's rule).
#[test]
fn an_identifiers_location_lives_with_it() {
    let mut heap = Heap::new();
    let mut map = crate::SourceMap::new();
    map.set_source_text("(alpha beta)".into());
    let at = map.location("live.scm", 1, 2, 1, 7);
    let identifier = heap.alloc_source_identifier(Rc::from("alpha"));
    heap.record_source(identifier, at.clone());
    let id = heap.identifier(identifier).unwrap().source;
    let root = heap.alloc_pair(identifier, TaggedValue::NULL);
    collect_from(&mut heap, &[root]);
    assert_eq!(heap.identifier(identifier).unwrap().source, id);
    assert_eq!(heap.source(identifier), Some(at.clone()));
    let newcomer = heap
        .documents
        .with_mut(|table| table.intern(&map.location("live.scm", 1, 8, 1, 12)));
    assert_ne!(newcomer, id, "the live identifier's entry was reused");
    assert_eq!(heap.source(identifier), Some(at));
    assert_eq!(heap.documents(), 1);
}

/// An entry no live identifier carries is freed at a collection, and a slot
/// left with no entry is dropped (#791). A new entry leaves every live
/// identifier's location as it was.
#[test]
fn a_dead_identifiers_location_is_freed_and_its_slot_dropped() {
    let mut heap = Heap::new();
    let mut kept_map = crate::SourceMap::new();
    kept_map.set_source_text("kept".into());
    let mut dead_map = crate::SourceMap::new();
    dead_map.set_source_text("dead".into());
    let kept_at = kept_map.location("kept.scm", 1, 1, 1, 5);
    let kept = heap.alloc_source_identifier(Rc::from("kept"));
    heap.record_source(kept, kept_at.clone());
    let dead = heap.alloc_source_identifier(Rc::from("dead"));
    heap.record_source(dead, dead_map.location("dead.scm", 1, 1, 1, 5));
    let dead_id = heap.identifier(dead).unwrap().source;
    assert_eq!((heap.source_entries(), heap.documents()), (2, 2));
    collect_from(&mut heap, &[kept]);
    super::sentinels::assert_freed(&heap, dead, "the unrooted identifier");
    assert_eq!((heap.source_entries(), heap.documents()), (1, 1));
    // A new location in the kept document: one more entry, no new slot, and
    // the kept identifier reads as it did.
    let newcomer = heap.alloc_source_identifier(Rc::from("new"));
    heap.record_source(newcomer, kept_map.location("kept.scm", 1, 2, 1, 3));
    let _ = dead_id;
    assert_eq!((heap.source_entries(), heap.documents()), (2, 1));
    assert_eq!(heap.source(kept), Some(kept_at));
}

/// A collection that frees entries below a live identifier's compacts the
/// table (#791): the live identifiers' ids move down to 1, 2 and 3, each
/// still reads its own location, and the table holds their entries and no
/// more. Fails with the renumbering pass in `Heap::sweep` deleted: the
/// moved identifiers read past the table's end.
#[test]
fn a_compacting_collection_renumbers_the_live_identifiers() {
    let mut heap = Heap::new();
    let mut map = crate::SourceMap::new();
    map.set_source_text("a b c d e f g h".into());
    let at = |column| map.location("c.scm", 1, column, 1, column + 1);
    let identifiers: Vec<_> = (0..8)
        .map(|i| {
            let identifier = heap.alloc_source_identifier(Rc::from(format!("x{i}")));
            heap.record_source(identifier, at(1 + 2 * i));
            identifier
        })
        .collect();
    // One from the middle and the last two.
    let kept = [identifiers[3], identifiers[6], identifiers[7]];
    let ids =
        |heap: &Heap| kept.map(|identifier| heap.identifier(identifier).unwrap().source.index());
    assert_eq!(ids(&heap), [4, 7, 8]);
    collect_from(&mut heap, &kept);
    assert_eq!(ids(&heap), [1, 2, 3]);
    assert_eq!(
        (
            heap.source_entries(),
            heap.documents.with(|table| table.entries())
        ),
        (3, 4)
    );
    for (identifier, column) in kept.into_iter().zip([7, 13, 15]) {
        assert_eq!(heap.source(identifier), Some(at(column)));
    }
}

/// An identifier, its name (#790): built by a literal, with a fresh object
/// in `name` that the intern table does not hold, so that only the trace
/// keeps it. An interned symbol would survive through the table whether or
/// not the trace visits it (they are roots until 5c's weak table), so it
/// would test nothing here. The allocators make the one exception, a
/// relinked identifier, whose name is a symbol no table holds: this is its
/// shape, flagged as one. Fails with the visit of `name` in the
/// identifier's arm of `trace_object_children` deleted (#164's rule).
#[test]
fn identifier_fields() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let name = s.object(&heap, "Identifier.name");
    let identifier = heap.alloc_identifier_data(super::IdentifierData {
        name,
        scopes: super::scope_sets::ScopeSetId::EMPTY,
        source: super::documents::SourceId::NONE,
        written: false,
        relinked: true,
    });
    collect_from(&mut heap, &[identifier]);
    s.assert_survived(&heap);
}

/// A relinked identifier's name (#837, #790), a symbol no table holds,
/// lives while an identifier carries it, reads its spelling, and is freed
/// with the last identifier that does: the name `symbols` never counts, so
/// that a redefined library's spellings are not kept for good.
#[test]
fn a_relinked_name_lives_and_dies_with_its_identifiers() {
    let mut heap = Heap::new();
    let symbols = heap.stats().symbols;
    let name = heap.alloc_relinked_name("secret.9-1");
    let first = heap.alloc_relinked_identifier(name, ScopeSet::new());
    let second = heap.alloc_relinked_identifier(name, scope_set_of(&[941]));
    let root = heap.alloc_pair(second, TaggedValue::NULL);
    collect_from(&mut heap, &[root]);
    super::sentinels::assert_freed(&heap, first, "the identifier no root reaches");
    assert_eq!(heap.get_symbol_name(name), Some("secret.9-1"));
    assert_eq!(heap.get_identifier_data(second).unwrap().0, "secret.9-1");
    assert_eq!(heap.stats().symbols, symbols);
    collect_from(&mut heap, &[]);
    super::sentinels::assert_freed(&heap, second, "the last identifier");
    super::sentinels::assert_freed(&heap, name, "the relinked name");
}

/// A set no marked identifier carries is freed, and the next set interned
/// takes its entry: the same id, asserted equal (the section's note), with
/// every live identifier's set as it was. The freed entry lies between two
/// live ones, so it is the free list that hands it back.
#[test]
fn a_scope_set_no_identifier_carries_is_recycled() {
    let mut heap = Heap::new();
    let low = heap.alloc_identifier(Rc::from("low"), scope_set_of(&[911]));
    let dead = heap.alloc_identifier(Rc::from("dead"), scope_set_of(&[912, 913, 914, 915]));
    let high = heap.alloc_identifier(Rc::from("high"), scope_set_of(&[916, 917]));
    let freed = scope_set_id(&heap, dead);
    assert_eq!(heap.scope_sets.with(|table| table.len()), 3);
    collect_from(&mut heap, &[low, high]);
    super::sentinels::assert_freed(&heap, dead, "the identifier no root reaches");
    assert_eq!(heap.scope_sets.with(|table| table.len()), 2);
    let set = scope_set_of(&[918, 919, 920]);
    let newcomer = heap.alloc_identifier(Rc::from("new"), set.clone());
    assert_eq!(scope_set_id(&heap, newcomer), freed);
    assert_eq!(heap.get_identifier_data(newcomer).unwrap().1, set);
    assert_eq!(
        heap.get_identifier_data(low).unwrap().1,
        scope_set_of(&[911])
    );
    assert_eq!(
        heap.get_identifier_data(high).unwrap().1,
        scope_set_of(&[916, 917])
    );
}

/// The empty set's entry, id 0, survives a collection that marks no
/// identifier at all, written or not: a set interned after it takes another
/// entry, and an identifier made after it still reads the empty set.
#[test]
fn the_empty_scope_set_is_never_recycled() {
    let mut heap = Heap::new();
    let written = heap.alloc_source_identifier(Rc::from("written"));
    let plain = heap.alloc_identifier(Rc::from("plain"), ScopeSet::new());
    let scoped = heap.alloc_identifier(Rc::from("scoped"), scope_set_of(&[921]));
    collect_from(&mut heap, &[]);
    for (identifier, what) in [(written, "written"), (plain, "plain"), (scoped, "scoped")] {
        super::sentinels::assert_freed(&heap, identifier, what);
    }
    let set = scope_set_of(&[922]);
    let newcomer = heap.alloc_identifier(Rc::from("new"), set.clone());
    let fresh = heap.alloc_source_identifier(Rc::from("fresh"));
    assert_ne!(
        scope_set_id(&heap, newcomer),
        super::scope_sets::ScopeSetId::EMPTY
    );
    assert_eq!(heap.get_identifier_data(newcomer).unwrap().1, set);
    assert_eq!(
        scope_set_id(&heap, fresh),
        super::scope_sets::ScopeSetId::EMPTY
    );
    assert!(heap.get_identifier_data(fresh).unwrap().1.is_empty());
}

/// In a check build, reading a free entry panics: here an id kept past the
/// collection that freed it. The entry lies between two live ones, so the
/// sweep keeps it as a free entry rather than dropping it from the end.
#[test]
#[cfg(any(debug_assertions, feature = "gc-check"))]
#[should_panic(expected = "is free")]
fn a_check_build_refuses_a_free_scope_set() {
    let mut heap = Heap::new();
    let low = heap.alloc_identifier(Rc::from("low"), scope_set_of(&[931]));
    let dead = heap.alloc_identifier(Rc::from("dead"), scope_set_of(&[932]));
    let high = heap.alloc_identifier(Rc::from("high"), scope_set_of(&[933]));
    let freed = scope_set_id(&heap, dead);
    collect_from(&mut heap, &[low, high]);
    heap.scope_set(freed);
}

/// The id of the macro object `mac`'s template scopes' set (#789).
fn macro_scope_set_id(heap: &Heap, mac: TaggedValue) -> super::scope_sets::ScopeSetId {
    heap.macro_words(mac).expect("a macro").2
}

/// A macro object's template scopes live with it, and are reported carried
/// while they do (#789): a `CompiledMacro` built by a literal holds each of
/// four scopes in exactly one place, its `definition_scopes`, one
/// `Template::Symbol`'s identifier, `inherited_identifiers` and
/// `foreign_expansions`, with no literal and no identifier on the heap that
/// carries any of them. While the macro is rooted, through a pair, each is
/// reported carried across a collection, and its set keeps its id: a set
/// interned after the collection takes another, which it would not if the
/// sweep had freed this one. Once the macro is unreachable, the collection
/// that frees it frees its set, and none of the four is carried. A macro
/// whose templates hold no scope takes the empty set, id 0. Fails with
/// `block_identifiers::note_entries`, which a marked macro's `entry` word
/// goes to, recording nothing (#164's rule).
#[test]
fn a_macros_template_scopes_live_with_it() {
    use crate::compiled_macro::Identifier;
    let mut heap = Heap::new();
    let [defined, symbol, inherited, foreign] = [941, 942, 943, 944].map(ScopeId);
    let template = Template::List(vec![
        Template::Symbol(Identifier::new("plain")),
        Template::Symbol(Identifier::with_scopes("free", ScopeSet::singleton(symbol))),
    ]);
    let compiled = CompiledMacro {
        written_by: None,
        name: Rc::from("m"),
        rules: vec![CompiledRule {
            pattern: Pattern::Wildcard,
            template,
            num_pvars: 0,
            max_level: 0,
            pvar_names: HashMap::new(),
        }],
        max_pvars: 0,
        definition_scopes: ScopeSet::singleton(defined),
        template_symbols: HashSet::from([Rc::from("plain"), Rc::from("free")]),
        inherited_identifiers: HashMap::from([(
            Rc::from("inherited"),
            vec![ScopeSet::singleton(inherited)],
        )]),
        definition_env: None,
        foreign_expansions: vec![(foreign, Rc::new(Environment::namespace(&heap)))],
    };
    let all = [defined, symbol, inherited, foreign];

    let none_carried = |heap: &Heap| all.iter().all(|&scope| !heap.scope_is_carried(scope));
    assert!(none_carried(&heap), "no set holds them before the macro");
    let mac = heap.alloc_macro(Rc::new(compiled), vec![]);
    let id = macro_scope_set_id(&heap, mac);
    assert_ne!(id, super::scope_sets::ScopeSetId::EMPTY);
    assert_eq!(heap.scope_set(id), all.into_iter().collect::<ScopeSet>());
    let root = heap.alloc_pair(mac, TaggedValue::NULL);
    collect_from(&mut heap, &[root]);
    for scope in all {
        assert!(
            heap.scope_is_carried(scope),
            "{scope:?} while the macro lives"
        );
    }
    assert_eq!(macro_scope_set_id(&heap, mac), id);
    let newcomer = heap
        .scope_sets
        .with_mut(|table| table.intern(scope_set_of(&[945])));
    assert_ne!(newcomer, id, "the live macro's entry was reused");
    assert_eq!(heap.scope_set(id), all.into_iter().collect::<ScopeSet>());

    collect_from(&mut heap, &[]);
    super::sentinels::assert_freed(&heap, mac, "the macro no root reaches");
    assert!(
        none_carried(&heap),
        "the macro was swept, and its scopes are still carried"
    );

    let bare = CompiledMacro {
        written_by: None,
        name: Rc::from("bare"),
        rules: vec![],
        max_pvars: 0,
        definition_scopes: ScopeSet::new(),
        template_symbols: HashSet::new(),
        inherited_identifiers: HashMap::new(),
        definition_env: None,
        foreign_expansions: vec![],
    };
    let bare = heap.alloc_macro(Rc::new(bare), vec![]);
    assert_eq!(
        macro_scope_set_id(&heap, bare),
        super::scope_sets::ScopeSetId::EMPTY
    );
}

/// A syntax object (#1640), every edge: its datum and its home, each a fresh
/// object only it holds; and the entries of its two sets and its location,
/// which live, and keep their ids, while it does. Sets made after the
/// collection take other ids. Fails with any of the five left out of the kind's
/// layout or of its `note_entries` (#164's rule).
#[test]
fn syntax_object_fields_and_entries() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let ribs: Vec<_> = (0..5).map(|_| Scope::rib()).collect();
    let at = crate::SourceLocation::new("s.scm", 1, 2);
    let [dead, scopes, pending] = heap.syntax.with_mut(|tables| {
        [&ribs[..1], &ribs[1..3], &ribs[3..]]
            .map(|ribs| (ribs.iter()).fold(SetId::EMPTY, |set, &rib| tables.sets.with(set, rib)))
    });
    let data = SyntaxData {
        datum: s.object(&heap, "Syntax.datum"),
        home: s.object(&heap, "Syntax.home"),
        scopes,
        pending,
        source: heap.documents.with_mut(|table| table.intern(&at)),
    };
    let object = heap.alloc_syntax_data(data);
    // Twice, so that an entry is free through a whole collection: it is on the
    // list of free ones once.
    collect_from(&mut heap, &[object]);
    collect_from(&mut heap, &[object]);
    s.assert_survived(&heap);
    assert_eq!(heap.syntax_data(object), Some(data));
    heap.syntax.with_mut(|super::SyntaxTables { sets, .. }| {
        assert_eq!(sets.scopes(scopes), ribs[1..3]);
        assert_eq!(sets.scopes(pending), ribs[3..]);
        assert_eq!(sets.len(), 4);
        let newcomers = [Scope::rib(), Scope::rib()].map(|rib| sets.with(SetId::EMPTY, rib));
        assert_eq!(newcomers[0], dead, "the freed entry is the first used");
        assert!(![dead, scopes, pending].contains(&newcomers[1]));
    });
    assert_eq!(
        heap.documents.with(|table| table.location(data.source)),
        Some(at)
    );
    assert_eq!(heap.source_entries(), 1);
}

/// A collection that compacts the document tables gives a live syntax object
/// its location's new number, and leaves the half of its pending change's that
/// shares the word (`heap/block_syntax.rs`).
#[test]
fn a_compacting_collection_renumbers_the_live_syntax_objects() {
    let mut heap = Heap::new();
    let many = if cfg!(miri) { 70 } else { 70_000 };
    let pending = (0..many).fold(SetId::EMPTY, |_, _| {
        // One scope each: an id past 16 bits, and the sets below it die.
        (heap.syntax).with_mut(|tables| tables.sets.with(SetId::EMPTY, Scope::rib()))
    });
    let at = |line| crate::SourceLocation::new("s.scm", line, 1);
    let objects: Vec<_> = (1..=4)
        .map(|line| {
            heap.alloc_syntax_data(SyntaxData {
                datum: heap.intern_symbol("x"),
                home: TaggedValue::FALSE,
                scopes: SetId::EMPTY,
                pending,
                source: heap.documents.with_mut(|table| table.intern(&at(line))),
            })
        })
        .collect();
    let live = [objects[1], objects[3]];
    collect_from(&mut heap, &live);
    for (object, (source, line)) in live.into_iter().zip([(1, 2), (2, 4)]) {
        let data = heap.syntax_data(object).unwrap();
        assert_eq!((data.source.index(), data.pending), (source, pending));
        assert_eq!(
            heap.documents.with(|table| table.location(data.source)),
            Some(at(line))
        );
    }
    assert_eq!(heap.syntax.with(|tables| tables.sets.len()), 1);
}

/// The set of `scopes` in `heap`'s table of syntax objects' sets.
fn syntax_set_of(heap: &Heap, scopes: &[Scope]) -> SetId {
    heap.syntax.with_mut(|tables| {
        (scopes.iter()).fold(SetId::EMPTY, |set, &scope| tables.sets.with(set, scope))
    })
}

/// A syntax object of the name `x` with `scopes`.
fn syntax_x(heap: &Heap, scopes: &[Scope]) -> TaggedValue {
    heap.alloc_syntax_data(SyntaxData {
        datum: heap.intern_symbol("x"),
        home: TaggedValue::FALSE,
        scopes: syntax_set_of(heap, scopes),
        pending: SetId::EMPTY,
        source: SourceId::NONE,
    })
}

/// File a binder of `x` with `scopes` for `binding`.
fn bind_x(heap: &Heap, scopes: &[Scope], binding: TaggedValue) {
    let scopes = syntax_set_of(heap, scopes);
    (heap.syntax).with_mut(|super::SyntaxTables { sets, binders }| {
        let at = Address::of(sets, scopes, false).expect("a scope");
        assert_eq!(binders.file("x", at, binding), None);
    });
}

/// What `x` with `scopes` is bound to.
fn meaning_of_x(heap: &Heap, scopes: &[Scope]) -> Option<TaggedValue> {
    let scopes = syntax_set_of(heap, scopes);
    (heap.syntax).with(|super::SyntaxTables { sets, binders }| binders.resolve(sets, "x", scopes))
}

/// A binder of a syntax object's name, and what it is bound to, live while
/// something live carries its scope (#1640): here an object that only the
/// binder before holds. A binder whose scope nothing carries goes, with what
/// it is bound to: one that only its own marks would keep, too.
#[test]
fn a_binder_lives_while_its_scope_is_carried() {
    let mut heap = Heap::new();
    let mut s = Sentinels::new(&heap);
    let [first, second, lone] = [Scope::rib(), Scope::rib(), Scope::rib()];
    let inner = syntax_x(&heap, &[second]);
    bind_x(&heap, &[first], heap.alloc_pair(inner, TaggedValue::NULL));
    bind_x(&heap, &[second], s.object(&heap, "the second binder's"));
    let dead = [lone, Scope::lone_end()].map(|scope| {
        let word = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        bind_x(&heap, &[scope], word);
        word
    });
    let root = syntax_x(&heap, &[first]);
    collect_from(&mut heap, &[root]);
    s.assert_survived(&heap);
    for word in dead {
        super::sentinels::assert_freed(&heap, word, "what a dead binder is bound to");
    }
    let counts =
        |heap: &Heap| (heap.syntax).with(|tables| (tables.binders.len(), tables.sets.len()));
    assert_eq!(counts(&heap), (2, 2));
    collect_from(&mut heap, &[]);
    assert_eq!(counts(&heap), (0, 0));
}

/// A binder keeps the set of its marks, so that no other set takes its number:
/// a name with other marks would find it, and one with its own marks would not.
/// That does not keep another binder that is filed under one of these marks.
#[test]
fn a_binders_marks_stay_its_own() {
    let mut heap = Heap::new();
    let (rib, mark, later) = (Scope::rib(), Scope::lone_end(), Scope::rib());
    bind_x(&heap, &[mark, later], TaggedValue::TRUE);
    bind_x(&heap, &[mark], TaggedValue::FALSE);
    let root = syntax_x(&heap, &[rib, later]);
    collect_from(&mut heap, &[root]);
    assert_eq!(heap.syntax.with(|tables| tables.binders.len()), 1);
    for other in [Scope::lone_end(), Scope::lone_end(), Scope::lone_end()] {
        let mut scopes = [other, later];
        scopes.sort_by_key(|scope| scope.id());
        assert_eq!(meaning_of_x(&heap, &scopes), None);
    }
    assert_eq!(meaning_of_x(&heap, &[later]), None);
    assert_eq!(meaning_of_x(&heap, &[mark, later]), Some(TaggedValue::TRUE));
}

/// A heap's teardown drops the binders, which no marking comes before, with
/// what they are bound to: here a specifier whose namespace nothing else holds.
#[test]
fn a_teardown_drops_what_a_binder_is_bound_to() {
    let heap = new_shared_heap();
    let env = Rc::new(Environment::with_heap(&heap));
    let weak = Rc::downgrade(&env);
    {
        let heap = heap.borrow();
        let specifier = heap.alloc_environment_specifier(env, true);
        bind_x(&heap, &[Scope::rib()], specifier);
    }
    super::teardown(&heap);
    assert!(weak.upgrade().is_none());
    assert_eq!(heap.borrow().syntax.with(|tables| tables.binders.len()), 0);
}
