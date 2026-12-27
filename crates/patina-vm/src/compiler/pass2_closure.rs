//! Pass 2 — Closure Conversion
//!
//! Transforms `CoreExpr` into `ClosedExpr` by making all free-variable
//! captures explicit and boxing mutable captured variables.
//!
//! ## Capture list
//!
//! Every `ClosedLambda` carries `capture_list: Vec<Symbol>` — the variables
//! that must be snapshotted when `MakeClosure` runs. Slot `i` in the closure's
//! `free_vars` array corresponds to `capture_list[i]`.
//!
//! ## MutableCell boxing
//!
//! Every local variable the unit assigns, by a `set!` or as an internal
//! definition, is held in a `MutableCell`. A closure that captured one has to
//! see the assignments made since, and so does a continuation re-entered
//! after them: a capture copies the frame's registers, and a variable kept in
//! one would go back to what it was. So a register that holds a variable is
//! written once, where the variable is bound.
//!
//! The exception is a procedure bound once (`AnalysisInfo::is_procedure`,
//! #1410): a named `let`'s, a `do` loop's, a local `define`'s. Its register is
//! written where its `lambda` is, and its own code, which captures it no more,
//! finds it as the closure its frame runs (`SelfRef`).
//!
//! Boxing protocol:
//! - **Binding site**: emit `AllocCell(name)` to heap-allocate the cell and
//!   store the initial value, once every variable of the scope has its value
//!   (`pass5_codegen::gen_bindings`).
//! - **Read**: emit `ReadCell(LocalRef(name))` or `ReadCell(ClosureRef(slot))`.
//! - **Write (`set!`)**: emit `WriteCell(LocalRef|ClosureRef, value)`.
//!
//! ## `let` in place
//!
//! A call of a `lambda` where it is written (`LetForm`) becomes a `Let`: its
//! variables are locals of the frame around it, and nothing is captured for
//! it (#1410).
//!
//! See VM_COMPILER.md §Pass 2.

use super::LinkedOperand;
use super::pass1_analysis::{AnalysisInfo, LetForm, NodeId, internal_defines};
use patina_core::LiteralPool;
use patina_core::core_expr::{CoreExpr, CoreExprKind, Formals, Symbol};
use patina_core::error::SourceLocation;
use patina_core::tagged_value::TaggedValue;
use std::collections::HashSet;

// ─────────────────────────────────────────────────────────────────────────────
// ClosedExpr — output IR of Pass 2
// ─────────────────────────────────────────────────────────────────────────────

/// A closure-converted expression with optional source location.
#[derive(Debug, Clone)]
pub struct ClosedExpr {
    pub kind: ClosedExprKind,
    pub source: Option<SourceLocation>,
}

impl Drop for ClosedExpr {
    fn drop(&mut self) {
        // The drop glue that follows recurses into the children, a level of
        // the code at a time; where the stack has no room for that, they go
        // to a new segment (#617). A leaf, most of any tree, has none.
        let leaf = matches!(
            self.kind,
            ClosedExprKind::Literal(_)
                | ClosedExprKind::Quote(_)
                | ClosedExprKind::Quasiquote
                | ClosedExprKind::LocalRef { .. }
                | ClosedExprKind::ClosureRef { .. }
                | ClosedExprKind::SelfRef
                | ClosedExprKind::GlobalRef { .. }
                | ClosedExprKind::ReadLocalCell { .. }
                | ClosedExprKind::ReadClosureCell { .. }
        );
        if !leaf && !patina_core::walk::has_stack_room() {
            let placeholder = ClosedExprKind::Literal(TaggedValue::UNSPECIFIED);
            patina_core::walk::drop_deep(std::mem::replace(&mut self.kind, placeholder));
        }
    }
}

impl ClosedExpr {
    fn with_source(kind: ClosedExprKind, source: Option<SourceLocation>) -> Self {
        Self { kind, source }
    }
}

#[derive(Debug, Clone)]
pub enum ClosedExprKind {
    Literal(TaggedValue),
    Quote(TaggedValue),
    /// A template `compile_with_qq_resolving` would have lowered; carried
    /// only so that codegen can refuse it (`compile` does not lower).
    Quasiquote,

    /// Plain read of a local parameter register.
    LocalRef(Symbol),
    /// Plain read through a closure slot (non-boxed).
    ClosureRef {
        name: Symbol,
        slot: u16,
    },
    /// The procedure whose code this is, by the name it is bound to.
    SelfRef,
    /// Plain global lookup: by its spelling, or for a reference the
    /// desugarer linked, through the record it linked (#837).
    GlobalRef {
        name: Symbol,
        link: Option<LinkedOperand>,
    },

    /// Read value out of a `MutableCell` held in a local register.
    ReadLocalCell(Symbol),
    /// Read value out of a `MutableCell` held in a closure slot.
    ReadClosureCell {
        name: Symbol,
        slot: u16,
    },

    /// Closure-converted lambda.
    Lambda(Box<ClosedLambda>),

    If {
        test: Box<ClosedExpr>,
        then: Box<ClosedExpr>,
        else_: Box<ClosedExpr>,
    },

    /// Where a procedure bound once is made.
    SetLocal {
        var: Symbol,
        value: Box<ClosedExpr>,
    },
    /// `set!` through a `MutableCell` held in a local register.
    WriteLocalCell {
        var: Symbol,
        value: Box<ClosedExpr>,
    },
    /// `set!` through a `MutableCell` held in a closure slot.
    WriteClosureCell {
        slot: u16,
        value: Box<ClosedExpr>,
    },
    /// `set!` on a global, linked as `GlobalRef` is (#837).
    SetGlobal {
        var: Symbol,
        value: Box<ClosedExpr>,
        link: Option<LinkedOperand>,
    },

    Begin(Vec<ClosedExpr>),
    /// A `let`, compiled in place.
    Let(Box<ClosedLet>),
    Define {
        name: Symbol,
        value: Box<ClosedExpr>,
    },

    App {
        func: Box<ClosedExpr>,
        args: Vec<ClosedExpr>,
    },
    Apply {
        func: Box<ClosedExpr>,
        args: Vec<ClosedExpr>,
    },
}

/// A closure-converted lambda.
#[derive(Debug, Clone)]
pub struct ClosedLambda {
    /// Parameters in declaration order.
    pub params: Vec<Symbol>,
    /// Whether the last parameter is a variadic rest parameter.
    pub rest_param: bool,
    /// Variables captured from the enclosing scope, in slot order.
    /// Slot `i` → `capture_list[i]`.
    pub capture_list: Vec<Symbol>,
    /// The variable that is this procedure, if it is one bound once; it is
    /// not in `capture_list`.
    pub itself: Option<Symbol>,
    /// Parameters (and internal defines) that must be boxed (wrapped in `MutableCell`)
    /// on entry because they are assigned.
    pub boxed_params: HashSet<Symbol>,
    /// Body after closure conversion.
    pub body: Vec<ClosedExpr>,
    /// Monotonic id assigned by Pass 1.
    pub node_id: NodeId,
    /// Names introduced by internal `define` forms, treated as local bindings.
    pub internal_defines: Vec<Symbol>,
}

/// A `let` whose variables are locals of the frame around it.
#[derive(Debug, Clone)]
pub struct ClosedLet {
    /// The variables, in declaration order, with what each starts as.
    pub vars: Vec<Symbol>,
    pub inits: Vec<ClosedExpr>,
    /// Names introduced by internal `define` forms of the body, and by
    /// `letrec` for a procedure bound once.
    pub internal_defines: Vec<Symbol>,
    /// The variables and internal defines that are boxed.
    pub boxed: HashSet<Symbol>,
    /// Body after closure conversion, never empty.
    pub body: Vec<ClosedExpr>,
}

// ─────────────────────────────────────────────────────────────────────────────
// Variable resolution
// ─────────────────────────────────────────────────────────────────────────────

/// Where a variable currently lives, and whether it is boxed.
#[derive(Debug, Clone)]
enum VarLoc {
    /// Plain local register (not boxed).
    Local,
    /// Local register holding a `MutableCell`.
    LocalBoxed,
    /// The closure the frame runs.
    Itself,
    /// Closure slot (not boxed).
    Closure(u16),
    /// Closure slot holding a `MutableCell`.
    ClosureBoxed(u16),
    /// Global.
    Global,
}

struct Ctx<'a> {
    analysis: &'a AnalysisInfo,
    /// The compilation's literal pool, whose words this pass copies into the
    /// tree the later passes compile (#705).
    literals: &'a LiteralPool,
    counter: u32,
    scopes: Vec<Vec<(Symbol, VarLoc)>>,
}

impl<'a> Ctx<'a> {
    fn new(analysis: &'a AnalysisInfo, literals: &'a LiteralPool) -> Self {
        Self {
            analysis,
            literals,
            counter: 0,
            scopes: vec![],
        }
    }

    fn next_node_id(&mut self) -> NodeId {
        let id = NodeId(self.counter);
        self.counter += 1;
        id
    }

    fn lookup(&self, name: &Symbol) -> VarLoc {
        for scope in self.scopes.iter().rev() {
            for (n, loc) in scope.iter().rev() {
                if n == name {
                    return loc.clone();
                }
            }
        }
        VarLoc::Global
    }

    /// Convert `body` in the scope of `vars` and of its own `defines`, and
    /// say which of them are boxed.
    fn convert_scope(
        &mut self,
        vars: &[Symbol],
        defines: &[Symbol],
        body: &[CoreExpr],
    ) -> (HashSet<Symbol>, Vec<ClosedExpr>) {
        let mut boxed = HashSet::new();
        let mut locals = Vec::with_capacity(vars.len() + defines.len());
        for name in vars.iter().chain(defines) {
            let loc = if self.analysis.is_boxed(name) {
                boxed.insert(name.clone());
                VarLoc::LocalBoxed
            } else {
                VarLoc::Local
            };
            locals.push((name.clone(), loc));
        }
        self.scopes.push(locals);
        let body = body.iter().map(|e| convert(e, self)).collect();
        self.scopes.pop();
        (boxed, body)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Pass entry
// ─────────────────────────────────────────────────────────────────────────────

pub struct Pass2Closure;

impl Pass2Closure {
    pub fn run(expr: &CoreExpr, analysis: &AnalysisInfo, literals: &LiteralPool) -> ClosedExpr {
        let mut ctx = Ctx::new(analysis, literals);
        convert(expr, &mut ctx)
    }
}

fn convert(expr: &CoreExpr, ctx: &mut Ctx<'_>) -> ClosedExpr {
    // Grown with the depth of the code (#617).
    patina_core::walk::ensure_sufficient_stack(|| convert_inner(expr, ctx))
}

fn convert_inner(expr: &CoreExpr, ctx: &mut Ctx<'_>) -> ClosedExpr {
    let source = expr.source.clone();
    let kind = match &expr.kind {
        CoreExprKind::Literal(v) => ClosedExprKind::Literal(ctx.literals.word(*v)),
        CoreExprKind::Quote(v) => ClosedExprKind::Quote(ctx.literals.word(*v)),
        CoreExprKind::Quasiquote(_) => ClosedExprKind::Quasiquote,

        // A linked reference is always a global, through the record the
        // desugarer linked, which `ctx.lookup` must not resolve by name
        // (#837). The pool roots the record until the unit's table does.
        // The operand keeps what linked it, early binding or relinking.
        CoreExprKind::Var {
            name,
            link: Some(link),
            scopes: _,
        } => ClosedExprKind::GlobalRef {
            name: name.clone(),
            link: Some(LinkedOperand::of(ctx.literals, *link)),
        },

        CoreExprKind::Var {
            name,
            link: None,
            scopes: _,
        } => match ctx.lookup(name) {
            VarLoc::Local => ClosedExprKind::LocalRef(name.clone()),
            VarLoc::LocalBoxed => ClosedExprKind::ReadLocalCell(name.clone()),
            VarLoc::Itself => ClosedExprKind::SelfRef,
            VarLoc::Closure(slot) => ClosedExprKind::ClosureRef {
                name: name.clone(),
                slot,
            },
            VarLoc::ClosureBoxed(slot) => ClosedExprKind::ReadClosureCell {
                name: name.clone(),
                slot,
            },
            VarLoc::Global => ClosedExprKind::GlobalRef {
                name: name.clone(),
                link: None,
            },
        },

        // As a linked reference, above.
        CoreExprKind::Set {
            var,
            value,
            link: Some(link),
            scopes: _,
        } => ClosedExprKind::SetGlobal {
            var: var.clone(),
            value: Box::new(convert(value, ctx)),
            link: Some(LinkedOperand::of(ctx.literals, *link)),
        },

        CoreExprKind::Set {
            var,
            value,
            link: None,
            scopes: _,
        } => {
            let converted_val = convert_value_of(var, value, ctx);
            match ctx.lookup(var) {
                VarLoc::Local => ClosedExprKind::SetLocal {
                    var: var.clone(),
                    value: Box::new(converted_val),
                },
                VarLoc::LocalBoxed => ClosedExprKind::WriteLocalCell {
                    var: var.clone(),
                    value: Box::new(converted_val),
                },
                VarLoc::Closure(_) | VarLoc::Itself => ClosedExprKind::SetGlobal {
                    // An assigned variable is boxed wherever a closure has
                    // it, so this cannot happen, and is no worse for it.
                    var: var.clone(),
                    value: Box::new(converted_val),
                    link: None,
                },
                VarLoc::ClosureBoxed(slot) => ClosedExprKind::WriteClosureCell {
                    slot,
                    value: Box::new(converted_val),
                },
                VarLoc::Global => ClosedExprKind::SetGlobal {
                    var: var.clone(),
                    value: Box::new(converted_val),
                    link: None,
                },
            }
        }

        CoreExprKind::Lambda { params, body, .. } => convert_lambda(params, body, None, ctx),

        CoreExprKind::If { test, then, else_ } => ClosedExprKind::If {
            test: Box::new(convert(test, ctx)),
            then: Box::new(convert(then, ctx)),
            else_: Box::new(convert(else_, ctx)),
        },

        CoreExprKind::Begin(exprs) => {
            ClosedExprKind::Begin(exprs.iter().map(|e| convert(e, ctx)).collect())
        }

        CoreExprKind::Define { name, value, .. } => {
            let converted_val = convert_value_of(name, value, ctx);
            match ctx.lookup(name) {
                VarLoc::Local => ClosedExprKind::SetLocal {
                    var: name.clone(),
                    value: Box::new(converted_val),
                },
                VarLoc::LocalBoxed => ClosedExprKind::WriteLocalCell {
                    var: name.clone(),
                    value: Box::new(converted_val),
                },
                _ => ClosedExprKind::Define {
                    name: name.clone(),
                    value: Box::new(converted_val),
                },
            }
        }

        CoreExprKind::App { func, args } => match LetForm::of(func, args) {
            Some(form) => {
                // Outside the variables' scope, and first, as pass 1 went.
                let mut internal_defines = internal_defines(form.body);
                let mut vars = Vec::with_capacity(form.vars.len());
                let mut inits = Vec::with_capacity(form.vars.len());
                for (var, init) in form.vars.iter().zip(form.inits) {
                    let constant =
                        matches!(init.kind, CoreExprKind::Literal(_) | CoreExprKind::Quote(_));
                    if constant && ctx.analysis.is_procedure(&var.name) {
                        // `letrec`'s placeholder, which nothing reads: the
                        // variable is a definition of the body.
                        internal_defines.push(var.name.clone());
                    } else {
                        vars.push(var.name.clone());
                        inits.push(convert(init, ctx));
                    }
                }
                let (boxed, body) = ctx.convert_scope(&vars, &internal_defines, form.body);
                ClosedExprKind::Let(Box::new(ClosedLet {
                    vars,
                    inits,
                    internal_defines,
                    boxed,
                    body,
                }))
            }
            None => ClosedExprKind::App {
                func: Box::new(convert(func, ctx)),
                args: args.iter().map(|a| convert(a, ctx)).collect(),
            },
        },

        CoreExprKind::Apply { func, args } => ClosedExprKind::Apply {
            func: Box::new(convert(func, ctx)),
            args: args.iter().map(|a| convert(a, ctx)).collect(),
        },

        CoreExprKind::Import { .. } | CoreExprKind::Expand { .. } => {
            unreachable!("compile_pipeline validates executable IR before closure conversion")
        }
    };
    ClosedExpr::with_source(kind, source)
}

/// The value `value` that the variable `name` is assigned. Where that is a
/// procedure bound once, the `lambda` is told its name.
fn convert_value_of(name: &Symbol, value: &CoreExpr, ctx: &mut Ctx<'_>) -> ClosedExpr {
    match &value.kind {
        CoreExprKind::Lambda { params, body, .. } if ctx.analysis.is_procedure(name) => {
            let kind = convert_lambda(params, body, Some(name), ctx);
            ClosedExpr::with_source(kind, value.source.clone())
        }
        _ => convert(value, ctx),
    }
}

/// Convert a `lambda`; `itself` is the variable it is, if a procedure bound
/// once.
fn convert_lambda(
    params: &Formals,
    body: &[CoreExpr],
    itself: Option<&Symbol>,
    ctx: &mut Ctx<'_>,
) -> ClosedExprKind {
    let node_id = ctx.next_node_id();

    let lambda_info = ctx.analysis.lambdas.get(&node_id);

    // Capture list from Pass 1, filtered to only variables that are
    // actually in an enclosing local/closure scope. Variables that
    // resolve to Global are looked up dynamically via LoadGlobal and
    // must NOT be snapshotted into the closure's free-var array
    // (they may not be defined yet at closure creation time).
    let raw_free_vars: Vec<Symbol> = lambda_info.map(|i| i.free_vars.clone()).unwrap_or_default();
    let capture_list: Vec<Symbol> = raw_free_vars
        .into_iter()
        .filter(|name| itself != Some(name) && !matches!(ctx.lookup(name), VarLoc::Global))
        .collect();

    // Build closure slot locs: slot `i` → Closure(i), or
    // ClosureBoxed(i) for a variable kept in a box.
    let analysis = ctx.analysis;
    let closure_locs: Vec<(Symbol, VarLoc)> = capture_list
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let loc = if analysis.is_boxed(name) {
                VarLoc::ClosureBoxed(i as u16)
            } else {
                VarLoc::Closure(i as u16)
            };
            (name.clone(), loc)
        })
        .chain(itself.map(|name| (name.clone(), VarLoc::Itself)))
        .collect();

    let (param_names, rest_param) = flatten_formals(params);
    let internal_defines = internal_defines(body);

    // Scope chain: closure slots (outer) then params + internal defines (inner, shadow).
    ctx.scopes.push(closure_locs);
    let (boxed_params, converted_body) = ctx.convert_scope(&param_names, &internal_defines, body);
    ctx.scopes.pop();

    ClosedExprKind::Lambda(Box::new(ClosedLambda {
        params: param_names,
        rest_param,
        capture_list,
        itself: itself.cloned(),
        boxed_params,
        body: converted_body,
        node_id,
        internal_defines,
    }))
}

fn flatten_formals(params: &Formals) -> (Vec<Symbol>, bool) {
    match params {
        Formals::Fixed(ps) => (ps.iter().map(|p| p.name.clone()).collect(), false),
        Formals::Variadic(p) => (vec![p.name.clone()], true),
        Formals::Mixed { fixed, rest } => {
            let mut names: Vec<Symbol> = fixed.iter().map(|p| p.name.clone()).collect();
            names.push(rest.name.clone());
            (names, true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::pass1_analysis::Pass1Analysis;
    use patina_core::Lit;
    use patina_core::core_expr::{CoreExpr, CoreExprKind, Formals, ScopedParam};
    use patina_core::tagged_value::TaggedValue;
    use std::rc::Rc;

    fn var(name: &str) -> CoreExpr {
        CoreExpr::new(CoreExprKind::var(Rc::from(name), Default::default()))
    }

    fn lit(n: i64) -> CoreExpr {
        CoreExpr::new(CoreExprKind::Literal(Lit::immediate(TaggedValue::fixnum(
            n,
        ))))
    }

    fn lambda(params: Vec<&str>, body: Vec<CoreExpr>) -> CoreExpr {
        CoreExpr::new(CoreExprKind::Lambda {
            params: Formals::Fixed(
                params
                    .iter()
                    .map(|n| ScopedParam::simple(Rc::from(*n)))
                    .collect(),
            ),
            body,
            binding_scopes: std::rc::Rc::new(patina_core::ScopeSet::new()),
        })
    }

    #[test]
    fn literal_converts() {
        let expr = lit(7);
        let info = Pass1Analysis::run(&expr);
        let closed = Pass2Closure::run(&expr, &info, &crate::compiler::no_literals());
        assert!(matches!(closed.kind, ClosedExprKind::Literal(_)));
    }

    #[test]
    fn local_ref_resolved() {
        let expr = lambda(vec!["x"], vec![var("x")]);
        let info = Pass1Analysis::run(&expr);
        let closed = Pass2Closure::run(&expr, &info, &crate::compiler::no_literals());
        let ClosedExprKind::Lambda(lam) = &closed.kind else {
            panic!("expected Lambda")
        };
        assert!(matches!(&lam.body[0].kind, ClosedExprKind::LocalRef(n) if n.as_ref() == "x"));
        assert!(lam.capture_list.is_empty());
    }

    #[test]
    fn unbound_free_var_stays_global_not_captured() {
        let expr = lambda(vec!["x"], vec![var("y")]);
        let info = Pass1Analysis::run(&expr);
        let closed = Pass2Closure::run(&expr, &info, &crate::compiler::no_literals());
        let ClosedExprKind::Lambda(lam) = &closed.kind else {
            panic!("expected Lambda")
        };
        assert!(
            lam.capture_list.is_empty(),
            "global var must not be captured"
        );
        assert!(
            matches!(&lam.body[0].kind, ClosedExprKind::GlobalRef { name, link: None } if name.as_ref() == "y")
        );
    }

    #[test]
    fn unresolved_var_becomes_global_ref() {
        let info = Pass1Analysis::run(&var("foo"));
        let closed = Pass2Closure::run(&var("foo"), &info, &crate::compiler::no_literals());
        assert!(
            matches!(&closed.kind, ClosedExprKind::GlobalRef { name, link: None } if name.as_ref() == "foo")
        );
    }

    #[test]
    fn nested_lambda_capture_list() {
        let inner = lambda(vec!["y"], vec![var("x")]);
        let outer = lambda(vec!["x"], vec![inner]);
        let info = Pass1Analysis::run(&outer);
        let closed = Pass2Closure::run(&outer, &info, &crate::compiler::no_literals());
        let ClosedExprKind::Lambda(outer_lam) = &closed.kind else {
            panic!("expected Lambda (outer)")
        };
        assert!(outer_lam.capture_list.is_empty());
        let ClosedExprKind::Lambda(inner_lam) = &outer_lam.body[0].kind else {
            panic!("expected Lambda (inner)")
        };
        assert!(inner_lam.capture_list.contains(&Rc::<str>::from("x")));
        assert!(matches!(
            &inner_lam.body[0].kind,
            ClosedExprKind::ClosureRef { .. }
        ));
    }

    #[test]
    fn mutated_captured_param_is_boxed() {
        let set_x = CoreExpr::new(CoreExprKind::set(
            Rc::from("x"),
            Default::default(),
            Rc::new(lit(1)),
        ));
        let inner = lambda(vec![], vec![var("x")]);
        let outer = lambda(vec!["x"], vec![set_x, inner]);
        let info = Pass1Analysis::run(&outer);
        let closed = Pass2Closure::run(&outer, &info, &crate::compiler::no_literals());
        let ClosedExprKind::Lambda(outer_lam) = &closed.kind else {
            panic!("expected Lambda")
        };
        assert!(outer_lam.boxed_params.contains(&Rc::<str>::from("x")));
        assert!(matches!(
            &outer_lam.body[0].kind,
            ClosedExprKind::WriteLocalCell { .. }
        ));
    }

    #[test]
    fn triple_nested_capture_through_middle() {
        let set_x = CoreExpr::new(CoreExprKind::set(
            Rc::from("x"),
            Default::default(),
            Rc::new(lit(1)),
        ));
        let inner = lambda(vec![], vec![set_x]);
        let mid = lambda(vec![], vec![inner]);
        let outer = lambda(vec!["x"], vec![mid]);

        let info = Pass1Analysis::run(&outer);
        let closed = Pass2Closure::run(&outer, &info, &crate::compiler::no_literals());

        let ClosedExprKind::Lambda(outer_lam) = &closed.kind else {
            panic!("expected Lambda");
        };
        assert!(
            outer_lam.boxed_params.contains(&Rc::<str>::from("x")),
            "x should be in outer's boxed_params"
        );

        let ClosedExprKind::Lambda(mid_lam) = &outer_lam.body[0].kind else {
            panic!("expected Lambda for mid, got {:?}", outer_lam.body[0]);
        };
        assert!(
            !mid_lam.capture_list.is_empty(),
            "mid should capture x, but capture_list is empty"
        );
        assert_eq!(
            mid_lam.capture_list[0].as_ref(),
            "x",
            "mid should capture x"
        );
    }

    #[test]
    fn body_thunk_with_app_captures_indirect_free_var() {
        let set_x = CoreExpr::new(CoreExprKind::set(
            Rc::from("x"),
            Default::default(),
            Rc::new(lit(1)),
        ));
        let lam1 = lambda(vec![], vec![lit(0)]);
        let lam2 = lambda(vec![], vec![set_x]);
        let lam3 = lambda(vec![], vec![var("x")]);
        let app = CoreExpr::new(CoreExprKind::App {
            func: Rc::new(var("f")),
            args: vec![lam1, lam2, lam3],
        });
        let body_thunk = lambda(vec![], vec![app]);
        let outer = lambda(vec!["x"], vec![body_thunk]);

        let info = Pass1Analysis::run(&outer);
        let closed = Pass2Closure::run(&outer, &info, &crate::compiler::no_literals());

        let ClosedExprKind::Lambda(outer_lam) = &closed.kind else {
            panic!("expected outer Lambda");
        };
        assert!(
            outer_lam.boxed_params.contains(&Rc::<str>::from("x")),
            "x should be in outer's boxed_params"
        );

        let ClosedExprKind::Lambda(body_lam) = &outer_lam.body[0].kind else {
            panic!("expected body_thunk Lambda, got {:?}", outer_lam.body[0]);
        };
        assert!(
            body_lam.capture_list.contains(&Rc::<str>::from("x")),
            "body_thunk should capture x (has capture_list: {:?})",
            body_lam.capture_list
        );
    }
}
