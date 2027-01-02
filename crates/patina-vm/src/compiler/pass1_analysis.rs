//! Pass 1 — Analysis
//!
//! Three results of one tree walk:
//!
//! **1a. NodeId assignment** — assigns a monotonic `NodeId` to every `Lambda`
//! node that becomes a procedure (pre-order). This id is the key into
//! `AnalysisInfo::lambdas`, so later passes can look up per-lambda metadata
//! without re-walking the tree. The operator of a [`LetForm`] becomes none.
//!
//! **1b. Free variables** — for each such lambda, the variables referenced
//! but not bound within it.
//!
//! **1c. Assigned variables** — how often each `set!` target and internal
//! definition of the unit is assigned, and which of them are procedures bound
//! once (`AnalysisInfo::is_procedure`). Names are unique by now
//! (`alpha_rename`), so one map answers for every scope.
//!
//! Output: `AnalysisInfo` consumed by Pass 2.
//!
//! See VM_COMPILER.md §Pass 1.

use crate::compiler::for_each_define;
use patina_core::core_expr::{CoreExpr, CoreExprKind, Formals, ScopedParam, Symbol};
use std::collections::{HashMap, HashSet};

/// Stable id for a `Lambda` node. Assigned in pre-order during Pass 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub u32);

/// Per-lambda analysis results.
#[derive(Debug, Clone, Default)]
pub struct LambdaInfo {
    /// Free variables of this lambda, in the order in which the unit first
    /// refers to them.
    /// Does not include free vars of nested lambdas — those are separate entries.
    pub free_vars: Vec<Symbol>,
}

/// The complete output of Pass 1.
#[derive(Debug, Default)]
pub struct AnalysisInfo {
    /// Per-lambda results, keyed by `NodeId`.
    pub lambdas: HashMap<NodeId, LambdaInfo>,
    /// Every variable the unit assigns, with the number of places that do:
    /// the `set!` targets, and what a `define` names, which is assigned after
    /// its body's frame exists (`letrec*`).
    pub assigned: HashMap<Symbol, u32>,
    /// The variables a statement of their own scope's body makes a `lambda`,
    /// before anything in that body refers to them.
    made_first: HashSet<Symbol>,
    /// The variables that were referred to, each with how many were before it.
    met: HashMap<Symbol, usize>,
}

impl AnalysisInfo {
    /// Whether the local variable `name` is a procedure that is bound once
    /// (#1410): one place assigns it, a statement of its scope's body, the
    /// value is a `lambda`, and nothing refers to it before, in a closure or
    /// out of one.
    ///
    /// So nothing can see it without its procedure, or with another one, and
    /// it needs no box: its register is written there, and closures made
    /// later take the procedure itself. One thing differs, and only where a
    /// continuation enters its body again before that statement: a closure
    /// from the first time through keeps the procedure of the first time,
    /// where a box would have given it the second's. The two are made of the
    /// same code over the same variables, so only `eq?` tells them apart.
    pub fn is_procedure(&self, name: &Symbol) -> bool {
        self.made_first.contains(name) && self.assigned.get(name) == Some(&1)
    }

    /// Whether the variable `name`, a local one, is kept in a box.
    pub fn is_boxed(&self, name: &Symbol) -> bool {
        self.assigned.contains_key(name) && !self.is_procedure(name)
    }

    fn meet(&mut self, name: &Symbol) {
        let before = self.met.len();
        self.met.entry(name.clone()).or_insert(before);
    }

    fn assign(&mut self, name: &Symbol) {
        *self.assigned.entry(name.clone()).or_default() += 1;
    }
}

/// `((lambda (x …) body …) a …)`, a call of a `lambda` where it is written,
/// with an argument for each parameter: `let` and all that expands to it.
///
/// It is compiled in place (#1410): its variables are registers of the frame
/// around it, and no closure is made or called. A count of arguments that is
/// wrong stays a call, which reports it, and so does a rest parameter.
pub(super) struct LetForm<'e> {
    pub(super) vars: &'e [ScopedParam],
    pub(super) inits: &'e [CoreExpr],
    pub(super) body: &'e [CoreExpr],
}

impl<'e> LetForm<'e> {
    /// The form the call of `func` with `args` is, if it is one. Passes 1
    /// and 2 both ask, and number the lambdas in it alike: the
    /// initialisers', then the body's.
    pub(super) fn of(func: &'e CoreExpr, args: &'e [CoreExpr]) -> Option<Self> {
        match &func.kind {
            CoreExprKind::Lambda {
                params: Formals::Fixed(vars),
                body,
                ..
            } if vars.len() == args.len() && !body.is_empty() => Some(LetForm {
                vars,
                inits: args,
                body,
            }),
            _ => None,
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Implementation
// ─────────────────────────────────────────────────────────────────────────────

pub struct Pass1Analysis;

impl Pass1Analysis {
    pub fn run(expr: &CoreExpr) -> AnalysisInfo {
        let mut info = AnalysisInfo::default();
        let mut counter = 0u32;
        collect(expr, &mut counter, &mut info);
        info
    }
}

/// Recursively walk `expr`, and return the variables it refers to and does
/// not bind.
fn collect(expr: &CoreExpr, counter: &mut u32, info: &mut AnalysisInfo) -> HashSet<Symbol> {
    // Grown with the depth of the code (#617).
    patina_core::walk::ensure_sufficient_stack(|| collect_inner(expr, counter, info))
}

fn collect_inner(expr: &CoreExpr, counter: &mut u32, info: &mut AnalysisInfo) -> HashSet<Symbol> {
    match &expr.kind {
        CoreExprKind::Literal(_) | CoreExprKind::Quote(_) | CoreExprKind::Quasiquote(_) => {
            HashSet::new()
        }

        // A linked reference is a global the desugarer bound (#837): it is
        // no free variable of any lambda, and its spelling cannot collide
        // with a local, which `alpha_rename` renamed uniquely.
        CoreExprKind::Var {
            link: Some(_),
            name: _,
            scopes: _,
        } => HashSet::new(),

        CoreExprKind::Var {
            name,
            link: None,
            scopes: _,
        } => {
            info.meet(name);
            HashSet::from([name.clone()])
        }

        // A linked assignment marks nothing mutated, as a linked reference
        // is free in nothing.
        CoreExprKind::Set {
            value,
            link: Some(_),
            var: _,
            scopes: _,
        } => collect(value, counter, info),

        CoreExprKind::Set {
            var,
            value,
            link: None,
            scopes: _,
        } => {
            info.assign(var);
            info.meet(var);
            let mut refs = collect(value, counter, info);
            refs.insert(var.clone());
            refs
        }

        CoreExprKind::Lambda { params, body, .. } => {
            let node_id = NodeId(*counter);
            *counter += 1;
            let refs = collect_body(&formals_names(params), body, counter, info);
            // In an order, so that the slots and registers are the same each
            // time. It is not that of the names, which are made up: they are
            // others each time, and with the other expander.
            let mut free_vars: Vec<Symbol> = refs.iter().cloned().collect();
            free_vars.sort_unstable_by_key(|name| info.met[name]);
            info.lambdas.insert(node_id, LambdaInfo { free_vars });
            // They may be free in the lambdas around this one too.
            refs
        }

        CoreExprKind::If { test, then, else_ } => {
            let mut refs = collect(test, counter, info);
            refs.extend(collect(then, counter, info));
            refs.extend(collect(else_, counter, info));
            refs
        }

        CoreExprKind::Begin(exprs) => collect_all(exprs, counter, info),

        // The name is no reference. It is assigned wherever the definition
        // stands: one that is no statement of a body, as a branch of an `if`,
        // may define again a variable that a statement made.
        CoreExprKind::Define { name, value, .. } => {
            info.assign(name);
            collect(value, counter, info)
        }

        CoreExprKind::App { func, args } => {
            if let Some(form) = LetForm::of(func, args) {
                let mut refs = collect_all(form.inits, counter, info);
                let vars: Vec<Symbol> = form.vars.iter().map(|p| p.name.clone()).collect();
                refs.extend(collect_body(&vars, form.body, counter, info));
                return refs;
            }
            let mut refs = collect(func, counter, info);
            refs.extend(collect_all(args, counter, info));
            refs
        }

        CoreExprKind::Apply { func, args } => {
            let mut refs = collect(func, counter, info);
            refs.extend(collect_all(args, counter, info));
            refs
        }

        CoreExprKind::Import { .. } | CoreExprKind::Expand { .. } => HashSet::new(),
    }
}

fn collect_all(exprs: &[CoreExpr], counter: &mut u32, info: &mut AnalysisInfo) -> HashSet<Symbol> {
    let mut refs = HashSet::new();
    for e in exprs {
        refs.extend(collect(e, counter, info));
    }
    refs
}

/// The variables `body` refers to that are neither `vars`, which its lambda
/// binds, nor its own definitions, which are marked as assigned.
fn collect_body(
    vars: &[Symbol],
    body: &[CoreExpr],
    counter: &mut u32,
    info: &mut AnalysisInfo,
) -> HashSet<Symbol> {
    let mut refs = HashSet::new();
    let mut made = HashSet::new();
    collect_statements(body, counter, info, &mut refs, &mut made);
    let mut bind = |name: &Symbol, info: &mut AnalysisInfo| {
        refs.remove(name);
        if made.remove(name) {
            info.made_first.insert(name.clone());
        }
    };
    for name in vars {
        bind(name, info);
    }
    for name in internal_defines(body) {
        bind(&name, info);
    }
    refs
}

/// Add to `refs` what a body's statements refer to, one after the other, and
/// to `made` each variable that one of them makes a `lambda` while none
/// before it has referred to it. Such a variable may be another scope's.
fn collect_statements(
    statements: &[CoreExpr],
    counter: &mut u32,
    info: &mut AnalysisInfo,
    refs: &mut HashSet<Symbol>,
    made: &mut HashSet<Symbol>,
) {
    for statement in statements {
        let (name, value) = match &statement.kind {
            CoreExprKind::Begin(inner) => {
                // Grown with the depth of the code (#617).
                patina_core::walk::ensure_sufficient_stack(|| {
                    collect_statements(inner, counter, info, refs, made)
                });
                continue;
            }
            CoreExprKind::Set {
                var,
                value,
                link: None,
                ..
            } => (Some(var), Some(value)),
            CoreExprKind::Define { name, value, .. } => (Some(name), Some(value)),
            _ => (None, None),
        };
        if let (Some(name), Some(value)) = (name, value)
            && matches!(value.kind, CoreExprKind::Lambda { .. })
            && !refs.contains(name)
        {
            made.insert(name.clone());
        }
        refs.extend(collect(statement, counter, info));
    }
}

/// The names a lambda's body defines, through `Begin` at any depth, each of
/// them once: a body that defines a name twice has one variable of it, which
/// gets one register and one box (#1580).
///
/// Shares `for_each_define` with `alpha_rename`, which renames these same
/// definitions: the two must agree on which definitions a body has, and when
/// they did not, one nested deeper than this scan reached was renamed to a
/// local here and allocated as a global there.
pub(super) fn internal_defines(body: &[CoreExpr]) -> Vec<Symbol> {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    for_each_define(body, &mut |name, _| {
        if seen.insert(name.clone()) {
            names.push(name.clone());
        }
    });
    names
}

/// Extract all parameter names from a `Formals`.
fn formals_names(params: &Formals) -> Vec<Symbol> {
    match params {
        Formals::Fixed(ps) => ps.iter().map(|p| p.name.clone()).collect(),
        Formals::Variadic(p) => vec![p.name.clone()],
        Formals::Mixed { fixed, rest } => {
            let mut names: Vec<Symbol> = fixed.iter().map(|p| p.name.clone()).collect();
            names.push(rest.name.clone());
            names
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn literal_has_no_free_vars() {
        let info = Pass1Analysis::run(&lit(42));
        assert!(info.lambdas.is_empty());
        assert!(info.assigned.is_empty());
    }

    #[test]
    fn lambda_with_no_captures() {
        // (lambda (x) x)  — x is bound, no free vars
        let expr = lambda(vec!["x"], vec![var("x")]);
        let info = Pass1Analysis::run(&expr);
        assert_eq!(info.lambdas.len(), 1);
        let entry = info.lambdas.values().next().unwrap();
        assert!(entry.free_vars.is_empty());
    }

    #[test]
    fn lambda_captures_free_var() {
        // (lambda (x) (+ x y))  — y is free
        let plus = var("+");
        let body = CoreExpr::new(CoreExprKind::App {
            func: Rc::new(plus),
            args: vec![var("x"), var("y")],
        });
        let expr = lambda(vec!["x"], vec![body]);
        let info = Pass1Analysis::run(&expr);
        let entry = info.lambdas.values().next().unwrap();
        assert!(entry.free_vars.contains(&Rc::from("y")));
        assert!(!entry.free_vars.contains(&Rc::from("x")));
        // + is also free (not a bound param)
        assert!(entry.free_vars.contains(&Rc::from("+")));
    }

    #[test]
    fn nested_lambda_free_vars() {
        // (lambda (x) (lambda (y) (+ x y)))
        // inner: x and + are free (y is bound)
        // outer: + is free (x is bound)
        let plus = var("+");
        let inner_app = CoreExpr::new(CoreExprKind::App {
            func: Rc::new(plus),
            args: vec![var("x"), var("y")],
        });
        let inner = lambda(vec!["y"], vec![inner_app]);
        let outer = lambda(vec!["x"], vec![inner]);
        let info = Pass1Analysis::run(&outer);
        assert_eq!(info.lambdas.len(), 2);
        // Find outer (NodeId 0) and inner (NodeId 1)
        let outer_info = &info.lambdas[&NodeId(0)];
        let inner_info = &info.lambdas[&NodeId(1)];
        // outer: only + is free
        assert!(outer_info.free_vars.contains(&Rc::from("+")));
        assert!(!outer_info.free_vars.contains(&Rc::from("x")));
        // inner: x and + are free
        assert!(inner_info.free_vars.contains(&Rc::from("x")));
        assert!(inner_info.free_vars.contains(&Rc::from("+")));
        assert!(!inner_info.free_vars.contains(&Rc::from("y")));
    }

    #[test]
    fn set_detected_as_mutated() {
        // (lambda (x) (set! x 1) x)
        let set_x = CoreExpr::new(CoreExprKind::set(
            Rc::from("x"),
            Default::default(),
            Rc::new(lit(1)),
        ));
        let expr = lambda(vec!["x"], vec![set_x, var("x")]);
        let info = Pass1Analysis::run(&expr);
        assert!(info.assigned.contains_key(&Rc::from("x")));
    }

    #[test]
    fn triple_nested_set_detected() {
        // (lambda (log) (lambda () (lambda () (set! log 1) log)))
        // log should be mutated and captured across three lambda levels.
        let set_log = CoreExpr::new(CoreExprKind::set(
            Rc::from("log"),
            Default::default(),
            Rc::new(lit(1)),
        ));
        let inner = lambda(vec![], vec![set_log, var("log")]);
        let mid = lambda(vec![], vec![inner]);
        let outer = lambda(vec!["log"], vec![mid]);
        let info = Pass1Analysis::run(&outer);

        assert!(info.assigned.contains_key(&Rc::from("log")));

        // outer = NodeId(0), mid = NodeId(1), inner = NodeId(2)
        let mid_info = &info.lambdas[&NodeId(1)];
        let inner_info = &info.lambdas[&NodeId(2)];

        // mid captures log (it's free in mid)
        assert!(
            mid_info.free_vars.contains(&Rc::from("log")),
            "mid should have log as free var"
        );

        // inner captures log (it's free in inner)
        assert!(
            inner_info.free_vars.contains(&Rc::from("log")),
            "inner should have log as free var"
        );
    }

    /// A `let` is no procedure: its operator gets no id, and what is free in
    /// it is what its initialisers and its body leave unbound.
    #[test]
    fn a_let_is_numbered_as_no_lambda() {
        // (lambda (a) ((lambda (x) (lambda () x b)) (lambda () a)))
        let form = CoreExpr::new(CoreExprKind::App {
            func: Rc::new(lambda(
                vec!["x"],
                vec![lambda(vec![], vec![var("x"), var("b")])],
            )),
            args: vec![lambda(vec![], vec![var("a")])],
        });
        let info = Pass1Analysis::run(&lambda(vec!["a"], vec![form]));
        let free = |id| {
            let names = &info.lambdas[&NodeId(id)].free_vars;
            names.iter().map(|n| n.to_string()).collect::<Vec<_>>()
        };
        assert_eq!(info.lambdas.len(), 3);
        assert_eq!(free(0), ["b"]);
        assert_eq!(free(1), ["a"], "the initialiser's comes before the body's");
        assert_eq!(free(2), ["x", "b"], "in the order of the references");
    }
}
