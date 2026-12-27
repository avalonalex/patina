//! Compile-time `CallPrimitive` emission tests (Track P P2).
//!
//! Verifies that pass 5 emits `CallPrimitive` exactly when the callee is a
//! `GlobalRef` that resolves to a registry primitive in the compile
//! environment — and keeps the generic `Call` path everywhere else.

use patina_core::core_expr::{CoreExpr, CoreExprKind, Formals, ScopedParam};
use patina_core::procedure::Arity;
use patina_core::tagged_value::TaggedValue;
use patina_core::{LinkTable, Lit};
use patina_vm::compiler::compile_with_qq_resolving;
use patina_vm::runtime::VmState;
use patina_vm::types::instruction::{ControlForm, Instruction, TestOp};
use std::rc::Rc;

fn var(name: &str) -> CoreExpr {
    CoreExpr::new(CoreExprKind::var(Rc::from(name), Default::default()))
}

fn lit(n: i64) -> CoreExpr {
    CoreExpr::new(CoreExprKind::Literal(Lit::immediate(TaggedValue::fixnum(
        n,
    ))))
}

fn app(func: CoreExpr, args: Vec<CoreExpr>) -> CoreExpr {
    CoreExpr::new(CoreExprKind::App {
        func: Rc::new(func),
        args,
    })
}

fn lambda(params: Vec<&str>, body: Vec<CoreExpr>) -> CoreExpr {
    CoreExpr::new(CoreExprKind::Lambda {
        params: Formals::Fixed(
            params
                .into_iter()
                .map(|p| ScopedParam::simple(Rc::from(p)))
                .collect(),
        ),
        body,
        binding_scopes: std::rc::Rc::new(patina_core::ScopeSet::new()),
    })
}

/// Compile `expr` against `state`'s globals and return every instruction
/// from the top-level and nested code objects, with the unit's link table,
/// which names their global operands.
fn compile_unit_in(state: &VmState, expr: &CoreExpr) -> (Vec<Instruction>, Rc<LinkTable>) {
    let env = state.global_env().clone();
    let heap = state.heap().clone();
    let literals = patina_core::LiteralPool::new(&heap.borrow());
    let (top, nested) =
        compile_with_qq_resolving(expr, &literals, &heap, &env, state.primitive_registry())
            .expect("compile error");
    let links = Rc::clone(&top.links);
    let mut instrs = top.body.instructions;
    for co in nested {
        instrs.extend(co.body.instructions);
    }
    (instrs, links)
}

/// Compile `expr` against `state`'s globals and return every instruction
/// from the top-level and nested code objects.
fn compile_all_in(state: &VmState, expr: &CoreExpr) -> Vec<Instruction> {
    compile_unit_in(state, expr).0
}

/// Compile `expr` against a fresh VM's globals (primitives installed).
fn compile_all_instructions(expr: &CoreExpr) -> Vec<Instruction> {
    let mut state = VmState::on_a_fresh_heap();
    state.install_primitives();
    compile_all_in(&state, expr)
}

/// Fresh VM state where `name` is bound the way the library loader binds it:
/// a `Procedure::Primitive` whose qualified name comes from `library`, not
/// from the registry entry.
fn state_with_library_binding(name: &'static str, arity: Arity, library: &[&str]) -> VmState {
    let mut state = VmState::on_a_fresh_heap();
    state.install_primitives();
    let heap = state.heap().clone();
    state.global_env().define_primitive(
        &heap,
        name,
        arity,
        library.iter().map(|s| s.to_string()).collect(),
    );
    state
}

fn count_call_prims(instrs: &[Instruction]) -> usize {
    instrs
        .iter()
        .filter(|i| matches!(i, Instruction::CallPrimitive { .. }))
        .count()
}

fn count_generic_calls(instrs: &[Instruction]) -> usize {
    instrs
        .iter()
        .filter(|i| matches!(i, Instruction::Call { .. } | Instruction::TailCall { .. }))
        .count()
}

#[test]
fn add_emits_call_primitive() {
    // The P2 property under test: no generic Call and no callee LoadGlobal.
    // (Which inline opcode the site gets is pinned by
    // two_arg_add_emits_inline_opcode.)
    let mut state = VmState::on_a_fresh_heap();
    state.install_primitives();
    let (instrs, links) = compile_unit_in(&state, &app(var("+"), vec![lit(1), lit(2)]));
    assert_eq!(count_generic_calls(&instrs), 0, "{instrs:?}");
    // The callee is never loaded — no LoadGlobal for "+".
    assert!(
        !instrs.iter().any(|i| matches!(
            i,
            Instruction::LoadGlobal { link, .. } if &**links.name(*link) == "+"
        )),
        "{instrs:?}"
    );
}

#[test]
fn tail_primitive_emits_call_primitive_and_return() {
    // (lambda (p) (car p)) — body in tail position. Since P3 the body is the
    // inline Car opcode followed by Return; no generic TailCall.
    let expr = lambda(vec!["p"], vec![app(var("car"), vec![var("p")])]);
    let instrs = compile_all_instructions(&expr);
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::Car { .. })),
        1,
        "{instrs:?}"
    );
    assert_eq!(count_generic_calls(&instrs), 0, "{instrs:?}");
}

#[test]
fn unknown_callee_keeps_generic_call() {
    let instrs = compile_all_instructions(&app(var("some-user-proc"), vec![lit(1)]));
    assert_eq!(count_call_prims(&instrs), 0, "{instrs:?}");
    assert_eq!(count_generic_calls(&instrs), 1, "{instrs:?}");
}

#[test]
fn control_primitives_are_excluded() {
    // In the real system `values` binds via the library loader as
    // patina.internal.control/values (see internal_control.rs), and the VM
    // intercepts that qualified name at call time. Bind it the same way here
    // and check the resolver refuses to emit CallPrimitive for it.
    let state =
        state_with_library_binding("values", Arity::Min(0), &["patina", "internal", "control"]);
    let instrs = compile_all_in(&state, &app(var("values"), vec![lit(1), lit(2)]));
    assert_eq!(count_call_prims(&instrs), 0, "{instrs:?}");
    assert_eq!(count_generic_calls(&instrs), 1, "{instrs:?}");
}

#[test]
fn lexically_bound_callee_keeps_generic_call() {
    // ((lambda (car) (car 5)) some-proc) — inner car is a parameter, not a
    // global; the call must go through the generic path.
    let inner = lambda(vec!["car"], vec![app(var("car"), vec![lit(5)])]);
    let instrs = compile_all_instructions(&app(inner, vec![var("some-user-proc")]));
    assert_eq!(count_call_prims(&instrs), 0, "{instrs:?}");
}

// ── Inline opcode emission (Track P P3) ──────────────────────────────────────

fn count_matching(instrs: &[Instruction], pred: fn(&Instruction) -> bool) -> usize {
    instrs.iter().filter(|i| pred(i)).count()
}

#[test]
fn two_arg_add_emits_inline_opcode() {
    let instrs = compile_all_instructions(&app(var("+"), vec![lit(1), lit(2)]));
    assert_eq!(
        count_matching(&instrs, |i| matches!(
            i,
            Instruction::Add { .. } | Instruction::AddImm { .. }
        )),
        1,
        "{instrs:?}"
    );
    assert_eq!(count_call_prims(&instrs), 0, "{instrs:?}");
}

#[test]
fn three_arg_add_stays_on_call_primitive() {
    let instrs = compile_all_instructions(&app(var("+"), vec![lit(1), lit(2), lit(3)]));
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::Add { .. })),
        0,
        "{instrs:?}"
    );
    assert_eq!(count_call_prims(&instrs), 1, "{instrs:?}");
}

#[test]
fn unary_car_emits_inline_opcode() {
    let expr = lambda(vec!["p"], vec![app(var("car"), vec![var("p")])]);
    let instrs = compile_all_instructions(&expr);
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::Car { .. })),
        1,
        "{instrs:?}"
    );
}

#[test]
fn vector_set_emits_inline_opcode() {
    let expr = app(var("vector-set!"), vec![var("some-vec"), lit(0), lit(9)]);
    let instrs = compile_all_instructions(&expr);
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::VectorSet { .. })),
        1,
        "{instrs:?}"
    );
}

#[test]
fn internal_library_alias_binding_emits_inline_opcode() {
    // In the real system the stdlib binds `<` via the library loader as
    // patina.internal.numbers/< (see internal_numbers.rs), which resolves to
    // the registry's scheme.base/< entry only through the short-name
    // fallback. The inline opcode must key on the registry's canonical name,
    // not the binding's alias — this is the exact shape every program that
    // imports (scheme base) sees.
    let state = state_with_library_binding("<", Arity::Min(2), &["patina", "internal", "numbers"]);
    let instrs = compile_all_in(&state, &app(var("<"), vec![lit(1), lit(2)]));
    assert_eq!(
        count_matching(&instrs, |i| matches!(
            i,
            Instruction::Test {
                test: TestOp::LtLiteral,
                ..
            }
        )),
        1,
        "{instrs:?}"
    );
    assert_eq!(count_call_prims(&instrs), 0, "{instrs:?}");
}

#[test]
fn not_emits_inline_opcode_via_library_binding() {
    // `not` moved from a Scheme definition (base/lists.scm) into the
    // registry; the stdlib binds it via the library loader as
    // patina.internal.predicates/not. It must compile to an inline
    // `Test`, not a generic closure call — this was 40% of tak's runtime
    // while `not` was Scheme-defined.
    let state = state_with_library_binding(
        "not",
        Arity::Exact(1),
        &["patina", "internal", "predicates"],
    );
    let instrs = compile_all_in(&state, &app(var("not"), vec![lit(1)]));
    assert_eq!(
        count_matching(&instrs, |i| matches!(
            i,
            Instruction::Test {
                test: TestOp::Not,
                ..
            }
        )),
        1,
        "{instrs:?}"
    );
    assert_eq!(count_call_prims(&instrs), 0, "{instrs:?}");
    assert_eq!(count_generic_calls(&instrs), 0, "{instrs:?}");
}

#[test]
fn every_inline_test_is_named_by_its_primitive() {
    // Of two registers, and with a literal where the instruction can hold it.
    for (name, test, literal) in [
        ("<", TestOp::Lt, Some(TestOp::LtLiteral)),
        (">", TestOp::Gt, Some(TestOp::GtLiteral)),
        ("<=", TestOp::Le, Some(TestOp::LeLiteral)),
        (">=", TestOp::Ge, Some(TestOp::GeLiteral)),
        ("=", TestOp::NumEq, Some(TestOp::NumEqLiteral)),
        ("eq?", TestOp::Eq, None),
    ] {
        let tests = |right: CoreExpr| {
            let instrs = compile_all_instructions(&lambda(
                vec!["x", "y"],
                vec![app(var(name), vec![var("x"), right])],
            ));
            let test = instrs.iter().find_map(|i| match *i {
                Instruction::Test { test, a, b, .. } => Some((test, a, b as i16)),
                _ => None,
            });
            test.unwrap_or_else(|| panic!("no test for {name}: {instrs:?}"))
        };
        assert_eq!(tests(var("y")), (test, 0, 1), "{name}");
        for n in [0, 1, -1, 32767, -32768, 32768, -32769] {
            // One that is not held is in a register, the first free one.
            let held = literal.filter(|_| i16::try_from(n).is_ok());
            let (found, a, b) = tests(lit(n));
            assert_eq!((found, a), (held.unwrap_or(test), 0), "({name} x {n})");
            if held.is_some() {
                assert_eq!(i64::from(b), n, "({name} x {n})");
            }
        }
    }
    for (name, test) in [
        ("not", TestOp::Not),
        ("null?", TestOp::NullP),
        ("pair?", TestOp::PairP),
        ("vector?", TestOp::VectorP),
        ("symbol?", TestOp::SymbolP),
        ("zero?", TestOp::ZeroP),
    ] {
        let instrs =
            compile_all_instructions(&lambda(vec!["x"], vec![app(var(name), vec![var("x")])]));
        assert!(
            (instrs.iter())
                .any(|i| matches!(*i, Instruction::Test { test: t, a: 0, .. } if t == test)),
            "{name}: {instrs:?}"
        );
    }
}

#[test]
fn cxr_composition_emits_inline_opcode_via_library_binding() {
    // The car/cdr compositions are one opcode, which holds the steps from
    // the first taken, 1 for `car`, under a 1 that ends them (#1425).
    for (name, steps) in [("cadr", 0b110), ("cddr", 0b100), ("caaddr", 0b11100)] {
        let state =
            state_with_library_binding(name, Arity::Exact(1), &["patina", "internal", "lists"]);
        let instrs = compile_all_in(&state, &app(var(name), vec![lit(1)]));
        assert!(
            (instrs.iter()).any(|i| matches!(*i, Instruction::Cxr { path, .. } if path == steps)),
            "{name}: {instrs:?}"
        );
        assert_eq!(count_call_prims(&instrs), 0, "{instrs:?}");
        assert_eq!(count_generic_calls(&instrs), 0, "{instrs:?}");
    }
}

#[test]
fn wrong_arity_car_stays_on_call_primitive() {
    // (car x y) is an arity error — it must reach the handler to raise it.
    let instrs = compile_all_instructions(&app(var("car"), vec![lit(1), lit(2)]));
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::Car { .. })),
        0,
        "{instrs:?}"
    );
    assert_eq!(count_call_prims(&instrs), 1, "{instrs:?}");
}

// ── Operand and branch fusion (Track P P5) ───────────────────────────────────

fn if_(test: CoreExpr, then: CoreExpr, else_: CoreExpr) -> CoreExpr {
    CoreExpr::new(CoreExprKind::If {
        test: Rc::new(test),
        then: Rc::new(then),
        else_: Rc::new(else_),
    })
}

#[test]
fn local_operands_read_in_place() {
    // `(lambda (x y) (< y x))`: both operands are locals, so the inline `<`
    // reads the parameter registers directly — no staging Moves at all.
    let instrs = compile_all_instructions(&lambda(
        vec!["x", "y"],
        vec![app(var("<"), vec![var("y"), var("x")])],
    ));
    assert_eq!(
        count_matching(&instrs, |i| matches!(
            i,
            Instruction::Test {
                test: TestOp::Lt,
                a: 1,
                b: 0,
                ..
            }
        )),
        1,
        "{instrs:?}"
    );
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::Move { .. })),
        0,
        "{instrs:?}"
    );
}

#[test]
fn literal_right_operand_absorbed() {
    // `(- x 1)` absorbs the literal: SubImm, and no LoadImmediate remains.
    let instrs = compile_all_instructions(&lambda(
        vec!["x"],
        vec![app(var("-"), vec![var("x"), lit(1)])],
    ));
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::SubImm { .. })),
        1,
        "{instrs:?}"
    );
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::LoadImmediate { .. })),
        0,
        "{instrs:?}"
    );
}

#[test]
fn literal_left_operand_stays_registered() {
    // `(- 1 x)`: subtraction order must survive the deopt path exactly, so
    // a left literal is materialized and the register form is emitted.
    let instrs = compile_all_instructions(&lambda(
        vec!["x"],
        vec![app(var("-"), vec![lit(1), var("x")])],
    ));
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::Sub { .. })),
        1,
        "{instrs:?}"
    );
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::SubImm { .. })),
        0,
        "{instrs:?}"
    );
}

#[test]
fn not_condition_fuses_into_branch() {
    // `(if (not (< y x)) x y)` fuses the Not into TestJumpUnless; the plain
    // JumpUnless stays right behind it as the deopt/slow-path landing.
    let instrs = compile_all_instructions(&lambda(
        vec!["x", "y"],
        vec![if_(
            app(var("not"), vec![app(var("<"), vec![var("y"), var("x")])]),
            var("x"),
            var("y"),
        )],
    ));
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::TestJumpUnless { .. })),
        1,
        "{instrs:?}"
    );
    assert_eq!(
        count_matching(&instrs, |i| matches!(
            i,
            Instruction::Test {
                test: TestOp::Not,
                ..
            }
        )),
        0,
        "{instrs:?}"
    );
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::JumpUnless { .. })),
        1,
        "{instrs:?}"
    );
}

#[test]
fn effectful_arg_falls_back_to_staged_temps() {
    // `(+ x (begin (set! x 99) 1))`: a non-atomic argument forces the whole
    // call back onto staged temps so left-to-right evaluation order (and
    // the value of x the add sees) is unchanged from the unoptimized form.
    let set_x = CoreExpr::new(CoreExprKind::set(
        Rc::from("x"),
        Default::default(),
        Rc::new(lit(99)),
    ));
    let instrs = compile_all_instructions(&lambda(
        vec!["x"],
        vec![app(
            var("+"),
            vec![
                var("x"),
                CoreExpr::new(CoreExprKind::Begin(vec![set_x, lit(1)])),
            ],
        )],
    ));
    // x is a mutated local, so it lives in a cell: its staged read must
    // come BEFORE the begin's cell write, and the Add must consume that
    // staged temp (register form — the literal is not absorbed either).
    let read_at = instrs
        .iter()
        .position(|i| matches!(i, Instruction::ReadCell { .. }))
        .expect("staged ReadCell");
    let write_at = instrs
        .iter()
        .position(|i| matches!(i, Instruction::WriteCell { .. }))
        .expect("WriteCell for set!");
    assert!(read_at < write_at, "{instrs:?}");
    let Some(Instruction::ReadCell { dst: staged, .. }) = instrs.get(read_at) else {
        unreachable!()
    };
    assert!(
        instrs
            .iter()
            .any(|i| matches!(i, Instruction::Add { a, .. } if a == staged)),
        "{instrs:?}"
    );
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::AddImm { .. })),
        0,
        "{instrs:?}"
    );
}

#[test]
fn every_fusable_predicate_fuses_into_its_branch() {
    // One fused branch per predicate kind, each still trailed by the kept
    // `JumpUnless` that the slow and deopt paths fall through to.
    for (pred, args) in [
        ("null?", vec![var("x")]),
        ("pair?", vec![var("x")]),
        ("vector?", vec![var("x")]),
        ("eq?", vec![var("x"), var("y")]),
        ("<", vec![var("x"), var("y")]),
        ("=", vec![var("x"), var("y")]),
    ] {
        let instrs = compile_all_instructions(&lambda(
            vec!["x", "y"],
            vec![if_(app(var(pred), args), lit(1), lit(0))],
        ));
        assert_eq!(
            count_matching(&instrs, |i| matches!(i, Instruction::TestJumpUnless { .. })),
            1,
            "{pred}: {instrs:?}"
        );
        assert_eq!(
            count_matching(&instrs, |i| matches!(i, Instruction::JumpUnless { .. })),
            1,
            "{pred} must keep its landing: {instrs:?}"
        );
    }
}

#[test]
fn non_branch_predicate_use_stays_unfused() {
    // The predicate's value is returned, not branched on — nothing to fuse.
    let instrs =
        compile_all_instructions(&lambda(vec!["x"], vec![app(var("null?"), vec![var("x")])]));
    assert_eq!(
        count_matching(&instrs, |i| matches!(
            i,
            Instruction::Test {
                test: TestOp::NullP,
                ..
            }
        )),
        1,
        "{instrs:?}"
    );
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::TestJumpUnless { .. })),
        0,
        "{instrs:?}"
    );
}

// ── Control forms with a sequence of their own (#442) ────────────────────────
//
// A head-position `call-with-values` or `dynamic-wind` compiles to the form's
// instruction sequence where its operator is *bound* to the form's procedure
// when the site is compiled, behind a `JumpUnlessShadowed` guard. Until #442
// it was where the operator was *spelled* so, whatever it was bound to.

fn thunk(body: CoreExpr) -> CoreExpr {
    lambda(vec![], vec![body])
}

/// A fresh VM where both forms are bound as the library loader binds them.
fn state_with_control_forms() -> VmState {
    let state = state_with_library_binding(
        "call-with-values",
        Arity::Exact(2),
        &["patina", "internal", "control"],
    );
    state.global_env().define_primitive(
        state.heap(),
        "dynamic-wind",
        Arity::Exact(3),
        vec!["patina".into(), "internal".into(), "control".into()],
    );
    state
}

fn cwv_call(operator: &str) -> CoreExpr {
    app(var(operator), vec![thunk(lit(1)), var("list")])
}

fn dw_call(operator: &str) -> CoreExpr {
    app(
        var(operator),
        vec![thunk(lit(0)), thunk(lit(1)), thunk(lit(2))],
    )
}

fn guarded(instrs: &[Instruction], form: ControlForm) -> usize {
    instrs
        .iter()
        .filter(|i| matches!(i, Instruction::JumpUnlessShadowed { form: f, .. } if *f == form))
        .count()
}

#[test]
fn control_forms_compile_to_their_sequence() {
    let state = state_with_control_forms();
    let instrs = compile_all_in(&state, &cwv_call("call-with-values"));
    assert_eq!(
        guarded(&instrs, ControlForm::CallWithValues),
        1,
        "{instrs:?}"
    );
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::CallWithValues { .. })),
        1,
        "{instrs:?}"
    );
    let instrs = compile_all_in(&state, &dw_call("dynamic-wind"));
    assert_eq!(guarded(&instrs, ControlForm::DynamicWind), 1, "{instrs:?}");
    assert_eq!(
        count_matching(&instrs, |i| matches!(i, Instruction::PushWind { .. })),
        1,
        "{instrs:?}"
    );
}

#[test]
fn control_forms_follow_the_binding_under_another_name() {
    // What a renamed import looks like to the compiler: a primitive under
    // another name (an early-bound template reference, since #837, is a
    // linked operand instead, tested by `vm_callprimitive.rs`'s
    // `an_early_bound_primitive_keeps_its_fast_path`).
    let state = state_with_control_forms();
    let cwv = state
        .global_env()
        .get(state.heap(), "call-with-values")
        .unwrap();
    let dw = state
        .global_env()
        .get(state.heap(), "dynamic-wind")
        .unwrap();
    state
        .global_env()
        .define(state.heap(), "receive-values", cwv);
    state.global_env().define(state.heap(), "wind", dw);
    let instrs = compile_all_in(&state, &cwv_call("receive-values"));
    assert_eq!(
        guarded(&instrs, ControlForm::CallWithValues),
        1,
        "{instrs:?}"
    );
    let instrs = compile_all_in(&state, &dw_call("wind"));
    assert_eq!(guarded(&instrs, ControlForm::DynamicWind), 1, "{instrs:?}");
}

#[test]
fn control_forms_spelled_so_but_bound_elsewhere_are_ordinary_calls() {
    // The program's own definitions: the name is the form's, the binding is
    // not, so the site calls what it is bound to.
    let state = state_with_control_forms();
    let list = state.global_env().get(state.heap(), "list").unwrap();
    state
        .global_env()
        .define(state.heap(), "call-with-values", list);
    state
        .global_env()
        .define(state.heap(), "dynamic-wind", list);
    for expr in [cwv_call("call-with-values"), dw_call("dynamic-wind")] {
        let instrs = compile_all_in(&state, &expr);
        assert_eq!(
            count_matching(&instrs, |i| matches!(
                i,
                Instruction::JumpUnlessShadowed { .. }
            )),
            0,
            "{instrs:?}"
        );
    }
}

#[test]
fn control_forms_at_another_arity_are_ordinary_calls() {
    // The sequence is for the form's own argument count; any other is the
    // procedure's to reject, with its own arity error.
    let state = state_with_control_forms();
    let instrs = compile_all_in(&state, &app(var("call-with-values"), vec![thunk(lit(1))]));
    assert_eq!(
        guarded(&instrs, ControlForm::CallWithValues),
        0,
        "{instrs:?}"
    );
    assert_eq!(count_generic_calls(&instrs), 1, "{instrs:?}");
}
