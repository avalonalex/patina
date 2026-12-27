//! Pass 4 — Register Allocation
//!
//! Assigns frame-relative register indices to every binding and temporary in
//! `TailedExpr`, producing `RegExpr`.
//!
//! ## Strategy: simple linear allocation
//!
//! Each lambda gets its own `RegAlloc` state starting from register 0:
//! - Parameters: r0, r1, … (in declaration order).
//! - A `let`'s variables, and the temporaries: the next available registers,
//!   free again once the expression that took them ends, so a later one
//!   takes the same. An expression writes its own `dst` and registers it
//!   took itself, and no other. How long a register is needed is not decided
//!   here: `liveness` works it out from the finished code.
//! - Result register: an explicit `dst` carried on every `RegExpr` node,
//!   telling the codegen where to write the expression's value.
//!
//! This is not optimal but is correct and easy to reason about.
//!
//! ## Tail-call overlap invariant
//!
//! For `TailCall`, the compiler must ensure no src/dst overlap so the runtime
//! can perform a simple sequential copy. We achieve this by:
//! 1. Evaluate all argument expressions into fresh temporaries.
//! 2. Copy from those temps to the parameter slots (r0, r1, …) in a separate
//!    step that Pass 5 emits as `Move` instructions.
//! 3. Only then emit `TailCall`.
//!
//! Tests in `tests/tail_call_overlap.rs` verify this property.
//!
//! See VM_COMPILER.md §Pass 4.

use super::LinkedOperand;
use super::pass3_tail::{TailedExpr, TailedExprKind, TailedLambda};
use crate::compiler::pass1_analysis::NodeId;
use crate::error::CompileError;
use patina_core::core_expr::Symbol;
use patina_core::error::SourceLocation;
use patina_core::tagged_value::TaggedValue;
use std::collections::{HashMap, HashSet};

// ─────────────────────────────────────────────────────────────────────────────
// RegExpr — output IR of Pass 4
// ─────────────────────────────────────────────────────────────────────────────

/// A register-allocated expression. Every node carries `dst`: the register
/// that holds the result of evaluating this expression.
#[derive(Debug, Clone)]
pub struct RegExpr {
    pub kind: RegExprKind,
    /// The register that will hold this expression's result after it executes.
    pub dst: u16,
    /// Source location from the original `CoreExpr`, for error reporting.
    pub source: Option<SourceLocation>,
}
impl Drop for RegExpr {
    fn drop(&mut self) {
        // The drop glue that follows recurses into the children, a level of
        // the code at a time; where the stack has no room for that, they go
        // to a new segment (#617). A leaf, most of any tree, has none.
        let leaf = matches!(
            self.kind,
            RegExprKind::Literal(_)
                | RegExprKind::Quote(_)
                | RegExprKind::Quasiquote
                | RegExprKind::LocalRef { .. }
                | RegExprKind::ClosureRef { .. }
                | RegExprKind::SelfRef
                | RegExprKind::GlobalRef { .. }
                | RegExprKind::ReadLocalCell { .. }
                | RegExprKind::ReadClosureCell { .. }
        );
        if !leaf && !patina_core::walk::has_stack_room() {
            let placeholder = RegExprKind::Literal(TaggedValue::UNSPECIFIED);
            patina_core::walk::drop_deep(std::mem::replace(&mut self.kind, placeholder));
        }
    }
}

#[derive(Debug, Clone)]
pub enum RegExprKind {
    Literal(TaggedValue),
    Quote(TaggedValue),
    /// A template `compile_with_qq_resolving` would have lowered; carried
    /// only so that codegen can refuse it (`compile` does not lower).
    Quasiquote,

    /// Copy from a local parameter register.
    LocalRef {
        src: u16,
    },

    /// Load from closure free-var slot.
    ClosureRef {
        slot: u16,
    },

    /// The closure this frame runs.
    SelfRef,

    /// Load from the global environment: by spelling, or through the
    /// record the desugarer linked (#837).
    GlobalRef {
        name: Symbol,
        link: Option<LinkedOperand>,
    },

    /// Read value out of a `MutableCell` held in a local register.
    ReadLocalCell {
        src: u16,
    },
    /// Read value out of a `MutableCell` held in a closure slot.
    ReadClosureCell {
        slot: u16,
    },

    Lambda(Box<RegLambda>),

    If {
        test: Box<RegExpr>,
        then: Box<RegExpr>,
        else_: Box<RegExpr>,
    },

    /// Where a procedure bound once is made: `value`'s `dst` is its
    /// variable's register.
    SetLocal {
        value: Box<RegExpr>,
    },
    /// `set!` through a `MutableCell` held in a local register.
    WriteLocalCell {
        value: Box<RegExpr>,
        var_reg: u16,
    },
    /// `set!` through a `MutableCell` held in a closure slot.
    WriteClosureCell {
        slot: u16,
        value: Box<RegExpr>,
    },
    SetGlobal {
        name: Symbol,
        value: Box<RegExpr>,
        link: Option<LinkedOperand>,
    },

    Begin(Vec<RegExpr>),
    /// A `let`, compiled in place.
    Let(Box<RegLet>),
    Define {
        name: Symbol,
        value: Box<RegExpr>,
    },

    App {
        func: Box<RegExpr>,
        args: Vec<RegExpr>,
        /// Temporaries holding evaluated args (for the overlap-safe copy).
        arg_tmps: Vec<u16>,
        is_tail: bool,
    },

    Apply {
        func: Box<RegExpr>,
        args: Vec<RegExpr>,
        arg_tmps: Vec<u16>,
        is_tail: bool,
    },
}

/// Where a captured free variable is in the *parent* frame.
#[derive(Debug, Clone)]
pub enum CaptureSource {
    /// In a local register of the parent frame, where the closure takes it.
    ParentReg(u16),
    /// A free variable of the parent frame itself, to load into `scratch`.
    ParentClosureSlot { slot: u16, scratch: u16 },
    /// The closure the parent frame runs, to load into `scratch`.
    ParentItself { scratch: u16 },
    /// A global variable, to load into `scratch`.
    Global { name: Symbol, scratch: u16 },
}

/// A register-allocated lambda.
#[derive(Debug, Clone)]
pub struct RegLambda {
    pub node_id: NodeId,
    pub num_params: u16,
    pub rest_param: bool,
    /// Total registers used by this lambda's frame.
    pub num_regs: u16,
    pub body: Vec<RegExpr>,
    /// How to obtain each captured free variable from the parent frame, in slot order.
    pub captures: Vec<CaptureSource>,
    /// The registers of its variables that need more than their arguments.
    pub bindings: RegBindings,
}

/// A `let` whose variables are registers of the frame around it. Each
/// initialiser's `dst` is its variable's register.
#[derive(Debug, Clone)]
pub struct RegLet {
    pub inits: Vec<RegExpr>,
    pub bindings: RegBindings,
    pub body: Vec<RegExpr>,
}

/// What is left to do for the variables of a scope once their registers hold
/// what the variables start as, before its body runs.
#[derive(Debug, Clone, Default)]
pub struct RegBindings {
    /// Registers of internal defines that are boxed, which start as
    /// UNSPECIFIED.
    pub defines: Vec<u16>,
    /// Registers to wrap in a `MutableCell`, in order: those of assigned
    /// variables, internal defines among them.
    pub boxed: Vec<u16>,
}

// ─────────────────────────────────────────────────────────────────────────────
// Register allocator state (per lambda frame)
// ─────────────────────────────────────────────────────────────────────────────

struct RegAlloc {
    /// Maps symbol name → register index for currently-live locals.
    locals: HashMap<Symbol, u16>,
    /// Next free register.
    next: u16,
    /// High-water mark (= total registers needed).
    num_regs: u16,
}

impl RegAlloc {
    fn new() -> Self {
        Self {
            locals: HashMap::new(),
            next: 0,
            num_regs: 0,
        }
    }

    /// The next free register, or an error where the frame has none left: a
    /// register is a `u16`, and so is a frame's count of them (#1412).
    fn alloc(&mut self) -> Result<u16, CompileError> {
        let reg = self.next;
        self.next = reg.checked_add(1).ok_or(CompileError::TooManyRegisters)?;
        self.num_regs = self.num_regs.max(self.next);
        Ok(reg)
    }

    /// Bind a parameter name to an already-allocated register.
    fn bind(&mut self, name: Symbol, reg: u16) {
        self.locals.insert(name, reg);
    }

    /// Look up a local binding.
    fn lookup(&self, name: &Symbol) -> Option<u16> {
        self.locals.get(name).copied()
    }

    /// Free the registers above `watermark` (simple stack-like free).
    fn free_above(&mut self, watermark: u16) {
        self.next = watermark;
    }

    /// Give the body's `defines` registers of their own, beside the `vars`,
    /// which have theirs.
    fn bind_scope(
        &mut self,
        vars: &[Symbol],
        defines: &[Symbol],
        boxed: &HashSet<Symbol>,
    ) -> Result<RegBindings, CompileError> {
        let mut bindings = RegBindings::default();
        for name in defines {
            let reg = self.alloc()?;
            self.bind(name.clone(), reg);
            // Another is a procedure bound once, which nothing reads before
            // it is made.
            if boxed.contains(name) {
                bindings.defines.push(reg);
            }
        }
        let assigned = vars.iter().chain(defines).filter(|n| boxed.contains(*n));
        bindings.boxed = assigned.filter_map(|name| self.lookup(name)).collect();
        Ok(bindings)
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Pass entry
// ─────────────────────────────────────────────────────────────────────────────

pub struct Pass4Registers;

/// Output of Pass 4: the allocated expression plus the total register count
/// needed for the top-level frame.
pub struct AllocatedExpr {
    pub expr: RegExpr,
    /// High-water mark — total registers this frame needs.
    pub num_regs: u16,
}

impl Pass4Registers {
    pub fn run(expr: &TailedExpr) -> Result<AllocatedExpr, CompileError> {
        let mut alloc = RegAlloc::new();
        let dst = alloc.alloc()?;
        let expr = allocate_ctx(expr, dst, &mut alloc, Own::default())?;
        Ok(AllocatedExpr {
            expr,
            num_regs: alloc.num_regs,
        })
    }
}

/// Allocate registers for `expr`, whose result goes to `dst`.
/// `own` is what the closure of the immediately
/// enclosing lambda — needed so nested lambda nodes can resolve which parent
/// closure slot each free variable comes from.
fn allocate_ctx(
    expr: &TailedExpr,
    dst: u16,
    alloc: &mut RegAlloc,
    own: Own<'_>,
) -> Result<RegExpr, CompileError> {
    let watermark = alloc.next;
    // Grown with the depth of the code (#617).
    let allocated =
        patina_core::walk::ensure_sufficient_stack(|| allocate_ctx_inner(expr, dst, alloc, own))?;
    // `dst` is the caller's, and nothing else the expression took is read
    // once it has ended.
    alloc.free_above(watermark);
    Ok(allocated)
}

/// What the closure of the procedure being allocated answers for: the
/// variables in its slots, and the one that is the procedure itself.
#[derive(Clone, Copy, Default)]
struct Own<'a> {
    captures: &'a [Symbol],
    itself: Option<&'a Symbol>,
}

/// Allocate a sequence, whose last expression's result goes to `dst` and the
/// others' to temporaries nothing reads.
fn allocate_body(
    exprs: &[TailedExpr],
    dst: u16,
    alloc: &mut RegAlloc,
    own: Own<'_>,
) -> Result<Vec<RegExpr>, CompileError> {
    let last = exprs.len().saturating_sub(1);
    exprs
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let watermark = alloc.next;
            let d = if i == last { dst } else { alloc.alloc()? };
            let allocated = allocate_ctx(e, d, alloc, own)?;
            alloc.free_above(watermark);
            Ok(allocated)
        })
        .collect()
}

fn allocate_ctx_inner(
    expr: &TailedExpr,
    dst: u16,
    alloc: &mut RegAlloc,
    own: Own<'_>,
) -> Result<RegExpr, CompileError> {
    let source = expr.source.clone();
    let kind = match &expr.kind {
        TailedExprKind::Literal(v) => RegExprKind::Literal(*v),
        TailedExprKind::Quote(v) => RegExprKind::Quote(*v),
        TailedExprKind::Quasiquote => RegExprKind::Quasiquote,

        TailedExprKind::LocalRef(name) => {
            let src = alloc.lookup(name).unwrap_or(0); // resolved at compile time
            RegExprKind::LocalRef { src }
        }

        TailedExprKind::ClosureRef { slot, .. } => RegExprKind::ClosureRef { slot: *slot },

        TailedExprKind::SelfRef => RegExprKind::SelfRef,

        TailedExprKind::GlobalRef { name, link } => RegExprKind::GlobalRef {
            name: name.clone(),
            link: *link,
        },

        TailedExprKind::ReadLocalCell(name) => {
            let src = alloc.lookup(name).unwrap_or(0);
            RegExprKind::ReadLocalCell { src }
        }

        TailedExprKind::ReadClosureCell { slot, .. } => {
            RegExprKind::ReadClosureCell { slot: *slot }
        }

        TailedExprKind::Lambda(lam) => {
            RegExprKind::Lambda(Box::new(allocate_lambda(lam, alloc, own)?))
        }

        TailedExprKind::If { test, then, else_ } => {
            let test_dst = alloc.alloc()?;
            let test_reg = allocate_ctx(test, test_dst, alloc, own)?;
            // The branch has read it before either arm begins.
            alloc.free_above(test_dst);
            // Reuse `dst` for both branches.
            let then_reg = allocate_ctx(then, dst, alloc, own)?;
            let else_reg = allocate_ctx(else_, dst, alloc, own)?;
            RegExprKind::If {
                test: Box::new(test_reg),
                then: Box::new(then_reg),
                else_: Box::new(else_reg),
            }
        }

        TailedExprKind::SetLocal { var, value } => {
            // Nothing reads the variable before it is made, its own code
            // included.
            let var_reg = alloc.lookup(var).unwrap_or(0);
            let val_expr = allocate_ctx(value, var_reg, alloc, own)?;
            RegExprKind::SetLocal {
                value: Box::new(val_expr),
            }
        }

        TailedExprKind::WriteLocalCell { var, value } => {
            let var_reg = alloc.lookup(var).unwrap_or(0);
            let tmp = alloc.alloc()?;
            let val_expr = allocate_ctx(value, tmp, alloc, own)?;
            RegExprKind::WriteLocalCell {
                value: Box::new(val_expr),
                var_reg,
            }
        }

        TailedExprKind::WriteClosureCell { slot, value } => {
            let tmp = alloc.alloc()?;
            let val_reg = allocate_ctx(value, tmp, alloc, own)?;
            RegExprKind::WriteClosureCell {
                slot: *slot,
                value: Box::new(val_reg),
            }
        }

        TailedExprKind::SetGlobal { var, value, link } => {
            let tmp = alloc.alloc()?;
            let val_reg = allocate_ctx(value, tmp, alloc, own)?;
            RegExprKind::SetGlobal {
                name: var.clone(),
                value: Box::new(val_reg),
                link: *link,
            }
        }

        TailedExprKind::Begin(exprs) => RegExprKind::Begin(allocate_body(exprs, dst, alloc, own)?),

        TailedExprKind::Let(form) => {
            // An initialiser writes its variable's own register: it is
            // outside the variables' scope, so it reads none of them.
            let mut inits = Vec::with_capacity(form.inits.len());
            for (name, init) in form.vars.iter().zip(&form.inits) {
                let reg = alloc.alloc()?;
                alloc.bind(name.clone(), reg);
                inits.push(allocate_ctx(init, reg, alloc, own)?);
            }
            let bindings = alloc.bind_scope(&form.vars, &form.internal_defines, &form.boxed)?;
            let body = allocate_body(&form.body, dst, alloc, own)?;
            RegExprKind::Let(Box::new(RegLet {
                inits,
                bindings,
                body,
            }))
        }

        TailedExprKind::Define { name, value } => {
            let tmp = alloc.alloc()?;
            let val_reg = allocate_ctx(value, tmp, alloc, own)?;
            RegExprKind::Define {
                name: name.clone(),
                value: Box::new(val_reg),
            }
        }

        TailedExprKind::App {
            func,
            args,
            is_tail,
        } => {
            let func_dst = alloc.alloc()?;
            let func_reg = allocate_ctx(func, func_dst, alloc, own)?;

            // Evaluate args into fresh temporaries (overlap-safe for TailCall).
            let mut arg_regs: Vec<RegExpr> = Vec::with_capacity(args.len());
            let mut arg_tmps: Vec<u16> = Vec::with_capacity(args.len());
            for arg in args {
                let tmp = alloc.alloc()?;
                arg_tmps.push(tmp);
                arg_regs.push(allocate_ctx(arg, tmp, alloc, own)?);
            }

            RegExprKind::App {
                func: Box::new(func_reg),
                args: arg_regs,
                arg_tmps,
                is_tail: *is_tail,
            }
        }

        TailedExprKind::Apply {
            func,
            args,
            is_tail,
        } => {
            let func_dst = alloc.alloc()?;
            let func_reg = allocate_ctx(func, func_dst, alloc, own)?;

            let mut arg_regs: Vec<RegExpr> = Vec::with_capacity(args.len());
            let mut arg_tmps: Vec<u16> = Vec::with_capacity(args.len());
            for arg in args {
                let tmp = alloc.alloc()?;
                arg_tmps.push(tmp);
                arg_regs.push(allocate_ctx(arg, tmp, alloc, own)?);
            }
            RegExprKind::Apply {
                func: Box::new(func_reg),
                args: arg_regs,
                arg_tmps,
                is_tail: *is_tail,
            }
        }
    };

    Ok(RegExpr { kind, dst, source })
}

/// Allocate registers for a lambda, starting a fresh frame.
///
/// `parent_alloc`: the parent frame's register allocator, used to resolve
/// where each captured free variable currently lives.
fn allocate_lambda(
    lam: &TailedLambda,
    parent_alloc: &mut RegAlloc,
    parent: Own<'_>,
) -> Result<RegLambda, CompileError> {
    // Resolve capture sources from the parent frame.
    // A free variable in `lam` may live in:
    //   1. A local register of the parent (parent_alloc.lookup succeeds).
    //   2. A closure slot of the parent (parent.captures[i] matches).
    //   3. The parent itself.
    //   4. A global (fall-through).
    let captures: Vec<CaptureSource> = lam
        .capture_list
        .iter()
        .map(|name| {
            Ok(if let Some(reg) = parent_alloc.lookup(name) {
                CaptureSource::ParentReg(reg)
            } else if let Some(slot) = parent.captures.iter().position(|n| n == name) {
                // Variable lives in the parent's own closure (pass-through).
                CaptureSource::ParentClosureSlot {
                    slot: slot as u16,
                    scratch: parent_alloc.alloc()?,
                }
            } else if parent.itself == Some(name) {
                CaptureSource::ParentItself {
                    scratch: parent_alloc.alloc()?,
                }
            } else {
                CaptureSource::Global {
                    name: name.clone(),
                    scratch: parent_alloc.alloc()?,
                }
            })
        })
        .collect::<Result<_, _>>()?;

    let mut alloc = RegAlloc::new();

    // Parameters occupy r0..r(n-1) in declaration order.
    for name in &lam.params {
        let reg = alloc.alloc()?;
        alloc.bind(name.clone(), reg);
    }

    let bindings = alloc.bind_scope(&lam.params, &lam.internal_defines, &lam.boxed_params)?;

    // The body's result has a register of its own, and the body is handed
    // what this lambda's closure answers for, so that nested lambdas can
    // resolve variables that live there.
    let result = alloc.alloc()?;
    let own = Own {
        captures: &lam.capture_list,
        itself: lam.itself.as_ref(),
    };
    let body = allocate_body(&lam.body, result, &mut alloc, own)?;

    Ok(RegLambda {
        node_id: lam.node_id,
        // Each has a register, so the count is no larger than one.
        num_params: lam.params.len() as u16,
        rest_param: lam.rest_param,
        num_regs: alloc.num_regs,
        body,
        captures,
        bindings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::pass1_analysis::Pass1Analysis;
    use crate::compiler::pass2_closure::Pass2Closure;
    use crate::compiler::pass3_tail::Pass3Tail;
    use patina_core::core_expr::{CoreExpr, CoreExprKind, Formals, ScopedParam};
    use std::rc::Rc;

    fn var(name: &str) -> CoreExpr {
        CoreExpr::new(CoreExprKind::var(Rc::from(name), Default::default()))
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

    fn pipeline(expr: &CoreExpr) -> RegExpr {
        let info = Pass1Analysis::run(expr);
        let closed = Pass2Closure::run(expr, &info, &crate::compiler::no_literals());
        let tailed = Pass3Tail::run(&closed);
        Pass4Registers::run(&tailed).expect("allocates").expr
    }

    #[test]
    fn lambda_params_get_registers() {
        // (lambda (x y) x) — x=r0, y=r1
        let expr = lambda(vec!["x", "y"], vec![var("x")]);
        let regged = pipeline(&expr);
        let RegExprKind::Lambda(lam) = &regged.kind else {
            panic!("expected Lambda");
        };
        assert_eq!(lam.num_params, 2);
        assert!(lam.num_regs >= 2);
    }

    #[test]
    fn tail_call_arg_tmps_are_fresh() {
        // (lambda (x) (f x x))  — both args should be fresh tmps (not r0)
        let expr = lambda(vec!["x"], vec![app(var("f"), vec![var("x"), var("x")])]);
        let regged = pipeline(&expr);
        let RegExprKind::Lambda(lam) = &regged.kind else {
            panic!("expected Lambda");
        };
        let RegExprKind::App {
            arg_tmps, is_tail, ..
        } = &lam.body[0].kind
        else {
            panic!("expected App in body");
        };
        assert!(*is_tail);
        // Each arg must have a distinct temp register.
        assert_eq!(arg_tmps.len(), 2);
        // Arg tmps must be beyond the parameter registers (r0).
        assert!(arg_tmps.iter().all(|&t| t >= 1));
    }

    #[test]
    fn nested_lambda_gets_own_frame() {
        // (lambda (x) (lambda (y) y)) — inner frame is independent
        let inner = lambda(vec!["y"], vec![var("y")]);
        let outer = lambda(vec!["x"], vec![inner]);
        let regged = pipeline(&outer);
        let RegExprKind::Lambda(outer_lam) = &regged.kind else {
            panic!("expected Lambda (outer)");
        };
        let RegExprKind::Lambda(inner_lam) = &outer_lam.body[0].kind else {
            panic!("expected Lambda (inner)");
        };
        // inner frame: y=r0, plus result slot
        assert!(inner_lam.num_regs >= 1);
        // outer frame: x=r0 + result + inner closure dst
        assert!(outer_lam.num_regs >= 1);
    }
}
