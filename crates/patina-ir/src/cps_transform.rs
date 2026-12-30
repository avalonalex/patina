//! CPS Transformation - Convert CoreExpr to CpsExpr
//!
//! This module implements the CPS (Continuation-Passing Style) transformation
//! that converts direct-style `CoreExpr` into continuation-passing `CpsExpr`.
//!
//! # Algorithm
//!
//! The transformation uses the standard approach from Appel's "Compiling with
//! Continuations" with some modifications for Scheme semantics.
//!
//! ## Key Concepts
//!
//! - **Meta-continuation**: During transformation, we track "what to do with the
//!   result" as a Rust closure, not a CPS expression. This produces cleaner output.
//!
//! - **Administrative redexes**: The naive CPS transform produces many unnecessary
//!   `let-cont` bindings. We avoid these by using smart constructors.
//!
//! - **Tail position**: Expressions in tail position use the current continuation
//!   directly rather than creating a new one.
//!
//! # Example
//!
//! ```text
//! ;; Direct style
//! (+ (f x) (g y))
//!
//! ;; CPS transformed
//! (let-cont ((k1 (v1)
//!              (let-cont ((k2 (v2)
//!                          ((prim +) v1 v2 k)))
//!                (g y k2))))
//!   (f x k1))
//! ```
//!
//! Here `k` is the continuation passed in from the enclosing context.

use patina_core::TaggedValue;
use patina_core::core_expr::CoreExprKind;
use patina_core::cps_expr::{ContVar, CpsExpr, CpsExprKind, CpsParam, LambdaShape};
use patina_core::error::SourceLocation;
use patina_core::scope::ScopeSet;
use patina_core::{CoreExpr, Formals, LiteralPool, Symbol};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

/// CPS Transformer state
pub struct CpsTransformer<'a> {
    /// The literal pool of the compilation being transformed, through which
    /// each literal's word is copied into the `CpsExpr` (#705). The
    /// `CpsExpr` is traced only once a run holds it, so the pool roots those
    /// words until the run that evaluates it returns, or, for a `Step::Eval`,
    /// until its retirement ends (#869).
    literals: &'a LiteralPool,
    /// Counter for generating unique names
    gensym_counter: AtomicU64,
    /// `binding_scopes` of the lambda body being transformed, empty at top
    /// level. A `Define` written in source carries no scopes of its own; the
    /// transform stamps it with these, so it reaches the runtime bound at
    /// the scopes it stands in — the rule `application.rs` applies to a
    /// source-written parameter. Saved and restored around each lambda body,
    /// since bodies nest.
    body_scopes: std::cell::RefCell<Rc<ScopeSet>>,
}

/// The definitions of a lambda's `body`, through `Begin` at any depth, that
/// something in it can come before: a reference, a call, or the definition's
/// own value. Definitions of literals and procedures run nothing, so a body
/// that has only those in front has none. A parameter of the name is in the
/// frame already, and such a definition gives it another value.
fn defined_after_something_runs(body: &[CoreExpr], params: &Formals) -> Vec<(Symbol, ScopeSet)> {
    fn walk(exprs: &[CoreExpr], ran: &mut bool, found: &mut Vec<(Symbol, ScopeSet)>) {
        for expr in exprs {
            match &expr.kind {
                CoreExprKind::Define {
                    name,
                    scopes,
                    value,
                } => {
                    *ran |= !matches!(
                        value.kind,
                        CoreExprKind::Literal(_)
                            | CoreExprKind::Quote(_)
                            | CoreExprKind::Lambda { .. }
                    );
                    if *ran {
                        found.push((name.clone(), scopes.clone()));
                    }
                }
                // Grown with the depth of the code (#617).
                CoreExprKind::Begin(inner) => {
                    patina_core::walk::ensure_sufficient_stack(|| walk(inner, ran, found))
                }
                _ => *ran = true,
            }
        }
    }
    let mut found = Vec::new();
    walk(body, &mut false, &mut found);
    if !found.is_empty() {
        let (fixed, rest) = match params {
            Formals::Fixed(fixed) => (&fixed[..], None),
            Formals::Variadic(rest) => (&[][..], Some(rest)),
            Formals::Mixed { fixed, rest } => (&fixed[..], Some(rest)),
        };
        found.retain(|(name, _)| fixed.iter().chain(rest).all(|param| param.name != *name));
    }
    found
}

impl<'a> CpsTransformer<'a> {
    /// A transformer for trees whose literals are `literals`' entries.
    pub fn new(literals: &'a LiteralPool) -> Self {
        Self {
            literals,
            gensym_counter: AtomicU64::new(0),
            body_scopes: std::cell::RefCell::new(Rc::new(ScopeSet::new())),
        }
    }

    /// Transform `body` with [`Self::body_scopes`] set to `binding_scopes`,
    /// restoring the enclosing body's scopes afterwards.
    ///
    /// The region of a definition is the whole body (R7RS §5.3.2), so a name
    /// that something can reach before its definition has run is defined as
    /// unspecified first. Otherwise a reference would read the variable of
    /// that name outside, and a `set!` change it (#1539).
    fn transform_lambda_body(
        &self,
        params: &Formals,
        body: &[CoreExpr],
        binding_scopes: &Rc<ScopeSet>,
        cont_param: &ContVar,
    ) -> CpsExpr {
        let saved = self.body_scopes.replace(binding_scopes.clone());
        let mut cps_body = self.transform_body(body, cont_param);
        for (name, scopes) in defined_after_something_runs(body, params).iter().rev() {
            cps_body = CpsExpr::new(CpsExprKind::Define {
                name: name.clone(),
                scopes: self.define_scopes(scopes),
                visible_by_name: scopes.is_empty(),
                value: CpsExpr::rc(CpsExprKind::Literal(TaggedValue::UNSPECIFIED)),
                cont: Rc::new(cps_body),
            });
        }
        self.body_scopes.replace(saved);
        cps_body
    }

    /// The scopes a `Define` binds at: its own when the defined identifier
    /// carries any (a macro introduced it), otherwise the enclosing body's —
    /// empty only at top level, where a define is a plain global. An
    /// internal define that reached the runtime with an empty set was not a
    /// narrow binding but a by-name one every macro-introduced reference of
    /// its spelling could capture (triage family 36's internal-define half).
    fn define_scopes(&self, scopes: &ScopeSet) -> ScopeSet {
        if scopes.is_empty() {
            (**self.body_scopes.borrow()).clone()
        } else {
            scopes.clone()
        }
    }

    /// Generate a unique symbol
    fn gensym(&self, prefix: &str) -> Symbol {
        let n = self.gensym_counter.fetch_add(1, Ordering::SeqCst);
        format!("{}_{}", prefix, n).into()
    }

    /// A lambda node and the one shape every closure of it shares (#989).
    /// The continuation is named first, then the body transformed, then the
    /// formals, so gensym numbering is as it was before the shape.
    fn lambda_node(
        &self,
        params: &Formals,
        body: &[CoreExpr],
        binding_scopes: &Rc<ScopeSet>,
    ) -> CpsExprKind {
        let cont_param = self.gensym_cont();
        let cps_body = self.transform_lambda_body(params, body, binding_scopes, &cont_param);
        let (params, variadic) = self.transform_formals(params);
        CpsExprKind::Lambda(Rc::new(LambdaShape {
            params,
            variadic,
            cont_param,
            body: Rc::new(cps_body),
            // Preserve binding_scopes for hygiene
            binding_scopes: binding_scopes.clone(),
            charge: Default::default(),
        }))
    }

    /// Generate a unique continuation variable
    fn gensym_cont(&self) -> ContVar {
        self.gensym("k")
    }

    /// Generate a unique value variable
    fn gensym_var(&self) -> Symbol {
        self.gensym("v")
    }

    /// Transform a top-level expression
    ///
    /// The result is wrapped in a `Halt` to represent program termination.
    pub fn transform_toplevel(&self, expr: &CoreExpr) -> CpsExpr {
        // Top-level continuation just halts with the value
        let halt_cont = self.gensym_cont();
        let result_var = self.gensym_var();

        // Create: (let-cont ((halt_k (result) (halt result))) <transformed-expr>)
        CpsExpr::new(CpsExprKind::LetCont {
            name: halt_cont.clone(),
            param: result_var.clone(),
            cont_body: CpsExpr::rc(CpsExprKind::Halt(CpsExpr::rc(CpsExprKind::var(
                result_var,
                ScopeSet::new(),
            )))),
            body: Rc::new(self.transform(expr, &halt_cont)),
        })
    }

    /// Transform an expression with a given continuation
    ///
    /// The continuation `k` will receive the result of evaluating `expr`.
    pub fn transform(&self, expr: &CoreExpr, k: &ContVar) -> CpsExpr {
        // Grown with the depth of the code (#617).
        patina_core::walk::ensure_sufficient_stack(|| self.transform_inner(expr, k))
    }

    fn transform_inner(&self, expr: &CoreExpr, k: &ContVar) -> CpsExpr {
        let mut result = match &expr.kind {
            // ==================== Trivial expressions ====================
            // These don't need CPS transformation - just pass to continuation
            CoreExprKind::Literal(v) => CpsExpr::new(CpsExprKind::Continue {
                cont: k.clone(),
                value: CpsExpr::rc(CpsExprKind::Literal(self.literals.word(*v))),
            }),

            CoreExprKind::Var { .. } => CpsExpr::new(CpsExprKind::Continue {
                cont: k.clone(),
                value: Rc::new(self.transform_trivial(expr)),
            }),

            CoreExprKind::Quote(v) => CpsExpr::new(CpsExprKind::Continue {
                cont: k.clone(),
                value: CpsExpr::rc(CpsExprKind::Literal(self.literals.word(*v))),
            }),

            CoreExprKind::Lambda {
                params,
                body,
                binding_scopes,
            } => {
                // Transform: (lambda (x y) body)
                // Into: (k (lambda (x y k') body'))
                // where body' is body transformed with continuation k'
                CpsExpr::new(CpsExprKind::Continue {
                    cont: k.clone(),
                    value: CpsExpr::rc(self.lambda_node(params, body, binding_scopes)),
                })
            }

            // ==================== Serious expressions ====================
            CoreExprKind::If { test, then, else_ } => {
                // Transform: (if test then else)
                // Into: transform test, then branch on result

                // If test is trivial, we can inline it
                if self.is_trivial(test) {
                    let cps_test = self.transform_trivial(test);
                    let cps_then = self.transform(then, k);
                    let cps_else = self.transform(else_, k);

                    CpsExpr::new(CpsExprKind::If {
                        test: Rc::new(cps_test),
                        consequent: Rc::new(cps_then),
                        alternate: Rc::new(cps_else),
                    })
                } else {
                    // Need to evaluate test first. `test_var` is read by the
                    // `If` alone, as the continuation's whole body: the
                    // tree-walker branches on the value delivered to it
                    // without binding it (`eval_one_step`, #680).
                    let test_var = self.gensym_var();
                    let test_cont = self.gensym_cont();

                    let cps_then = self.transform(then, k);
                    let cps_else = self.transform(else_, k);

                    let if_expr = CpsExpr::new(CpsExprKind::If {
                        test: CpsExpr::rc(CpsExprKind::var(test_var.clone(), ScopeSet::new())),
                        consequent: Rc::new(cps_then),
                        alternate: Rc::new(cps_else),
                    });

                    CpsExpr::new(CpsExprKind::LetCont {
                        name: test_cont.clone(),
                        param: test_var,
                        cont_body: Rc::new(if_expr),
                        body: Rc::new(self.transform(test, &test_cont)),
                    })
                }
            }

            CoreExprKind::Begin(exprs) => self.transform_sequence(exprs, k),

            // A call of `call/cc` is an ordinary application: the evaluator
            // claims the primitive by its value when it is applied (#441).
            CoreExprKind::App { func, args } => {
                self.transform_app(func, args, k, expr.source.clone())
            }

            CoreExprKind::Apply { func, args } => {
                // Apply is like App but last arg is a list to splice
                // For now, transform similarly and let runtime handle it
                self.transform_apply(func, args, k, expr.source.clone())
            }

            CoreExprKind::Set {
                var,
                scopes,
                value,
                link,
            } => {
                // The record a linked assignment writes, copied out of the
                // form's pool, which roots it until the run that holds this
                // tree returns (#837, #869).
                let link = link.map(|link| self.literals.link(link));
                // Transform: (set! var value)
                // Into: evaluate value, do set!, continue with unspecified

                if self.is_trivial(value) {
                    let cps_value = self.transform_trivial(value);
                    CpsExpr::new(CpsExprKind::linked_set(
                        var.clone(),
                        scopes.clone(),
                        Rc::new(cps_value),
                        CpsExpr::rc(CpsExprKind::Continue {
                            cont: k.clone(),
                            value: CpsExpr::rc(CpsExprKind::Literal(TaggedValue::UNSPECIFIED)),
                        }),
                        link,
                    ))
                } else {
                    let val_var = self.gensym_var();
                    let val_cont = self.gensym_cont();

                    let set_expr = CpsExpr::new(CpsExprKind::linked_set(
                        var.clone(),
                        scopes.clone(),
                        CpsExpr::rc(CpsExprKind::var(val_var.clone(), ScopeSet::new())),
                        CpsExpr::rc(CpsExprKind::Continue {
                            cont: k.clone(),
                            value: CpsExpr::rc(CpsExprKind::Literal(TaggedValue::UNSPECIFIED)),
                        }),
                        link,
                    ));

                    CpsExpr::new(CpsExprKind::LetCont {
                        name: val_cont.clone(),
                        param: val_var,
                        cont_body: Rc::new(set_expr),
                        body: Rc::new(self.transform(value, &val_cont)),
                    })
                }
            }

            CoreExprKind::Define {
                name,
                scopes,
                value,
            } => {
                // Transform: (define name value)
                // Into: evaluate value, do define, continue with unspecified
                let visible_by_name = scopes.is_empty();
                let scopes = self.define_scopes(scopes);

                if self.is_trivial(value) {
                    let cps_value = self.transform_trivial(value);
                    CpsExpr::new(CpsExprKind::Define {
                        name: name.clone(),
                        scopes: scopes.clone(),
                        visible_by_name,
                        value: Rc::new(cps_value),
                        cont: CpsExpr::rc(CpsExprKind::Continue {
                            cont: k.clone(),
                            value: CpsExpr::rc(CpsExprKind::Literal(TaggedValue::UNSPECIFIED)),
                        }),
                    })
                } else {
                    let val_var = self.gensym_var();
                    let val_cont = self.gensym_cont();

                    let def_expr = CpsExpr::new(CpsExprKind::Define {
                        name: name.clone(),
                        scopes: scopes.clone(),
                        visible_by_name,
                        value: CpsExpr::rc(CpsExprKind::var(val_var.clone(), ScopeSet::new())),
                        cont: CpsExpr::rc(CpsExprKind::Continue {
                            cont: k.clone(),
                            value: CpsExpr::rc(CpsExprKind::Literal(TaggedValue::UNSPECIFIED)),
                        }),
                    });

                    CpsExpr::new(CpsExprKind::LetCont {
                        name: val_cont.clone(),
                        param: val_var,
                        cont_body: Rc::new(def_expr),
                        body: Rc::new(self.transform(value, &val_cont)),
                    })
                }
            }

            // Lowered before this pass runs, by
            // `patina_frontend::lower_quasiquotes`, into calls of the list
            // constructors — the same lowering the VM compiler uses, so both
            // backends derive one structure (issue #276). A template reaching
            // here means a caller skipped that step.
            CoreExprKind::Quasiquote(_) => {
                panic!("Quasiquote should be lowered before the CPS transform")
            }

            CoreExprKind::Import { .. } => {
                // Import is a compile-time construct, shouldn't appear here
                panic!("Import should be handled before CPS transform")
            }

            // Note: Parameterize is now a macro using dynamic-wind (lib/scheme/base/parameters.scm)
            // It expands to regular code before CPS transform.
            CoreExprKind::Expand { .. } => {
                // Expand is a debugging form, skip CPS transform
                panic!("Expand should be handled before CPS transform")
            }
        };
        if result.source.is_none() {
            result.source = expr.source.clone();
        }
        result
    }

    /// Check if an expression is trivial (no control effects)
    fn is_trivial(&self, expr: &CoreExpr) -> bool {
        matches!(
            &expr.kind,
            CoreExprKind::Literal(_)
                | CoreExprKind::Var { .. }
                | CoreExprKind::Quote(_)
                | CoreExprKind::Lambda { .. }
        )
    }

    /// Transform a trivial expression (must be trivial!)
    fn transform_trivial(&self, expr: &CoreExpr) -> CpsExpr {
        let mut result = match &expr.kind {
            CoreExprKind::Literal(v) => CpsExpr::new(CpsExprKind::Literal(self.literals.word(*v))),
            // As `Set`'s link above (#837).
            CoreExprKind::Var { name, scopes, link } => CpsExpr::new(CpsExprKind::linked_var(
                name.clone(),
                scopes.clone(),
                link.map(|link| self.literals.link(link)),
            )),
            CoreExprKind::Quote(v) => CpsExpr::new(CpsExprKind::Literal(self.literals.word(*v))),
            CoreExprKind::Lambda {
                params,
                body,
                binding_scopes,
            } => CpsExpr::new(self.lambda_node(params, body, binding_scopes)),
            _ => panic!(
                "transform_trivial called on non-trivial expression: {:?}",
                expr.expr_kind()
            ),
        };
        if result.source.is_none() {
            result.source = expr.source.clone();
        }
        result
    }

    /// Transform lambda formals
    fn transform_formals(&self, formals: &Formals) -> (Vec<CpsParam>, Option<CpsParam>) {
        match formals {
            Formals::Fixed(params) => {
                let cps_params = params
                    .iter()
                    .map(|p| CpsParam::with_scopes(p.name.clone(), p.scopes.clone()))
                    .collect();
                (cps_params, None)
            }
            Formals::Variadic(param) => {
                let rest = CpsParam::with_scopes(param.name.clone(), param.scopes.clone());
                (vec![], Some(rest))
            }
            Formals::Mixed { fixed, rest } => {
                let cps_params = fixed
                    .iter()
                    .map(|p| CpsParam::with_scopes(p.name.clone(), p.scopes.clone()))
                    .collect();
                let rest_param = CpsParam::with_scopes(rest.name.clone(), rest.scopes.clone());
                (cps_params, Some(rest_param))
            }
        }
    }

    /// Transform a sequence of expressions (begin body)
    fn transform_body(&self, body: &[CoreExpr], k: &ContVar) -> CpsExpr {
        self.transform_sequence(body, k)
    }

    /// Transform a sequence of expressions: all but the last for effect, each
    /// under a continuation whose body is the rest of the sequence.
    ///
    /// Built from the last expression back, in a loop: the nodes nest a level
    /// an expression, but the program's code does not, so its length has no
    /// limit to be held to. A recursive call an expression overflowed the
    /// stack on a body of 20,000 (#1413).
    fn transform_sequence(&self, exprs: &[CoreExpr], k: &ContVar) -> CpsExpr {
        let Some((last, for_effect)) = exprs.split_last() else {
            // Empty sequence returns unspecified
            return CpsExpr::new(CpsExprKind::Continue {
                cont: k.clone(),
                value: CpsExpr::rc(CpsExprKind::Literal(TaggedValue::UNSPECIFIED)),
            });
        };
        // The name of each discarded value, and of the continuation it goes to.
        let names: Vec<(Symbol, ContVar)> = for_effect
            .iter()
            .map(|_| (self.gensym("_"), self.gensym_cont()))
            .collect();

        // The last is in tail position.
        let mut sequence = self.transform(last, k);
        for (expr, (param, name)) in for_effect.iter().zip(names).rev() {
            let body = Rc::new(self.transform(expr, &name));
            sequence = CpsExpr::new(CpsExprKind::LetCont {
                name,
                param,
                cont_body: Rc::new(sequence),
                body,
            });
        }
        sequence
    }

    /// Transform function application
    fn transform_app(
        &self,
        func: &CoreExpr,
        args: &[CoreExpr],
        k: &ContVar,
        source: Option<SourceLocation>,
    ) -> CpsExpr {
        // Collect all expressions to evaluate: func, then args
        let mut all_exprs: Vec<&CoreExpr> = vec![func];
        all_exprs.extend(args.iter());

        // Generate names for all results
        let names: Vec<Symbol> = (0..all_exprs.len())
            .map(|i| {
                if i == 0 {
                    self.gensym("f")
                } else {
                    self.gensym("a")
                }
            })
            .collect();

        // Build the application expression
        let func_var = CpsExpr::new(CpsExprKind::var(names[0].clone(), ScopeSet::new()));

        let arg_vars: Vec<CpsExpr> = names[1..]
            .iter()
            .map(|n| CpsExpr::new(CpsExprKind::var(n.clone(), ScopeSet::new())))
            .collect();

        let app = CpsExpr::with_opt_source(
            CpsExprKind::App {
                func: Rc::new(func_var),
                args: arg_vars,
                cont: k.clone(),
            },
            source,
        );

        // Build let-cont chain from inside out
        self.transform_args_then(&all_exprs, &names, app)
    }

    /// Transform apply
    fn transform_apply(
        &self,
        func: &CoreExpr,
        args: &[CoreExpr],
        k: &ContVar,
        source: Option<SourceLocation>,
    ) -> CpsExpr {
        // Transform apply like app but generate CpsExpr::Apply
        // This preserves the "flatten last arg" semantics for the CPS evaluator

        // Generate names for all expressions
        let func_name = self.gensym_var();
        let arg_names: Vec<Symbol> = args.iter().map(|_| self.gensym_var()).collect();

        // The final apply expression, stamping the call-site source
        let apply_expr = CpsExpr::with_opt_source(
            CpsExprKind::Apply {
                func: CpsExpr::rc(CpsExprKind::var(func_name.clone(), ScopeSet::new())),
                args: arg_names
                    .iter()
                    .map(|n| CpsExpr::new(CpsExprKind::var(n.clone(), ScopeSet::new())))
                    .collect(),
                cont: k.clone(),
            },
            source,
        );

        // Build up let-bindings for func and all args
        let all_exprs: Vec<&CoreExpr> = std::iter::once(func).chain(args.iter()).collect();
        let all_names: Vec<Symbol> = std::iter::once(func_name).chain(arg_names).collect();

        self.transform_args_then(&all_exprs, &all_names, apply_expr)
    }

    /// Transform arguments left-to-right, then execute final expression
    fn transform_args_then(
        &self,
        exprs: &[&CoreExpr],
        names: &[Symbol],
        final_expr: CpsExpr,
    ) -> CpsExpr {
        if exprs.is_empty() {
            return final_expr;
        }

        // Propagate the call-site source to LetVal wrappers so that errors
        // during argument evaluation carry the application's source location.
        let call_source = final_expr.source.clone();

        // Work backwards to build nested let-conts
        let mut result = final_expr;

        for (expr, name) in exprs.iter().zip(names.iter()).rev() {
            if self.is_trivial(expr) {
                // Trivial - just let-bind it
                let cps_value = self.transform_trivial(expr);
                result = CpsExpr::with_opt_source(
                    CpsExprKind::LetVal {
                        name: name.clone(),
                        value: Rc::new(cps_value),
                        body: Rc::new(result),
                    },
                    call_source.clone(),
                );
            } else {
                // Non-trivial - need continuation
                let cont_name = self.gensym_cont();
                let transformed = self.transform(expr, &cont_name);

                result = CpsExpr::new(CpsExprKind::LetCont {
                    name: cont_name,
                    param: name.clone(),
                    cont_body: Rc::new(result),
                    body: Rc::new(transformed),
                });
            }
        }

        result
    }

    // Note: transform_parameterize has been removed.
    // Parameterize is now a macro using dynamic-wind (lib/scheme/base/parameters.scm)
}

#[cfg(test)]
mod tests {
    use super::*;
    use patina_core::Lit;

    fn make_literal(n: i64) -> CoreExpr {
        CoreExpr::new(CoreExprKind::Literal(Lit::immediate(TaggedValue::fixnum(
            n,
        ))))
    }

    /// A heap, and a literal pool on it for the transformer to read the
    /// trees' literals through.
    fn pool() -> (patina_core::SharedHeap, LiteralPool) {
        let heap = patina_core::new_shared_heap();
        let literals = LiteralPool::new(&heap.borrow());
        (heap, literals)
    }

    fn make_var(name: &str) -> CoreExpr {
        CoreExpr::new(CoreExprKind::var(name.into(), ScopeSet::new()))
    }

    /// Only a definition that something can come before is made ahead (#1539):
    /// a body whose definitions are procedures and constants costs no step
    /// more, and a parameter keeps its value.
    #[test]
    fn only_a_definition_that_something_precedes_is_made_ahead() {
        let define = |name: &str, value| {
            CoreExpr::new(CoreExprKind::Define {
                name: name.into(),
                scopes: ScopeSet::new(),
                value: Rc::new(value),
            })
        };
        let formals = Formals::Fixed(vec![patina_core::core_expr::ScopedParam::simple(
            "p".into(),
        )]);
        let ahead = |body: &[CoreExpr]| -> Vec<String> {
            defined_after_something_runs(body, &formals)
                .iter()
                .map(|(name, _)| name.to_string())
                .collect()
        };
        let constants = [define("a", make_literal(1)), define("b", make_literal(2))];
        assert!(ahead(&constants).is_empty());
        assert_eq!(ahead(&[define("a", make_var("a"))]), ["a"]);
        assert_eq!(ahead(&[make_var("x"), define("a", make_literal(1))]), ["a"]);
        let nested = CoreExpr::new(CoreExprKind::Begin(vec![
            define("a", make_literal(1)),
            define("b", make_var("c")),
            define("c", make_literal(3)),
            define("p", make_literal(4)),
        ]));
        assert_eq!(
            ahead(&[nested, define("d", make_literal(5))]),
            ["b", "c", "d"]
        );
    }

    /// The transform and the tree it builds both grow their stack: code far
    /// deeper than a 512 KiB thread holds transforms and drops (#617).
    #[test]
    fn code_deeper_than_the_stack_transforms() {
        std::thread::Builder::new()
            .stack_size(512 * 1024)
            .spawn(|| {
                let mut nested = make_literal(1);
                for _ in 0..20_000 {
                    nested = CoreExpr::new(CoreExprKind::If {
                        test: Rc::new(make_var("t")),
                        then: Rc::new(nested),
                        else_: Rc::new(make_literal(0)),
                    });
                }
                let (_heap, literals) = pool();
                let cps = CpsTransformer::new(&literals).transform_toplevel(&nested);
                assert!(matches!(cps.kind, CpsExprKind::LetCont { .. }));
            })
            .expect("spawn")
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    }

    /// A sequence is as long as it is written, and is not nested: transformed
    /// with no stack for a call an expression (#1413), each continuation
    /// leading to the expression after it.
    #[test]
    fn a_sequence_longer_than_the_stack_transforms_in_order() {
        const LENGTH: usize = if cfg!(miri) { 100 } else { 20_000 };
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| {
                let (_heap, pool) = pool();
                let exprs: Vec<CoreExpr> = (0..LENGTH).map(|n| make_literal(n as i64)).collect();
                let whole = CpsTransformer::new(&pool).transform_sequence(&exprs, &Rc::from("k"));
                let value_to = |e: &CpsExpr| match &e.kind {
                    CpsExprKind::Continue { cont, value } => match &value.kind {
                        CpsExprKind::Literal(n) => (n.as_fixnum_unchecked(), Rc::clone(cont)),
                        other => panic!("not a literal: {other:?}"),
                    },
                    other => panic!("not a delivery: {other:?}"),
                };
                let mut at = &whole;
                for n in 0..LENGTH as i64 - 1 {
                    let CpsExprKind::LetCont {
                        name,
                        cont_body,
                        body,
                        ..
                    } = &at.kind
                    else {
                        panic!("expression {n} is the last");
                    };
                    assert_eq!(value_to(body), (n, name.clone()));
                    at = cont_body;
                }
                assert_eq!(value_to(at), (LENGTH as i64 - 1, Rc::from("k")));
            })
            .expect("the thread starts")
            .join()
            .expect("the transform does not overflow the thread's stack");
    }

    #[test]
    fn test_transform_literal() {
        let (_heap, literals) = pool();
        let transformer = CpsTransformer::new(&literals);
        let expr = make_literal(42);
        let cps = transformer.transform_toplevel(&expr);

        // Should produce: (let-cont ((k_0 (v_1) (halt v_1))) (k_0 42))
        println!("CPS: {}", cps);
        assert!(matches!(cps.kind, CpsExprKind::LetCont { .. }));
    }

    #[test]
    fn test_transform_variable() {
        let (_heap, literals) = pool();
        let transformer = CpsTransformer::new(&literals);
        let expr = make_var("x");
        let cps = transformer.transform_toplevel(&expr);

        println!("CPS: {}", cps);
        assert!(matches!(cps.kind, CpsExprKind::LetCont { .. }));
    }

    #[test]
    fn test_transform_if() {
        let (_heap, literals) = pool();
        let transformer = CpsTransformer::new(&literals);

        // (if #t 1 2)
        let expr = CoreExpr::new(CoreExprKind::If {
            test: Rc::new(CoreExpr::new(CoreExprKind::Literal(Lit::immediate(
                TaggedValue::TRUE,
            )))),
            then: Rc::new(make_literal(1)),
            else_: Rc::new(make_literal(2)),
        });

        let cps = transformer.transform_toplevel(&expr);
        println!("CPS: {}", cps);

        // Should have an if in the output
        fn has_if(e: &CpsExpr) -> bool {
            match &e.kind {
                CpsExprKind::If { .. } => true,
                CpsExprKind::LetCont {
                    cont_body, body, ..
                } => has_if(cont_body) || has_if(body),
                CpsExprKind::LetVal { body, .. } => has_if(body),
                _ => false,
            }
        }
        assert!(has_if(&cps));
    }

    #[test]
    fn test_transform_lambda() {
        let (_heap, literals) = pool();
        let transformer = CpsTransformer::new(&literals);

        // (lambda (x) x)
        let expr = CoreExpr::new(CoreExprKind::Lambda {
            params: Formals::Fixed(vec![patina_core::ScopedParam::simple("x".into())]),
            body: vec![make_var("x")],
            binding_scopes: std::rc::Rc::new(patina_core::ScopeSet::new()),
        });

        let cps = transformer.transform_toplevel(&expr);
        println!("CPS: {}", cps);

        // Should produce a lambda with cont parameter
        fn has_lambda(e: &CpsExpr) -> bool {
            match &e.kind {
                CpsExprKind::Lambda(_) => true,
                CpsExprKind::Continue { value, .. } => has_lambda(value),
                CpsExprKind::LetCont {
                    cont_body, body, ..
                } => has_lambda(cont_body) || has_lambda(body),
                _ => false,
            }
        }
        assert!(has_lambda(&cps));
    }

    #[test]
    fn test_transform_application() {
        let (_heap, literals) = pool();
        let transformer = CpsTransformer::new(&literals);

        // (f x)
        let expr = CoreExpr::new(CoreExprKind::App {
            func: Rc::new(make_var("f")),
            args: vec![make_var("x")],
        });

        let cps = transformer.transform_toplevel(&expr);
        println!("CPS: {}", cps);

        // Should have an application
        fn has_app(e: &CpsExpr) -> bool {
            match &e.kind {
                CpsExprKind::App { .. } => true,
                CpsExprKind::LetCont {
                    cont_body, body, ..
                } => has_app(cont_body) || has_app(body),
                CpsExprKind::LetVal { body, .. } => has_app(body),
                _ => false,
            }
        }
        assert!(has_app(&cps));
    }

    #[test]
    fn test_transform_begin() {
        let (_heap, literals) = pool();
        let transformer = CpsTransformer::new(&literals);

        // (begin 1 2 3)
        let expr = CoreExpr::new(CoreExprKind::Begin(vec![
            make_literal(1),
            make_literal(2),
            make_literal(3),
        ]));

        let cps = transformer.transform_toplevel(&expr);
        println!("CPS: {}", cps);

        // Should sequence the expressions
        assert!(matches!(cps.kind, CpsExprKind::LetCont { .. }));
    }

    /// The transform copies a linked reference's and a linked assignment's
    /// record out of the pool into the `CpsExpr` (#837), whichever path it
    /// takes: a trivial value and a serious one for `set!`, a reference in
    /// value position and as an operand. A rebuild that dropped the link
    /// would read the spelling instead, which #438's capture is.
    #[test]
    fn the_transform_carries_each_link_into_its_node() {
        use patina_core::environment::Environment;
        use patina_core::{BindingLink, NamespaceView, NoGcScope};

        let (heap, literals) = pool();
        let ns = Rc::new(Environment::with_heap(&heap));
        ns.define(&heap, "f", TaggedValue::fixnum(1));
        let link = NoGcScope::with_cx(&heap, |cx| {
            let (_, linkable) = cx
                .early_link(NamespaceView::of(&ns), "f")
                .expect("a record");
            literals.add_link(linkable)
        });
        let record = literals.link(link);
        let scopes = ScopeSet::from_iter([patina_core::scope::ScopeId(4)]);
        let linked = || {
            CoreExpr::new(CoreExprKind::linked_var(
                "f".into(),
                scopes.clone(),
                Some(link),
            ))
        };
        let set = |value| {
            CoreExpr::new(CoreExprKind::linked_set(
                "f".into(),
                scopes.clone(),
                Rc::new(value),
                Some(link),
            ))
        };
        let call = |func| {
            CoreExpr::new(CoreExprKind::App {
                func: Rc::new(func),
                args: vec![linked()],
            })
        };
        let expr = CoreExpr::new(CoreExprKind::Begin(vec![
            linked(),
            set(make_literal(2)),
            set(call(make_var("g"))),
            call(linked()),
        ]));
        let cps = CpsTransformer::new(&literals).transform_toplevel(&expr);

        fn links(e: &CpsExpr, found: &mut Vec<(&'static str, Option<BindingLink>)>) {
            let children: Vec<&CpsExpr> = match &e.kind {
                CpsExprKind::LinkedVar(linked) => {
                    found.push(("var", Some(linked.link)));
                    vec![]
                }
                // An assignment that lost its link is found without one.
                CpsExprKind::Set { value, cont, .. } => {
                    found.push(("set", None));
                    vec![value, cont]
                }
                CpsExprKind::LinkedSet(linked) => {
                    found.push(("set", Some(linked.link)));
                    vec![&linked.value, &linked.cont]
                }
                CpsExprKind::LetCont {
                    cont_body, body, ..
                } => vec![cont_body, body],
                CpsExprKind::LetVal { value, body, .. } => vec![value, body],
                CpsExprKind::Continue { value, .. } => vec![value],
                CpsExprKind::App { func, args, .. } => {
                    std::iter::once(&**func).chain(args.iter()).collect()
                }
                _ => vec![],
            };
            for child in children {
                links(child, found);
            }
        }
        let mut found = Vec::new();
        links(&cps, &mut found);
        let sets = found.iter().filter(|(kind, _)| *kind == "set").count();
        let vars = found.iter().filter(|(kind, _)| *kind == "var").count();
        assert_eq!((vars, sets), (4, 2), "every linked node: {cps}");
        assert!(
            found.iter().all(|&(_, l)| l == Some(record)),
            "each carries the pooled record: {cps}"
        );
    }

    /// A call of `call/cc` is an ordinary application: the tree-walker claims
    /// the primitive by its value when it is applied, not the transform by
    /// the call's spelling (#441), which is what let a variable of that
    /// spelling be taken for it.
    #[test]
    fn test_transform_callcc_is_an_application() {
        let (_heap, literals) = pool();
        let transformer = CpsTransformer::new(&literals);

        // (call/cc (lambda (k) 42))
        let lambda = CoreExpr::new(CoreExprKind::Lambda {
            params: Formals::Fixed(vec![patina_core::ScopedParam::simple("k".into())]),
            body: vec![make_literal(42)],
            binding_scopes: std::rc::Rc::new(patina_core::ScopeSet::new()),
        });
        let expr = CoreExpr::new(CoreExprKind::App {
            func: Rc::new(make_var("call/cc")),
            args: vec![lambda],
        });

        let cps = transformer.transform_toplevel(&expr);
        // The operator is let-val bound before the call, as any operator is:
        // `(let-val (f call/cc) … (f a k))`. Follow the binding to its name.
        fn calls_callcc(e: &CpsExpr, bound: &mut Vec<(String, String)>) -> bool {
            match &e.kind {
                CpsExprKind::App { func, .. } => match &func.kind {
                    CpsExprKind::Var { name, .. } => {
                        let name: &str = name.as_ref();
                        name == "call/cc" || bound.iter().any(|(n, v)| n == name && v == "call/cc")
                    }
                    _ => false,
                },
                CpsExprKind::LetVal { name, value, body } => {
                    if let CpsExprKind::Var { name: v, .. } = &value.kind {
                        bound.push((name.to_string(), v.to_string()));
                    }
                    calls_callcc(body, bound)
                }
                CpsExprKind::LetCont {
                    cont_body, body, ..
                } => calls_callcc(cont_body, bound) || calls_callcc(body, bound),
                _ => false,
            }
        }
        assert!(calls_callcc(&cps, &mut Vec::new()), "{cps}");
    }
}
