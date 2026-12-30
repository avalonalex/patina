use std::rc::Rc;

use crate::Trace;
use crate::cont_value::{ContValue, PromptFrame};
use crate::cps_expr::CpsExpr;
use crate::environment::Environment;
use crate::handler_chain::HandlerChain;
use crate::tagged_value::TaggedValue;

/// One run of the tree-walker's step loop: a trampoline.
///
/// A run is told from the others by its address (`Rc::ptr_eq`), and is held by
/// the continuations captured in it, so it can be named after it is over.
#[derive(Debug)]
pub struct Trampoline {
    /// What the run is for.
    pub kind: TrampolineKind,
    /// The run it was entered from, in one step of it; `None` for the
    /// interpreter's outermost.
    pub caller: Option<Rc<Trampoline>>,
    /// How many runs it is inside: its caller, its caller's, and so on, with
    /// those of any other interpreter that this one's outermost run is inside.
    pub depth: usize,
}

impl Trampoline {
    /// A run of its own, entered from `caller`.
    pub fn new(kind: TrampolineKind, caller: Option<Rc<Trampoline>>) -> Rc<Self> {
        let depth = caller.as_ref().map_or(0, |caller| caller.depth + 1);
        Rc::new(Trampoline {
            kind,
            caller,
            depth,
        })
    }
}

/// The callers that only this run held go one after another: each inside the
/// drop of the one before, thousands of them overflow the stack (#1520).
impl Drop for Trampoline {
    fn drop(&mut self) {
        let mut next = self.caller.take();
        while let Some(mut run) = next.and_then(Rc::into_inner) {
            next = run.caller.take();
        }
    }
}

/// What a run of the tree-walker's step loop is for, which says who goes on when
/// it is over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TrampolineKind {
    /// A form: a top-level one, or one of a library's body. The next form goes on.
    Form,
    /// What Rust asked for and waits for the value of: a primitive's callback, or
    /// code it has evaluated (`ApplyContext::eval_expr`). Its caller goes on.
    Callback,
}

/// A captured CPS continuation
///
/// In CPS, a continuation represents "what to do with a value". When captured
/// by `call/cc` or `shift`, the continuation becomes a first-class value that
/// can be stored and invoked later.
///
/// ## Full vs Delimited Continuations
///
/// - **Full continuation** (from `call/cc`): Captures everything from the call
///   site to the top level. When invoked, abandons the current computation.
///
/// - **Delimited continuation** (from `shift`): Captures only up to the nearest
///   enclosing `reset` prompt. When invoked, can return to the caller.
///
/// Its trace (derived, #686) reports the body's literals, the environment, the
/// dynamic state the continuation restores and the continuation it resumes
/// into. Pinned by the sentinel test `cps_continuation_fields`.
#[derive(Debug, Clone, Trace)]
pub struct CpsContinuation {
    /// The CPS expression representing the captured computation
    /// When the continuation is invoked with a value, this expression
    /// is evaluated with the value bound to `param`, if it has one.
    pub body: Rc<CpsExpr>,

    /// The parameter name that receives the value when continuation is invoked,
    /// or `None` where `body` does not use the value
    pub param: Option<Rc<str>>,

    /// The captured environment at the point of continuation capture
    pub env: Rc<Environment>,

    /// `Some(id)` for a composable continuation: its chain ends at the
    /// [`ContValue::PromptBoundary`] with this id, and invoking it pushes a
    /// [`PromptFrame`] with the same id so the chain returns to the invoker.
    /// `None` for a full continuation, whose invocation replaces the machine.
    ///
    /// The two share this type because they share everything else — a
    /// continuation chain and the dynamic state to run it under — and differ
    /// only in what the stacks below mean: a full continuation's are the
    /// whole stacks at capture, a composable one's are the slices *above*
    /// its prompt, appended to the invoke site's.
    #[trace(skip, reason = "a prompt id")]
    pub boundary: Option<u64>,

    /// The run of the step loop this continuation was captured in, or for an
    /// abort's landing the one its prompt was pushed in.
    ///
    /// This is the field a jump reads: the same run resumes the chain in
    /// place, and one further out is reached by unwinding the Rust stack to it,
    /// through the primitives whose callbacks are between (the escape). In place
    /// of a run that is over another one resumes the chain
    /// (`TrampolineGuard::resumes` in the tree-walker). The VM asks its frames;
    /// here a continuation is not a stack, so the answer is recorded.
    #[trace(skip, reason = "which run it is")]
    pub trampoline: Rc<Trampoline>,

    /// A composable continuation whose captured region crosses a primitive's
    /// callback: the capture ran inside the callback, the prompt sits outside
    /// it, so the chain reaches the callback's end (`ContValue::ReturnToRust`)
    /// before it reaches the prompt's boundary — the "return to the primitive,
    /// which then continues" between the two is Rust stack, not a continuation.
    /// The tree-walker refuses to resume it. The VM, whose callbacks run on the
    /// same machine, resumes such a region, and refuses where the callback
    /// returns with no primitive to take its value (#1048).
    #[trace(skip, reason = "a flag")]
    pub crosses_callback: bool,

    /// Dynamic wind handlers that were active when this continuation was captured
    /// These need to be reinstalled when the continuation is invoked
    pub dynamic_winds: Vec<DynamicWindRecord>,

    /// The prompts established where this continuation was captured, restored
    /// on re-entry exactly as `dynamic_winds` and `exception_handlers` are
    /// (`docs/VM_RUNTIME.md` §5.6, the first row: a `call/cc` capture saves
    /// all of the dynamic state). Until the tree-walker had a prompt API the
    /// arrival reset this to empty, which was harmless only because the stack
    /// was always empty.
    ///
    /// For a composable continuation these are the prompts *inside* the
    /// captured region, whose depths and handlers are relative to the region's
    /// base — an invoke adds the invoke site's back. Carrying them is what lets
    /// a resumed computation abort to a prompt its own code established (the
    /// VM's #163); relocating them is what keeps such an abort from truncating
    /// the invoke site's stacks at depths that meant something else (#164).
    pub prompt_stack: Vec<PromptFrame>,

    /// The exception handlers in effect where this continuation was captured;
    /// for a composable one, those of the region, which an invoke puts on the
    /// invoke site's ([`HandlerChain::region`]).
    ///
    /// Restored on re-entry, exactly like `dynamic_winds`. R7RS 6.11 makes the
    /// handlers part of the dynamic environment, so a continuation that
    /// does not carry them cannot restore the environment it names.
    ///
    /// The VM's `VmContinuation` has always carried them; the
    /// tree-walker's escape path reset it to empty on every re-entry, so a
    /// continuation captured under a handler came back without it. Two
    /// quarantined divergences were that gap and converge with this field.
    ///
    /// It is also what R7RS 7.3's `guard` will need (Track L triage families
    /// 22 and 28, in flight): that expansion jumps *out* of the raise point to
    /// run the clauses and, when none matches, back *in* to re-raise — and an
    /// empty stack on the way back turns the re-raise into "unhandled
    /// continuable exception".
    pub exception_handlers: HandlerChain,

    /// The continuation environment in scope where this was captured.
    ///
    /// The body may reference let-cont bindings by name, so re-entry has to
    /// restore them. This holds the evaluator's own `ContEnv` -- an `Rc` cons
    /// list, so capturing is a refcount bump and restoring is a move.
    ///
    /// It used to be a `Vec<(Rc<str>, Rc<CpsContinuation>)>` projection, on the
    /// stated grounds of keeping this crate dependency-free. That did not hold
    /// -- every payload of `ContValue` is already a `patina-core` type -- and
    /// the projection could only express `ContValue::Local`, so the other
    /// variants were either encoded under sentinel names or silently dropped.
    pub captured_cont_env: crate::cont_value::ContEnv,

    /// The continuation value to resume into, when it is not simply the
    /// `body`/`param`/`env` triple above.
    ///
    /// Effect-carrying variants -- `DynamicWindCleanup` above all -- cannot be
    /// flattened into a body: re-entry has to re-establish the wind cleanup, not
    /// just jump to the expression underneath. They used to be encoded as fake
    /// bindings named `__dw_after__` / `__dw_wind_id__` / `__dw_original__`
    /// behind a `__dynamic_wind_cleanup__` marker body, which three separate
    /// places had to recognise and decode. Now the value is simply stored.
    ///
    /// Traced even though every reify site today stores here a wrapper it
    /// read out of `captured_cont_env`, so the trace looks redundant. That is
    /// an accident of the construction sites, not an invariant anything
    /// enforces, and it is what hid this edge untraced for 1.6 days (#47): the
    /// sentinel test puts a value here that `captured_cont_env` does not hold.
    pub resume: Option<ContValue>,
}

/// Global counter for generating unique dynamic-wind IDs
static DYNAMIC_WIND_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Global counter for prompt boundary ids.
static PROMPT_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Mint a fresh prompt boundary identity, for a `PromptFrame` and the
/// `ContValue::PromptBoundary` that answers to it.
///
/// Not the prompt's *tag*: one tag serves any number of prompts, and a
/// composable continuation captured under one of them must come back to its
/// own frame, not to the innermost with that tag.
pub fn next_prompt_id() -> u64 {
    PROMPT_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
}

/// Mint a fresh `dynamic-wind` identity.
///
/// One counter for both backends, because both need the same thing and for
/// the same reason: a wind record has to be told apart from every other one
/// to find the common prefix of two wind stacks (R7RS §6.10). The `before`
/// thunk cannot serve — two `dynamic-wind` calls may share one closure — and
/// the depth cannot either, since the whole question is where two stacks stop
/// agreeing. Both backends mint identities through the shared record constructor.
pub fn next_dynamic_wind_id() -> u64 {
    DYNAMIC_WIND_COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
}

/// The dynamic extent of a `dynamic-wind` call, in either backend: the call's
/// identity, its two thunks, and what its dynamic environment had besides the
/// records below this one. R7RS 6.10: "The before and after thunks are called in
/// the same dynamic environment as the call to dynamic-wind", so a continuation
/// jump that runs one puts that environment back first. One that ran under what
/// was in effect at the jump would, after a `guard` has fired, no longer have the
/// guard's handler, and an `after` thunk that raised went uncaught instead of
/// reaching the guard a second time (Track L §6, the `finally` rule).
///
/// A record is `Copy`: five words. A record that a composable continuation
/// carries is moved to the place of each invoke with the rest of the region.
///
/// Its trace reports both thunks and the handlers, pinned: a handler
/// reachable only from a record is live for as long as the record can still
/// run a thunk.
#[derive(Debug, Clone, Copy, Trace)]
pub struct DynamicWindRecord {
    /// Identity of the `dynamic-wind` call this record came from, minted by
    /// [`next_dynamic_wind_id`].
    ///
    /// Compare stack prefixes positionally: an id is unique per invocation
    /// but may repeat within one live stack when a composable continuation
    /// appends its captured records. Do not use ids as unique stack keys.
    #[trace(skip, reason = "a number minted per `dynamic-wind` call")]
    pub id: u64,
    /// The "before" thunk to call when entering this dynamic extent
    pub before: TaggedValue,
    /// The "after" thunk to call when leaving this dynamic extent
    pub after: TaggedValue,
    /// The exception handlers in effect where `dynamic-wind` was called
    /// (R7RS 6.11).
    pub handlers: HandlerChain,
    /// How many prompts there were where `dynamic-wind` was called: the `after`
    /// thunk finds those, and none that was made inside the extent (#1273).
    #[trace(skip, reason = "a count")]
    pub prompts: usize,
}

impl DynamicWindRecord {
    /// A record with a fresh identity for a `dynamic-wind` call made under
    /// `handlers` and inside `prompts` prompts.
    pub fn new(
        before: TaggedValue,
        after: TaggedValue,
        handlers: HandlerChain,
        prompts: usize,
    ) -> Self {
        Self {
            id: next_dynamic_wind_id(),
            before,
            after,
            handlers,
            prompts,
        }
    }
}

/// The next action of a full continuation jump (including an abort landing).
/// Backends own the resumable thunk call and dynamic-state installation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindStep {
    /// Pop the innermost live record before calling its after thunk.
    Exit,
    /// Call this target record's before thunk, then push it on return.
    Enter(usize),
    /// Install the target machine state and deliver the jump's value.
    Arrive,
}

/// Shared traversal policy for stacks ordered outermost first. Identity is
/// per dynamic-wind invocation, never thunk equality or stack depth. Recompute
/// after each resumable thunk; a thunk can abandon the transfer. Composable
/// invocation appends extents and must not use this replacement policy.
pub fn next_wind_step<T>(current: &[T], target: &[T], id: impl Fn(&T) -> u64) -> WindStep {
    next_wind_step_by_id(current.iter().map(&id), target.iter().map(&id))
}

/// [`next_wind_step`] over the two stacks' identities, outermost first: for
/// a backend whose target stack is not a slice of records, as the VM's is
/// not since its captured extents became heap words (GC stage 4e.4, #944).
pub fn next_wind_step_by_id(
    current: impl ExactSizeIterator<Item = u64>,
    target: impl ExactSizeIterator<Item = u64>,
) -> WindStep {
    let (current_len, target_len) = (current.len(), target.len());
    let common = current.zip(target).take_while(|(a, b)| a == b).count();
    if current_len > common {
        WindStep::Exit
    } else if current_len < target_len {
        WindStep::Enter(current_len)
    } else {
        WindStep::Arrive
    }
}

#[cfg(test)]
mod wind_policy_tests {
    use super::{WindStep, next_wind_step};

    #[test]
    fn sibling_extents_exit_inside_out_then_enter_outside_in() {
        let target = [1, 4, 5];
        let mut live = vec![1, 2, 3];
        let mut steps = Vec::new();
        loop {
            let step = next_wind_step(&live, &target, |id| *id);
            steps.push(step);
            match step {
                WindStep::Exit => {
                    live.pop();
                }
                WindStep::Enter(i) => live.push(target[i]),
                WindStep::Arrive => break,
            }
        }
        assert_eq!(
            steps,
            [
                WindStep::Exit,
                WindStep::Exit,
                WindStep::Enter(1),
                WindStep::Enter(2),
                WindStep::Arrive
            ]
        );
        assert_eq!(next_wind_step::<u64>(&[], &[], |id| *id), WindStep::Arrive);
        assert_eq!(next_wind_step(&[1], &[2], |id| *id), WindStep::Exit);
    }
}

#[cfg(test)]
mod run_tests {
    use super::{Trampoline, TrampolineKind};

    /// A continuation may be the last to hold the runs it was captured inside,
    /// each held by the next (#1520).
    #[test]
    fn a_long_chain_of_runs_is_dropped_on_a_small_stack() {
        std::thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(|| {
                let mut run = Trampoline::new(TrampolineKind::Form, None);
                for _ in 0..100_000 {
                    run = Trampoline::new(TrampolineKind::Callback, Some(run));
                }
                assert_eq!(run.depth, 100_000);
                let kept = run.caller.clone().expect("it has one");
                drop(run);
                assert_eq!(kept.depth, 99_999, "a run that is held stays");
                drop(kept);
            })
            .expect("spawn")
            .join()
            .expect("dropped without overflowing");
    }
}
