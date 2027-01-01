//! Type definitions for CPS evaluation
//!
//! This module contains the core type definitions used throughout the CPS evaluator:
//! - `ContEnv` - Persistent linked-list environment for continuation bindings
//! - `ContValue` - Continuation values (local, captured, special continuations)
//! - `StepResult` - Trampoline step results
//! - `PromptFrame` - Prompt frames for delimited continuations
//! - `HandlerChain` - The exception handlers in effect

use crate::eval::Evaluator;
use crate::eval::error::EvalError;
use patina_core::DynamicWindRecord;
use patina_core::Environment;
use patina_core::cps_expr::CpsExpr;
use patina_core::tagged_value::TaggedValue;
use patina_core::{Trace, Trampoline};
use std::cell::RefCell;
use std::rc::Rc;

// ==================== Trampoline identity ====================
//
// A trampoline is one run of the step loop (`CpsEvaluator::run_trampoline`).
// Runs nest: a primitive's callback is run by Rust code that a step of another
// run called. A captured continuation names the run it was captured in
// (`CpsContinuation::trampoline`), and a jump compares it with the current one:
// the same run resumes the chain in place, and one further out is reached by
// parking the escape and unwinding the Rust stack to it, through every primitive
// whose callback is between. In place of a run that is over, another one resumes
// the chain (`TrampolineGuard::resumes`).
//
// Where the chain ends is another question, and the chain answers it itself. A
// form's ends the run that has resumed it, with the form's value: what every
// implementation does when a form re-enters a continuation of an earlier form,
// at the REPL or under `load`. A callback's ends at `ContValue::ReturnToRust`,
// which gives the value to the Rust code that asked for it, or refuses.
//
// A chain of runs is one interpreter's. A host's primitive may run a second
// interpreter, whose form has nothing to do with the one the primitive was called
// in: its run is the outermost of a chain of its own.
//
// Thread-local: the running trampolines are no property of any value the steps
// thread.
thread_local! {
    static CURRENT_TRAMPOLINE: RefCell<Option<Running>> = const { RefCell::new(None) };
    static UNHANDLED_IN_CALLBACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The innermost run, and whose it is.
#[derive(Clone)]
struct Running {
    run: Rc<Trampoline>,
    /// Compared, never read through.
    interpreter: *const Evaluator,
}

/// Marks a trampoline as the current one for as long as the guard lives,
/// including when the loop leaves by `?`, which is how an escape unwinds
/// through it.
pub(super) struct TrampolineGuard {
    run: Rc<Trampoline>,
    /// What was running where this run was entered.
    outside: Option<Running>,
}

impl TrampolineGuard {
    /// Enter a run of `interpreter` inside the current one, or answer the error that raises
    /// `&stack-exhausted` where [`MAX_REENTRY_DEPTH`] of them are running
    /// (#1520). No handler has been offered it: it is the caller's to raise.
    ///
    /// [`MAX_REENTRY_DEPTH`]: patina_core::walk::MAX_REENTRY_DEPTH
    pub(super) fn enter(kind: TrampolineKind, interpreter: &Evaluator) -> Result<Self, EvalError> {
        let interpreter = std::ptr::from_ref(interpreter);
        CURRENT_TRAMPOLINE.with_borrow_mut(|current| {
            let caller = (current.as_ref())
                .filter(|outside| outside.interpreter == interpreter)
                .map(|outside| Rc::clone(&outside.run));
            let run = Rc::new(Trampoline {
                kind,
                caller,
                depth: (current.as_ref()).map_or(0, |outside| outside.run.depth + 1),
            });
            if run.depth > patina_core::walk::MAX_REENTRY_DEPTH {
                return Err(EvalError::reentry_too_deep());
            }
            let outside = current.replace(Running {
                run: Rc::clone(&run),
                interpreter,
            });
            Ok(Self { run, outside })
        })
    }

    pub(super) fn kind(&self) -> TrampolineKind {
        self.run.kind
    }

    /// Whether no other run of the interpreter is around this one.
    pub(super) fn is_outermost(&self) -> bool {
        self.run.caller.is_none()
    }

    /// The continuation of what this run is entered with, for a run whose value
    /// Rust waits for.
    pub(super) fn return_to_rust(&self) -> ContValue {
        ContValue::ReturnToRust {
            trampoline: Rc::clone(&self.run),
        }
    }

    /// Whether this run, the innermost, is the one that resumes a parked escape
    /// to a continuation of `target`. If it is not, the escape unwinds this run
    /// and asks the next one out.
    ///
    /// The one it was captured in, while that is running. Once it is over:
    ///
    /// - A callback's place is taken by the run its primitive was called in. The
    ///   call is over, but what is around it may not be: a second callback inside
    ///   it that brings back a first one must not leave it (#1517).
    /// - A form's is taken by the nearest form, which is a later one of the same file, or
    ///   else, like a callback's, by the run that the load was asked for in.
    /// - The outermost run takes what is left: there is nothing further out.
    pub(super) fn resumes(&self, target: &Rc<Trampoline>) -> bool {
        let mut target = target;
        while !self.is_inside(target) {
            let forms = target.kind == TrampolineKind::Form && self.kind() == TrampolineKind::Form;
            match &target.caller {
                Some(caller) if !forms => target = caller,
                _ => return forms || self.run.caller.is_none(),
            }
        }
        Rc::ptr_eq(target, &self.run)
    }

    /// Whether `run` is this run or one further out, and so still running.
    fn is_inside(&self, run: &Rc<Trampoline>) -> bool {
        let mut running = Some(&self.run);
        while let Some(this) = running {
            if Rc::ptr_eq(this, run) {
                return true;
            }
            running = this.caller.as_ref();
        }
        false
    }
}

impl Drop for TrampolineGuard {
    fn drop(&mut self) {
        let left = CURRENT_TRAMPOLINE.replace(self.outside.take());
        debug_assert!(
            left.is_some_and(|left| Rc::ptr_eq(&left.run, &self.run)),
            "trampolines leave in LIFO order"
        );
    }
}

/// The trampoline a capture or a jump is happening in.
///
/// # Panics
///
/// Outside of any run: only a step captures or jumps.
pub(super) fn current_trampoline() -> Rc<Trampoline> {
    CURRENT_TRAMPOLINE
        .with_borrow(|current| current.as_ref().map(|current| Rc::clone(&current.run)))
        .expect("a step runs on a trampoline")
}

/// The run that every other one of the current one's interpreter is inside.
///
/// # Panics
///
/// Outside of any run, as [`current_trampoline`] does.
pub(super) fn outermost_trampoline() -> Rc<Trampoline> {
    let mut run = current_trampoline();
    while let Some(caller) = &run.caller {
        run = Rc::clone(caller);
    }
    run
}

/// Whether `run` is the current trampoline.
pub(super) fn is_current_trampoline(run: &Rc<Trampoline>) -> bool {
    CURRENT_TRAMPOLINE.with_borrow(|current| {
        (current.as_ref()).is_some_and(|current| Rc::ptr_eq(&current.run, run))
    })
}

/// Whether any trampoline is running: whether this is a step's work, or was
/// asked for from outside.
pub(super) fn on_a_trampoline() -> bool {
    CURRENT_TRAMPOLINE.with_borrow(Option::is_some)
}

/// A callback's run has just returned a catchable error that every handler
/// it inherited declined (or there were none). The step that called the
/// primitive holds the *same* handlers, so it must not offer the error to
/// them again — R7RS 6.11 gives a secondary exception only the handlers
/// *outside* the one that returned, and re-routing ran that handler twice.
/// Set by `CallbackContext` on the way out, taken by the call site as soon
/// as the primitive returns, so it can never outlive the call it describes.
pub(super) fn mark_unhandled_in_callback() {
    UNHANDLED_IN_CALLBACK.with(|flag| flag.set(true));
}

pub(super) fn take_unhandled_in_callback() -> bool {
    UNHANDLED_IN_CALLBACK.with(|flag| flag.replace(false))
}

/// What is open around a run where Rust enters it.
#[derive(Clone, Copy)]
pub(super) struct Outside<'s> {
    pub prompts: &'s [PromptFrame],
    pub winds: &'s [DynamicWindRecord],
    /// A callback that is over when what is left of leaving it is resumed has no
    /// primitive to return to, and these are asked about that, as of any callback.
    pub handlers: HandlerChain,
}

impl Outside<'_> {
    /// Around a top-level form, and around a library's, which leaves no extents.
    pub(super) const NOTHING: Self = Outside {
        prompts: &[],
        winds: &[],
        handlers: HandlerChain::EMPTY,
    };
}

// ==================== Continuation values ====================
//
// Defined in patina-core because `CpsContinuation` stores a `ContEnv`; see the
// module docs there. Re-exported here so the evaluator keeps referring to them
// unqualified.
pub(super) use patina_core::TrampolineKind;
pub(super) use patina_core::cont_value::{ContEnv, ContValue, PromptFrame, SharedCont};
pub(super) use patina_core::handler_chain::HandlerChain;

// ==================== StepResult ====================

/// Result of a single evaluation step (for trampoline)
///
/// The CPS evaluator processes expressions one step at a time.
/// Each step either produces a final value or indicates the
/// next expression to evaluate.
///
/// Its trace (derived, #686) is the whole live machine state at a safe point,
/// which the trampoline lends to each collection through `StepRoots`. Pinned
/// by the sentinel test `every_step_result_field_is_traced`.
#[derive(Trace)]
pub(super) enum StepResult {
    /// Final value - evaluation is complete (as TaggedValue for efficient storage)
    Done(TaggedValue),
    /// Continue evaluation with a new expression and state
    Continue {
        expr: Rc<CpsExpr>,
        env: Rc<Environment>,
        /// A continuation's parameter and the value delivered to it, which
        /// `eval_one_step` binds in a frame of its own, a child of `env`,
        /// before `expr` runs, as it binds a `LetVal` temporary; `env` stays
        /// where a `define` binds (#680). Traced until then: the trampoline
        /// polls between the invocation and the step that binds it. `None`
        /// for a continuation that has no use for its value (#640).
        param: Option<(Rc<str>, TaggedValue)>,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: HandlerChain,
    },
    /// Invoke a continuation with a value (as TaggedValue for efficiency)
    InvokeContinuation {
        cont: ContValue,
        value: TaggedValue,
        env: Rc<Environment>,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: HandlerChain,
    },
    /// Apply a procedure
    ApplyProc {
        proc: TaggedValue,
        args: Vec<TaggedValue>,
        cont: ContValue,
        env: Rc<Environment>,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: HandlerChain,
    },
    /// Collect at a resumable primitive's call (`patina_primitives::Step::
    /// Collect`, #639), then invoke `cont` — the primitive's
    /// `ResumePrimitive` — with whether the collection ran. A step of its
    /// own so that the trampoline runs the collection at the top of its
    /// loop, where this step is the whole machine and the run's entry
    /// expression is at hand (`StepRoots`): the primitive's call is
    /// suspended, and nothing of it is on the Rust stack. A read that is
    /// about to wait comes here too, for its idle collection (5e.6, #1057).
    CollectAtCall {
        #[trace(skip, reason = "which collection")]
        at: patina_core::AtCall,
        cont: ContValue,
        env: Rc<Environment>,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: HandlerChain,
    },
    /// Load the library `name` names, a list of strings, at a built-in
    /// primitive's call (`patina_primitives::BuiltinStep::LoadLibrary`,
    /// #947), then resume the primitive with it: `cont` is its
    /// `ResumePrimitive`, which holds its state. A step of its own, as
    /// `CollectAtCall` is, so that the trampoline runs the load at the top
    /// of its loop with nothing of the primitive on the Rust stack. The load
    /// defers collection for good: 4e.8b lends the driver only to the VM's
    /// load stub (the owner's ruling of 2026-12-01 on #977's Q3, #948).
    LoadAtCall {
        name: TaggedValue,
        cont: ContValue,
        cont_env: ContEnv,
        prompt_stack: Vec<PromptFrame>,
        dynamic_winds: Vec<DynamicWindRecord>,
        exception_handlers: HandlerChain,
    },
}
