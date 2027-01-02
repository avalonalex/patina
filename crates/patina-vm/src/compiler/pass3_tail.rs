//! Pass 3 — Tail Position Marking
//!
//! Annotates every `App` node with `is_tail: bool`. An application is in tail
//! position when its result is directly returned from the enclosing lambda with
//! no further processing.
//!
//! Rules (R7RS §3.5 — proper tail calls):
//! - The last expression in a lambda body is in tail position.
//! - The last expression of a `Begin`, or of the body of a `Let`, is in tail
//!   position when the `Begin` or `Let` itself is in tail position.
//! - Both branches of an `If` are in tail position when the `If` is in tail
//!   position.
//! - `Define` value and `Set*` value are never in tail position.
//!
//! See VM_COMPILER.md §Pass 3.

use super::pass2_closure::{ClosedExpr, ClosedExprKind};
use patina_core::BindingLink;
use patina_core::core_expr::Symbol;
use patina_core::error::SourceLocation;
use patina_core::tagged_value::TaggedValue;
use std::collections::HashSet;

// ─────────────────────────────────────────────────────────────────────────────
// TailedExpr — output of Pass 3
// ─────────────────────────────────────────────────────────────────────────────

/// A tail-position-annotated expression with optional source location.
#[derive(Debug, Clone)]
pub struct TailedExpr {
    pub kind: TailedExprKind,
    pub source: Option<SourceLocation>,
}

impl Drop for TailedExpr {
    fn drop(&mut self) {
        // The drop glue that follows recurses into the children, a level of
        // the code at a time; where the stack has no room for that, they go
        // to a new segment (#617). A leaf, most of any tree, has none.
        let leaf = matches!(
            self.kind,
            TailedExprKind::Literal(_)
                | TailedExprKind::Quote(_)
                | TailedExprKind::Quasiquote
                | TailedExprKind::LocalRef { .. }
                | TailedExprKind::ClosureRef { .. }
                | TailedExprKind::SelfRef
                | TailedExprKind::GlobalRef { .. }
                | TailedExprKind::ReadLocalCell { .. }
                | TailedExprKind::ReadClosureCell { .. }
        );
        if !leaf && !patina_core::walk::has_stack_room() {
            let placeholder = TailedExprKind::Literal(TaggedValue::UNSPECIFIED);
            patina_core::walk::drop_deep(std::mem::replace(&mut self.kind, placeholder));
        }
    }
}

impl TailedExpr {
    fn with_source(kind: TailedExprKind, source: Option<SourceLocation>) -> Self {
        Self { kind, source }
    }
}

#[derive(Debug, Clone)]
pub enum TailedExprKind {
    Literal(TaggedValue),
    Quote(TaggedValue),
    /// A template `compile_with_qq_resolving` would have lowered; carried
    /// only so that codegen can refuse it (`compile` does not lower).
    Quasiquote,

    LocalRef(Symbol),
    ClosureRef {
        name: Symbol,
        slot: u16,
    },
    /// The procedure whose code this is.
    SelfRef,
    /// A global, by spelling or by the record linked (#837).
    GlobalRef {
        name: Symbol,
        link: Option<BindingLink>,
    },

    /// Read value out of a `MutableCell` held in a local register.
    ReadLocalCell(Symbol),
    /// Read value out of a `MutableCell` held in a closure slot.
    ReadClosureCell {
        name: Symbol,
        slot: u16,
    },

    Lambda(Box<TailedLambda>),

    If {
        test: Box<TailedExpr>,
        then: Box<TailedExpr>,
        else_: Box<TailedExpr>,
    },

    SetLocal {
        var: Symbol,
        value: Box<TailedExpr>,
    },
    /// `set!` through a `MutableCell` held in a local register.
    WriteLocalCell {
        var: Symbol,
        value: Box<TailedExpr>,
    },
    /// `set!` through a `MutableCell` held in a closure slot.
    WriteClosureCell {
        slot: u16,
        value: Box<TailedExpr>,
    },
    SetGlobal {
        var: Symbol,
        value: Box<TailedExpr>,
        link: Option<BindingLink>,
    },

    Begin(Vec<TailedExpr>),
    /// A `let`, compiled in place.
    Let(Box<TailedLet>),
    Define {
        name: Symbol,
        value: Box<TailedExpr>,
    },

    App {
        func: Box<TailedExpr>,
        args: Vec<TailedExpr>,
        /// True when this call is in tail position.
        is_tail: bool,
    },

    Apply {
        func: Box<TailedExpr>,
        args: Vec<TailedExpr>,
        is_tail: bool,
    },
}

#[derive(Debug, Clone)]
pub struct TailedLambda {
    pub params: Vec<Symbol>,
    pub rest_param: bool,
    pub capture_list: Vec<Symbol>,
    /// The variable that is this procedure, if it is one bound once.
    pub itself: Option<Symbol>,
    /// Parameters (and internal defines) that must be wrapped in `MutableCell` on entry.
    pub boxed_params: HashSet<Symbol>,
    pub body: Vec<TailedExpr>,
    pub node_id: super::pass1_analysis::NodeId,
    /// Names introduced by internal `define` forms, treated as local bindings.
    pub internal_defines: Vec<Symbol>,
}

/// A `let` whose variables are locals of the frame around it, as
/// [`ClosedLet`](super::pass2_closure::ClosedLet) has it.
#[derive(Debug, Clone)]
pub struct TailedLet {
    pub vars: Vec<Symbol>,
    pub inits: Vec<TailedExpr>,
    pub internal_defines: Vec<Symbol>,
    pub boxed: HashSet<Symbol>,
    pub body: Vec<TailedExpr>,
}

// ─────────────────────────────────────────────────────────────────────────────
// Pass entry
// ─────────────────────────────────────────────────────────────────────────────

pub struct Pass3Tail;

impl Pass3Tail {
    pub fn run(expr: &ClosedExpr) -> TailedExpr {
        // Top-level expressions are not in tail position (result discarded or
        // used by `Define`). Lambda bodies handle their own tail context.
        mark(expr, false)
    }
}

/// A sequence, whose last expression is in tail position if the sequence is.
fn mark_body(exprs: &[ClosedExpr], tail: bool) -> Vec<TailedExpr> {
    let last = exprs.len().saturating_sub(1);
    exprs
        .iter()
        .enumerate()
        .map(|(i, e)| mark(e, tail && i == last))
        .collect()
}

fn mark(expr: &ClosedExpr, tail: bool) -> TailedExpr {
    // Grown with the depth of the code (#617).
    patina_core::walk::ensure_sufficient_stack(|| mark_inner(expr, tail))
}

fn mark_inner(expr: &ClosedExpr, tail: bool) -> TailedExpr {
    let source = expr.source.clone();
    let kind = match &expr.kind {
        ClosedExprKind::Literal(v) => TailedExprKind::Literal(*v),
        ClosedExprKind::Quote(v) => TailedExprKind::Quote(*v),
        ClosedExprKind::Quasiquote => TailedExprKind::Quasiquote,
        ClosedExprKind::LocalRef(s) => TailedExprKind::LocalRef(s.clone()),
        ClosedExprKind::ClosureRef { name, slot } => TailedExprKind::ClosureRef {
            name: name.clone(),
            slot: *slot,
        },
        ClosedExprKind::SelfRef => TailedExprKind::SelfRef,
        ClosedExprKind::GlobalRef { name, link } => TailedExprKind::GlobalRef {
            name: name.clone(),
            link: *link,
        },

        ClosedExprKind::ReadLocalCell(s) => TailedExprKind::ReadLocalCell(s.clone()),
        ClosedExprKind::ReadClosureCell { name, slot } => TailedExprKind::ReadClosureCell {
            name: name.clone(),
            slot: *slot,
        },

        ClosedExprKind::Lambda(lam) => {
            // Each lambda body is its own tail context — the last expr is tail.
            let body = mark_body(&lam.body, true);
            TailedExprKind::Lambda(Box::new(TailedLambda {
                params: lam.params.clone(),
                rest_param: lam.rest_param,
                capture_list: lam.capture_list.clone(),
                itself: lam.itself.clone(),
                boxed_params: lam.boxed_params.clone(),
                body,
                node_id: lam.node_id,
                internal_defines: lam.internal_defines.clone(),
            }))
        }

        ClosedExprKind::If { test, then, else_ } => TailedExprKind::If {
            test: Box::new(mark(test, false)),
            then: Box::new(mark(then, tail)),
            else_: Box::new(mark(else_, tail)),
        },

        ClosedExprKind::SetLocal { var, value } => TailedExprKind::SetLocal {
            var: var.clone(),
            value: Box::new(mark(value, false)),
        },
        ClosedExprKind::WriteLocalCell { var, value } => TailedExprKind::WriteLocalCell {
            var: var.clone(),
            value: Box::new(mark(value, false)),
        },
        ClosedExprKind::WriteClosureCell { slot, value } => TailedExprKind::WriteClosureCell {
            slot: *slot,
            value: Box::new(mark(value, false)),
        },
        ClosedExprKind::SetGlobal { var, value, link } => TailedExprKind::SetGlobal {
            var: var.clone(),
            value: Box::new(mark(value, false)),
            link: *link,
        },

        ClosedExprKind::Begin(exprs) => TailedExprKind::Begin(mark_body(exprs, tail)),

        ClosedExprKind::Let(form) => TailedExprKind::Let(Box::new(TailedLet {
            vars: form.vars.clone(),
            inits: form.inits.iter().map(|e| mark(e, false)).collect(),
            internal_defines: form.internal_defines.clone(),
            boxed: form.boxed.clone(),
            body: mark_body(&form.body, tail),
        })),

        ClosedExprKind::Define { name, value } => TailedExprKind::Define {
            name: name.clone(),
            value: Box::new(mark(value, false)),
        },

        ClosedExprKind::App { func, args } => TailedExprKind::App {
            func: Box::new(mark(func, false)),
            args: args.iter().map(|a| mark(a, false)).collect(),
            is_tail: tail,
        },

        ClosedExprKind::Apply { func, args } => TailedExprKind::Apply {
            func: Box::new(mark(func, false)),
            args: args.iter().map(|a| mark(a, false)).collect(),
            is_tail: tail,
        },
    };
    TailedExpr::with_source(kind, source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::pass1_analysis::Pass1Analysis;
    use crate::compiler::pass2_closure::Pass2Closure;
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
                    .iter()
                    .map(|n| ScopedParam::simple(Rc::from(*n)))
                    .collect(),
            ),
            body,
            binding_scopes: std::rc::Rc::new(patina_core::ScopeSet::new()),
        })
    }

    fn pipeline(expr: &CoreExpr) -> TailedExpr {
        let info = Pass1Analysis::run(expr);
        let closed = Pass2Closure::run(expr, &info, &crate::compiler::no_literals());
        Pass3Tail::run(&closed)
    }

    #[test]
    fn tail_call_in_lambda_body() {
        let expr = lambda(vec![], vec![app(var("f"), vec![lit(1)])]);
        let tailed = pipeline(&expr);
        let TailedExprKind::Lambda(lam) = &tailed.kind else {
            panic!("expected Lambda");
        };
        let TailedExprKind::App { is_tail, .. } = &lam.body[0].kind else {
            panic!("expected App");
        };
        assert!(*is_tail);
    }

    #[test]
    fn non_tail_call_in_begin() {
        let expr = lambda(
            vec![],
            vec![CoreExpr::new(CoreExprKind::Begin(vec![
                app(var("f"), vec![lit(1)]),
                app(var("g"), vec![lit(2)]),
            ]))],
        );
        let tailed = pipeline(&expr);
        let TailedExprKind::Lambda(lam) = &tailed.kind else {
            panic!("expected Lambda");
        };
        let TailedExprKind::Begin(exprs) = &lam.body[0].kind else {
            panic!("expected Begin");
        };
        let TailedExprKind::App { is_tail: t0, .. } = &exprs[0].kind else {
            panic!("expected App at exprs[0]");
        };
        let TailedExprKind::App { is_tail: t1, .. } = &exprs[1].kind else {
            panic!("expected App at exprs[1]");
        };
        assert!(!t0);
        assert!(*t1);
    }

    #[test]
    fn if_branches_inherit_tail() {
        let if_expr = CoreExpr::new(CoreExprKind::If {
            test: Rc::new(CoreExpr::new(CoreExprKind::Literal(Lit::immediate(
                TaggedValue::TRUE,
            )))),
            then: Rc::new(app(var("f"), vec![])),
            else_: Rc::new(app(var("g"), vec![])),
        });
        let expr = lambda(vec![], vec![if_expr]);
        let tailed = pipeline(&expr);
        let TailedExprKind::Lambda(lam) = &tailed.kind else {
            panic!("expected Lambda");
        };
        let TailedExprKind::If { then, else_, .. } = &lam.body[0].kind else {
            panic!("expected If");
        };
        let TailedExprKind::App { is_tail: t1, .. } = &then.kind else {
            panic!("expected App in then-branch");
        };
        let TailedExprKind::App { is_tail: t2, .. } = &else_.kind else {
            panic!("expected App in else-branch");
        };
        assert!(*t1);
        assert!(*t2);
    }
}
