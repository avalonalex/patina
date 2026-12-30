//! Continuation values for the CPS evaluator.
//!
//! These live in `patina-core` rather than in the tree-walker because
//! `CpsContinuation` has to store one: a captured continuation's body may refer
//! to continuation bindings that were in scope where it was captured, and those
//! bindings are `ContValue`s.
//!
//! They used to be projected into a `Vec<(Rc<str>, Rc<CpsContinuation>)>` to
//! keep this crate free of the dependency. That projection could only represent
//! `ContValue::Local`, so every other variant had to be smuggled through it
//! under sentinel names or dropped -- which is what stranded continuation
//! binders and produced "Undefined variable: k_N" on a `guard` nested inside
//! another exception handler. Storing the real type removes the encoding, and
//! with it the capture/restore/reify special-casing that surrounded it.
//!
//! Nothing here depends on the tree-walker: every payload is a `patina-core`
//! type, which is why the original circular-dependency concern did not hold.

use crate::cps_expr::CpsExpr;
use crate::environment::{Environment, RC_COUNTS};
use crate::handler_chain::HandlerChain;
use crate::tagged_value::TaggedValue;
use crate::{CpsContinuation, DynamicWindRecord, Trace, Trampoline};
use rustc_hash::FxHashSet;
use smallvec::SmallVec;
use std::fmt;
use std::mem::size_of;
use std::rc::Rc;

// ==================== ContEnv ====================

/// Persistent linked-list environment for continuation bindings.
///
/// Optimized for the CPS evaluator's access pattern:
/// - O(1) snapshot (clone) — just an Rc increment
/// - O(1) insert (prepend) — allocates one small node
/// - O(n) lookup — linear scan, but n is typically ≤ 5
///
/// This replaces `HashMap<Rc<str>, ContValue>` which was responsible for
/// ~48% of CPU time due to clone/drop/malloc/free cycles on every CPS step.
/// For small n, linear scan outperforms HashMap (no hashing, no bucket allocation).
#[derive(Clone)]
pub struct ContEnv(Rc<ContEnvNode>);

enum ContEnvNode {
    Empty,
    Entry {
        name: Rc<str>,
        value: ContValue,
        rest: Rc<ContEnvNode>,
    },
}

impl Default for ContEnv {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ContEnvNode {
    /// #617's rule, for the chain a program's recursion builds (#725). A
    /// continuation's environment holds the continuation it returns to,
    /// whose own environment holds the next, so the chain is as deep as the
    /// recursion. Dropped at once, it recursed a level at a time, and 300,000
    /// levels overflowed the main thread's stack: abandoned by an escape or
    /// an uncaught error, or freed with a continuation object a collection
    /// found dead. With no room left, the children go to `drop_deep`, which
    /// finishes on a new segment.
    fn drop(&mut self) {
        let ContEnvNode::Entry { value, rest, .. } = self else {
            return;
        };
        if crate::walk::has_stack_room() {
            return;
        }
        let value = std::mem::replace(value, ContValue::Halt);
        let rest = std::mem::replace(rest, Rc::new(ContEnvNode::Empty));
        crate::walk::drop_deep((value, rest));
    }
}

thread_local! {
    /// The one `Empty` node every empty `ContEnv` shares.
    ///
    /// Applying a procedure starts its body with a fresh continuation
    /// environment, so `new` runs once per call; allocating a node that
    /// carries nothing, only to drop it a few steps later, was a malloc and a
    /// free per call. The node is immutable and its identity is used only for
    /// GC dedup, so one shared node is indistinguishable from many.
    static EMPTY_CONT_ENV: Rc<ContEnvNode> = Rc::new(ContEnvNode::Empty);
}

impl ContEnv {
    /// Create an empty continuation environment.
    pub fn new() -> Self {
        ContEnv(EMPTY_CONT_ENV.with(Rc::clone))
    }

    /// Look up a continuation by name. Returns the most recently inserted
    /// binding for the given name (shadowing earlier bindings).
    pub fn get(&self, key: &str) -> Option<&ContValue> {
        let mut current: &ContEnvNode = &self.0;
        loop {
            match current {
                ContEnvNode::Empty => return None,
                ContEnvNode::Entry { name, value, rest } => {
                    if name.as_ref() == key {
                        return Some(value);
                    }
                    current = rest;
                }
            }
        }
    }

    /// Insert a new binding, returning a new ContEnv that shadows
    /// any existing binding with the same name.
    /// The original ContEnv is unchanged (persistent/functional).
    pub fn insert(&self, name: Rc<str>, value: ContValue) -> ContEnv {
        ContEnv(Rc::new(ContEnvNode::Entry {
            name,
            value,
            rest: Rc::clone(&self.0),
        }))
    }

    /// Iterate over all bindings (may include shadowed entries).
    /// Yields entries from most-recently-inserted to oldest.
    pub fn iter(&self) -> ContEnvIter<'_> {
        ContEnvIter { current: &self.0 }
    }

    /// Identity of this chain's head node, for GC dedup. Chains are shared by
    /// `Rc`, so tracing must memoize on this or go exponential — see
    /// `walks::cont_env`.
    pub fn gc_identity(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }
}

impl fmt::Debug for ContEnv {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContEnv{{")?;
        let mut first = true;
        for (name, _) in self.iter() {
            if !first {
                write!(f, ", ")?;
            }
            write!(f, "{}", name)?;
            first = false;
        }
        write!(f, "}}")
    }
}

/// Iterator over ContEnv bindings.
pub struct ContEnvIter<'a> {
    current: &'a ContEnvNode,
}

impl<'a> Iterator for ContEnvIter<'a> {
    type Item = (&'a Rc<str>, &'a ContValue);

    fn next(&mut self) -> Option<Self::Item> {
        match self.current {
            ContEnvNode::Empty => None,
            ContEnvNode::Entry { name, value, rest } => {
                self.current = rest;
                Some((name, value))
            }
        }
    }
}

// ==================== SharedCont ====================

/// The continuation a [`ContValue`] goes on to when it has done what it is
/// for: the one of the `dynamic-wind`, `call-with-values` or
/// `with-exception-handler` call it is a step of.
///
/// Shared, so that a clone copies one pointer. The evaluator clones a
/// continuation each time it is looked up by name, once a call, and it was a
/// `Box` until #769, whose clone copied every wrapper beneath it: a recursion
/// through one of those calls took time quadratic in its depth.
#[derive(Debug, Clone)]
pub struct SharedCont(Rc<ContValue>);

impl SharedCont {
    pub fn new(cont: ContValue) -> Self {
        SharedCont(Rc::new(cont))
    }

    /// The continuation itself, to go on with.
    pub fn take(mut self) -> ContValue {
        match Rc::get_mut(&mut self.0) {
            Some(cont) => std::mem::replace(cont, ContValue::Halt),
            None => ContValue::clone(&self.0),
        }
    }
}

impl std::ops::Deref for SharedCont {
    type Target = ContValue;

    fn deref(&self) -> &ContValue {
        &self.0
    }
}

impl Drop for SharedCont {
    /// [`ContEnvNode`]'s rule, for a chain of these: a recursion whose calls
    /// are each in tail position in a `dynamic-wind`'s body leaves one as deep
    /// as itself, with no environment between (#769).
    fn drop(&mut self) {
        if crate::walk::has_stack_room() {
            return;
        }
        if let Some(cont) = Rc::get_mut(&mut self.0) {
            crate::walk::drop_deep(std::mem::replace(cont, ContValue::Halt));
        }
    }
}

// ==================== The levels a capture holds (#656) ====================

/// What one continuation level holds beside its frames (#991, ruling 6
/// (ii)): two continuation-environment nodes — the continuation's own entry,
/// and the entry binding it as the callee's return — each in its `Rc`'s
/// allocation. 208 B on a 64-bit target, pinned by
/// `level_link_bytes_is_two_continuation_entries`. Charged at capture and
/// counted at mark where marking reaches the frame as a live continuation's
/// level, through the frame's
/// [`STAMP_LEVEL`](crate::environment::STAMP_LEVEL)
/// (`Environment::count_level_at_mark`). A wrapper-only chain
/// and the code are not charged. It replaces #656's estimate of a whole
/// level, 900 B, whose frames the frame account now charges at what they
/// hold.
pub(crate) const LEVEL_LINK_BYTES: usize = 2 * (RC_COUNTS + size_of::<ContEnvNode>());

/// What [`CpsContinuation::charge_levels`] found: the levels it was the first
/// in its epoch to take, and the bytes they and the frames charged with them
/// add to the frame account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LevelCharge {
    pub(crate) levels: usize,
    pub(crate) bytes: usize,
}

impl ContValue {
    /// The local continuation this value delivers to in the end, as the
    /// frame it resumes in and the continuation environment it resumes
    /// under: itself, or the one inside its wrappers. `None` where the chain
    /// ends, or goes on through something a capture reaches another way: a
    /// prompt's boundary, whose frame the capture's prompt stack holds, and a
    /// captured continuation, which was charged when it was made.
    ///
    /// Every variant is named, so a new one does not compile here until it
    /// says where its chain goes on. Marking asks it too, to count the links
    /// of the levels a live continuation holds (`walks::drain`).
    pub(crate) fn level(&self) -> Option<(&Rc<Environment>, &ContEnv)> {
        let mut value = self;
        loop {
            value = match value {
                ContValue::Local {
                    param: _,
                    body: _,
                    env,
                    cont_env,
                } => return Some((env, cont_env)),
                ContValue::CallWithValuesConsumer {
                    consumer: _,
                    original_cont,
                }
                | ContValue::ForceCache {
                    promise: _,
                    original_cont,
                }
                | ContValue::ResumePrimitive {
                    index: _,
                    state: _,
                    original_cont,
                }
                | ContValue::DynamicWindCleanup {
                    after: _,
                    wind_id: _,
                    original_cont,
                }
                | ContValue::DynamicWindSetup {
                    before: _,
                    after: _,
                    body: _,
                    original_cont,
                }
                | ContValue::DynamicWindAfterDone {
                    result_value: _,
                    original_cont,
                }
                | ContValue::ExceptionHandlerCleanup { original_cont }
                | ContValue::RaiseHandlerReturn {
                    continuable: _,
                    original_exception: _,
                    original_cont,
                } => original_cont,
                ContValue::AbortLanding {
                    handler: _,
                    tag: _,
                    one: _,
                    cont,
                }
                | ContValue::ComposableInvokeStep {
                    target: _,
                    value: _,
                    index: _,
                    cont,
                } => cont,
                ContValue::Captured(_)
                | ContValue::Halt
                | ContValue::ReturnToRust { trampoline: _ }
                | ContValue::Jump {
                    entered: _,
                    value: _,
                    target: _,
                }
                | ContValue::PromptBoundary { id: _ }
                | ContValue::ExitLanding { status: _ } => return None,
            };
        }
    }
}

/// The walk [`CpsContinuation::charge_levels`] makes: the epoch it charges
/// in, the levels and bytes charged so far, the continuation environments
/// still to walk, and the ones under a namespace's continuation that this
/// walk has entered.
///
/// The stack is inline for the usual capture, which queues one or two; the
/// set allocates only when the walk meets a namespace's continuation.
struct LevelWalk<'a> {
    epoch: u32,
    levels: usize,
    bytes: usize,
    pending: SmallVec<[&'a Rc<ContEnvNode>; 8]>,
    entered: FxHashSet<*const ContEnvNode>,
}

impl<'a> LevelWalk<'a> {
    fn new(epoch: u32) -> Self {
        LevelWalk {
            epoch,
            levels: 0,
            bytes: 0,
            pending: SmallVec::new(),
            entered: FxHashSet::default(),
        }
    }

    /// Charges a frame a level heads: its chain, parent-first, and then its
    /// links, if no walk this epoch took the level. Answers whether it did.
    fn level(&mut self, env: &Environment) -> bool {
        self.bytes += env.charge_captured(self.epoch);
        if !env.mark_level(self.epoch) {
            return false;
        }
        self.levels += 1;
        self.bytes += LEVEL_LINK_BYTES;
        true
    }

    /// Charges the level `value` delivers to, if no walk this epoch took it,
    /// and queues what that level returns into. `rest` is what follows
    /// `value` in the continuation environment it was read from, which the
    /// walk goes on to anyway: a `let-cont`'s entry is followed by the
    /// environment its continuation was defined under.
    fn value(&mut self, value: &'a ContValue, rest: Option<&Rc<ContEnvNode>>) {
        let Some((env, cont_env)) = value.level() else {
            return;
        };
        let below = &cont_env.0;
        let follows = rest.is_some_and(|rest| Rc::ptr_eq(rest, below));
        if env.is_namespace() {
            // A top-level form's continuation, a library body's or an
            // `eval`'s: no frame to stamp, so each walk goes through it, once.
            if follows || !self.entered.insert(Rc::as_ptr(below)) {
                return;
            }
        } else {
            if !self.level(env) {
                // A level some walk this epoch took, or marking found: stop.
                return;
            }
            if follows {
                return;
            }
        }
        self.pending.push(below);
    }
}

impl CpsContinuation {
    /// The level frames marking counts this capture's links at (#991): its
    /// own frame, unless a namespace, and the level each of its resume and
    /// prompts delivers to — where [`CpsContinuation::charge_levels`]
    /// starts. The levels below them are in continuation environments, which
    /// marking walks entry by entry.
    pub(crate) fn for_each_level(&self, mut f: impl FnMut(&Environment)) {
        if !self.env.is_namespace() {
            f(&self.env);
        }
        let below = self
            .resume
            .iter()
            .chain(self.prompt_stack.iter().map(|prompt| &prompt.cont));
        for value in below {
            if let Some((env, _)) = value.level() {
                f(env);
            }
        }
    }

    /// Charges this capture, in `epoch`, for the continuation levels it holds
    /// that no walk in that epoch took, and for their frames (#991, ruling
    /// 6): each level frame's chain at [`Environment::frame_bytes`], charged
    /// parent-first ([`Environment::charge_captured`]), and
    /// [`LEVEL_LINK_BYTES`] a level. What `Heap::alloc_continuation` adds to
    /// the frame account.
    ///
    /// A level is a frame some pending continuation resumes in. The walk
    /// starts at the capture's own and follows each level to the one it
    /// returns into, through the continuation environments, and stops at the
    /// first level frame whose stamp has
    /// [`STAMP_LEVEL`](crate::environment::STAMP_LEVEL) this epoch: either a
    /// walk in this epoch took it and walked what lies below it, since a
    /// frame belongs to one call and a call returns into one continuation,
    /// or marking re-stamped it, so it was a level the account already
    /// holds. A frame charged this epoch only by a closure has no level
    /// flag: the walk adds its links and goes on. So a tail that many
    /// captures share is charged once in an epoch, and once more only for
    /// what marking did not reach. Marking keeps a level flag only on a frame
    /// it reaches as the level of a continuation it found live
    /// ([`CpsContinuation::for_each_level`], a pending local continuation in
    /// a continuation environment), and counts its links there; a frame that
    /// outlived its capture through a closure loses the flag, so its dead
    /// links leave L, and a later capture through it takes the level afresh.
    /// (The one frame that is not a call's
    /// is a raw frame a host has `eval` run in, #831: the walk ends there
    /// too, and misses what a later evaluation in it returns into.)
    ///
    /// A loop over a stack of its own, since a chain is as deep as the
    /// program's recursion (#725).
    ///
    /// What it passes at every capture, stamped or not: the capturing call's
    /// own pending continuations, and every wrapper above the first frame it
    /// meets, since a wrapper has no stamp. A recursion through
    /// `call-with-values` in tail position is a chain of wrappers with no
    /// frame between them, so there a capture costs the chain's length: 20,000
    /// captures under 10,000 such wrappers run 3.0 G instructions. (They ran
    /// 53.7 G until #769, when every call copied the chain.)
    pub(crate) fn charge_levels(&self, epoch: u32) -> LevelCharge {
        let mut walk = LevelWalk::new(epoch);
        // The capture is a local continuation taken apart: its frame, a
        // level, and the environment its body resumes under, which is walked
        // whatever the frame says.
        if !self.env.is_namespace() {
            walk.level(&self.env);
        }
        walk.pending.push(&self.captured_cont_env.0);
        // A wrapper the capture resumes into, and where each of its prompts'
        // bodies returns: a chain ends at its prompt's boundary, and goes on
        // from the prompt's frame.
        if let Some(resume) = &self.resume {
            walk.value(resume, None);
        }
        for prompt in &self.prompt_stack {
            walk.value(&prompt.cont, None);
        }
        while let Some(mut node) = walk.pending.pop() {
            while let ContEnvNode::Entry {
                name: _,
                value,
                rest,
            } = &**node
            {
                walk.value(value, Some(rest));
                node = rest;
            }
        }
        LevelCharge {
            levels: walk.levels,
            bytes: walk.bytes,
        }
    }
}

// ==================== PromptFrame ====================

/// A prompt on the tree-walker's prompt stack.
///
/// A prompt is a *boundary in the continuation*: the prompt body runs with
/// [`ContValue::PromptBoundary`] as its continuation rather than the
/// caller's, and the caller's lives here. Reaching the boundary pops this
/// frame and delivers to `cont`. That is what makes a delimited continuation
/// simple to capture — it is the aborting call's own continuation chain,
/// which ends at the boundary — and simple to compose: invoking one pushes a
/// frame of its own with the invoke site's continuation in `cont`, so the
/// chain returns to the invoker when it reaches its boundary.
///
/// The VM keeps the same three-stack position (`docs/VM_RUNTIME.md` §2.3);
/// there is no frame depth here because a CPS continuation is not a stack.
#[derive(Debug, Clone, Trace)]
pub struct PromptFrame {
    /// Which boundary this frame answers to. A `call-with-continuation-prompt`
    /// mints one; a composable invoke re-uses the id its continuation's
    /// chain ends at, so the same chain can be resumed any number of times,
    /// nested or not, and each resumption's boundary finds its own frame.
    #[trace(skip, reason = "a prompt id")]
    pub id: u64,
    /// The tag an `abort-current-continuation` searches for.
    ///
    /// `None` for the frame a composable invoke pushes: a delimited
    /// continuation does not include its prompt (Racket, Guile and the VM
    /// agree), so an abort inside the resumed computation must find the
    /// enclosing prompt with that tag at the invoke site, or none.
    /// The tag object's word, compared by `eq?` (4g.2, #1020).
    pub tag: Option<TaggedValue>,
    /// The prompt's handler, called with an abort's values (#1029), or `#f`
    /// for the default handler.
    /// `#f` when the call gave none, and for an invoke's frame.
    pub handler: TaggedValue,
    /// Where the body's value goes on normal return, and where the handler's
    /// value goes after an abort.
    pub cont: ContValue,
    /// `dynamic_winds.len()` when the prompt was pushed: an abort travels to
    /// this depth, and a delimited capture carries the records above it.
    #[trace(skip, reason = "a depth")]
    pub wind_depth: usize,
    /// The run of the step loop the prompt was pushed in — see
    /// [`CpsContinuation::trampoline`](crate::CpsContinuation::trampoline).
    /// An abort's landing is a jump to *this* trampoline, whatever trampoline
    /// the abort itself runs on: an abort from inside a primitive's callback
    /// to a prompt outside it must unwind through the primitive.
    #[trace(skip, reason = "which run it is")]
    pub trampoline: Rc<Trampoline>,
    /// The exception handlers in effect where the prompt was made: those its
    /// handler runs under, once an abort has landed (#922). The ones installed
    /// since are the part of the chain above this one, which a delimited capture
    /// carries (#1212).
    pub handlers: HandlerChain,
}

// ==================== ContValue ====================

/// Continuation values used during CPS evaluation
///
/// Continuations can be either:
/// - A CpsExpr body with captured environment (for LetCont-defined continuations)
/// - A first-class continuation value (for captured continuations)
/// - The halt continuation (program end)
/// - Special continuations for CPS-aware primitives
///
/// Its trace reports what a variant holds and carries on with the
/// continuation the variant wraps, its `tail`, in a loop: most variants
/// differ only in what they report before handing off, and a chain can be as
/// deep as the program's recursion. Local continuation environments and
/// captured continuations go on the visitor's worklists. Pinned by the
/// sentinel test `cont_value_variants`.
#[derive(Debug, Clone, Trace)]
pub enum ContValue {
    /// A local continuation defined by LetCont
    Local {
        /// `None` where the body does not use the value (`CpsExprKind::LetCont`).
        param: Option<Rc<str>>,
        body: Rc<CpsExpr>,
        env: Rc<Environment>,
        /// The continuation environment at the point where this continuation was defined.
        /// This is needed because the continuation body may reference other continuations
        /// that were in scope when the let-cont was evaluated.
        cont_env: ContEnv,
    },
    /// A captured first-class continuation.
    ///
    /// Never constructed by the current evaluator: `reify_continuation`
    /// flattens a `Local` into the `CpsContinuation`'s own fields and stores
    /// effect-carrying wrappers in its `resume` field instead. Retained
    /// because first-class continuation work (Track Q Q2) will construct it;
    /// invoking one decodes the `CpsContinuation` with the same decoder the
    /// escape path uses (`continuation_cont_value` in the tree-walker).
    Captured(Rc<CpsContinuation>),
    /// The halt continuation - returns final value
    Halt,
    /// The end of what Rust asked for on a run of its own, a primitive's
    /// callback nearly always: the value is the Rust caller's, which waits for
    /// it beneath the run `trampoline`.
    ///
    /// Only that run can give it: once it is over its caller has gone on, or was
    /// left, and Rust code cannot be gone back to. A continuation captured in the
    /// callback can still bring the chain here later, and then the return is an
    /// error a program can catch, raised where the primitive was called (#1517).
    /// The VM has a frame in this place (`RefuseReturn`).
    ReturnToRust {
        #[trace(skip, reason = "which run it is")]
        trampoline: Rc<Trampoline>,
    },
    /// Special continuation for call-with-values
    /// When the producer returns, unpack its values and call the consumer
    CallWithValuesConsumer {
        consumer: TaggedValue,
        #[trace(tail)]
        original_cont: SharedCont,
    },
    /// Special continuation for force
    /// When the thunk returns, cache the value and continue. Holds the
    /// promise *object*, not its box: a force nested inside the thunk can
    /// re-point the promise at another box (`Heap::promise_update`), so the
    /// box is looked up again when the thunk returns.
    ForceCache {
        promise: TaggedValue,
        #[trace(tail)]
        original_cont: SharedCont,
    },
    /// A resumable primitive's call has returned: resume the primitive at
    /// registry `index` with the `state` it kept and the value, then carry on
    /// with `original_cont` — the tree-walker's form of the VM's
    /// `resume_stub` (`patina_primitives::Step`, #477, #478). A continuation
    /// captured in the call carries this, so re-entered after the primitive
    /// returned it resumes the primitive again.
    ResumePrimitive {
        #[trace(skip, reason = "an index into the primitive registry")]
        index: usize,
        state: TaggedValue,
        #[trace(tail)]
        original_cont: SharedCont,
    },
    // Note: ParameterizeCleanup has been removed.
    // Parameterize is now a macro using dynamic-wind (lib/scheme/base/parameters.scm)
    /// Special continuation for dynamic-wind cleanup
    /// When the body returns, pop the wind record, call after thunk, and continue
    DynamicWindCleanup {
        /// The "after" thunk to call when leaving this dynamic extent (as TaggedValue)
        after: TaggedValue,
        /// The wind record ID to pop (for verification)
        #[trace(skip, reason = "a number minted per `dynamic-wind` call")]
        wind_id: u64,
        #[trace(tail)]
        original_cont: SharedCont,
    },
    /// The `before` thunk of a `dynamic-wind` call is running. When it returns,
    /// the extent is entered: its record is made and pushed, and `body` called.
    ///
    /// The record is made then and not at the call, as the VM's `PushWind` does:
    /// a composable continuation captured in the thunk is resumed under other
    /// handlers and inside other prompts, and those are the extent's.
    DynamicWindSetup {
        /// The `before` thunk, for the record.
        before: TaggedValue,
        /// The `after` thunk, for the record and for the body's return.
        after: TaggedValue,
        /// The body thunk to call.
        body: TaggedValue,
        /// The `dynamic-wind` call's continuation.
        #[trace(tail)]
        original_cont: SharedCont,
    },
    /// Special continuation for dynamic-wind after thunk completion
    /// After the "after" thunk returns, continue with the saved body result
    DynamicWindAfterDone {
        /// The result from the body (to pass through, as TaggedValue for efficiency)
        result_value: TaggedValue,
        #[trace(tail)]
        original_cont: SharedCont,
    },
    /// A continuation jump in progress: `value` is on its way to `target`,
    /// and a wind thunk between here and there is running. When the thunk
    /// returns, the next one runs; when none is left, the escape is parked
    /// and the Rust stack unwinds to the outermost trampoline.
    ///
    /// The thunks run as ordinary steps, with this as their continuation, so
    /// a raise inside one finds its handlers on the same trampoline and a
    /// continuation captured inside one can be re-entered — a `guard` that
    /// declines re-enters the thunk through its `handler-k`, and the thunk
    /// then completes and the jump lands. They used to run on a nested
    /// trampoline with an empty environment, where a raise was fatal and a
    /// re-entry after the nested frame had unwound reached its end and
    /// ended the program with the thunk's value.
    Jump {
        /// The record whose `before` thunk just ran and whose extent is now
        /// entered — pushed when this continuation is reached, as
        /// `DynamicWindSetup` pushes after a `dynamic-wind` call's before
        /// thunk. `None` after an `after` thunk: its record was popped before
        /// it ran, so a second jump from inside it cannot run it again.
        entered: Option<DynamicWindRecord>,
        /// The value to deliver to `target`.
        value: TaggedValue,
        /// The continuation being jumped to.
        target: Rc<CpsContinuation>,
    },
    /// Special continuation for with-exception-handler cleanup
    /// When the thunk completes normally, take its handler off and continue
    ExceptionHandlerCleanup {
        #[trace(tail)]
        original_cont: SharedCont,
    },
    /// Special continuation for raise when handler returns
    /// For non-continuable raise: if handler returns, raise secondary exception
    /// For continuable raise: handler's return value continues from raise-continuable
    RaiseHandlerReturn {
        /// Whether this was a continuable raise
        #[trace(skip, reason = "a flag")]
        continuable: bool,
        /// For non-continuable: the original exception (to include in secondary error)
        original_exception: Option<TaggedValue>,
        /// For continuable: the continuation to continue with
        #[trace(tail)]
        original_cont: SharedCont,
    },
    /// The continuation of a prompt body: the boundary a delimited
    /// continuation is delimited by.
    ///
    /// Reaching it pops the [`PromptFrame`] with this `id` and delivers the
    /// value to that frame's `cont`. The frame is looked up by id rather than
    /// taken from the top so that a mismatch is an internal error and not a
    /// silent misdelivery; in a consistent machine it *is* the top, because
    /// every transfer that changes the continuation also sets the prompt
    /// stack to match — a full invoke restores its snapshot, an abort cuts
    /// back to below its prompt, a composable invoke pushes.
    PromptBoundary {
        #[trace(skip, reason = "a prompt id")]
        id: u64,
    },
    /// Where an abort lands: call the prompt's handler with the abort's
    /// values, in tail position, its result going to the prompt's own
    /// continuation (#1029). The values travel as the jump's value: the one
    /// value itself when `one`, otherwise a list of them. A `#f` handler is
    /// the default handler, which takes one thunk and calls it under a prompt
    /// of `tag` whose handler is the default again, as Racket's and SRFI
    /// 226's do.
    ///
    /// The abort *travels* here through `jump_to_continuation`, which is what
    /// runs the after-thunks of every extent between the abort and its
    /// prompt, each under its own record's handlers (the VM's #165).
    /// The arrival restores the dynamic environment below the prompt, so the
    /// handler runs there — which is A1 in `docs/VM_RUNTIME.md` §5.6.
    AbortLanding {
        /// The prompt's handler, or `#f` for the default handler.
        handler: TaggedValue,
        /// The prompt's tag, which the default handler's prompt carries.
        tag: TaggedValue,
        /// Whether the jump's value is the abort's one value, or a list of
        /// its values.
        #[trace(skip, reason = "a flag")]
        one: bool,
        /// The prompt's continuation, which the handler's value goes to.
        #[trace(tail)]
        cont: SharedCont,
    },
    /// Where an `exit` lands: every extent has been left, so the process ends
    /// with `status`.
    ///
    /// The exit *travels* here through `jump_to_continuation` like any jump,
    /// which is what runs the after thunk of every outstanding `dynamic-wind`
    /// first (R7RS 6.14, #336); the arrival ends the process rather than
    /// resuming anything.
    ExitLanding {
        /// The status the process ends with.
        #[trace(skip, reason = "an exit status")]
        status: i32,
    },
    /// A composable invoke in progress: the `before` thunk of the captured
    /// extent at `index` has just returned, so its record is entered now and
    /// the next one's thunk runs, until the chain itself can be resumed with
    /// `value`.
    ///
    /// The thunks run as ordinary steps with this as their continuation, so
    /// a continuation captured inside one and re-entered later finishes the
    /// thunk and then the invoke — the analogue of the VM's
    /// `ResumeComposableInvoke` stub, and of `Jump` for a full continuation's
    /// travel. Not `Jump` itself: a jump's thunks run under their record's
    /// own handlers because the target replaces the machine, while an
    /// invoke's target *extends* it, so these run under the handlers that
    /// their record has inside the region, on top of the invoke site's. Both
    /// backends pin that in `tests/scheme/control/prompts.scm`.
    ComposableInvokeStep {
        /// The delimited continuation being invoked.
        target: Rc<CpsContinuation>,
        /// The value to deliver into the captured chain once every extent
        /// has been re-entered.
        value: TaggedValue,
        /// Which of `target.dynamic_winds` this step has just entered.
        #[trace(
            skip,
            reason = "a position in `target.dynamic_winds`, which `target`'s own trace covers"
        )]
        index: usize,
        /// The invoke site's continuation: where the resumed chain returns
        /// when it reaches its boundary.
        #[trace(tail)]
        cont: SharedCont,
    },
}

/// What a tree-walker capture is charged for (#656): the levels
/// [`CpsContinuation::charge_levels`] counts, on chains built as the evaluator
/// builds them, and the account's charge and credit of them.
#[cfg(test)]
mod level_tests {
    use super::*;
    use crate::cps_expr::CpsExprKind;
    use crate::heap::trace_sentinels::collect_from;
    use crate::heap::{HANDLE_BYTES, Heap, cps_continuation_payload, new_shared_heap};

    fn namespace() -> Rc<Environment> {
        Rc::new(Environment::with_heap(&new_shared_heap()))
    }

    /// A frame of temporaries under `global`, as a pending continuation
    /// resumes in.
    fn frame(global: &Rc<Environment>) -> Rc<Environment> {
        Rc::new(Environment::for_temporaries(Rc::clone(global)))
    }

    /// A local continuation that resumes in `env` under `cont_env`.
    fn local(env: &Rc<Environment>, cont_env: &ContEnv) -> ContValue {
        ContValue::Local {
            param: Some(Rc::from("v")),
            body: Rc::new(CpsExpr::new(CpsExprKind::ContRef("k".into()))),
            env: Rc::clone(env),
            cont_env: cont_env.clone(),
        }
    }

    /// The continuation environment a call's body starts under: its return,
    /// and nothing else.
    fn returning_to(cont: ContValue) -> ContEnv {
        ContEnv::new().insert(Rc::from("k"), cont)
    }

    /// `depth` non-tail calls above `below`: each leaves a continuation
    /// pending in a frame of its own, bound as the next call's return.
    fn recursion(global: &Rc<Environment>, below: &ContEnv, depth: usize) -> ContEnv {
        recursion_frames(global, below, depth).0
    }

    /// [`recursion`], and the frames its levels resume in, deepest first.
    fn recursion_frames(
        global: &Rc<Environment>,
        below: &ContEnv,
        depth: usize,
    ) -> (ContEnv, Vec<Rc<Environment>>) {
        let mut cont_env = below.clone();
        let mut frames = Vec::with_capacity(depth);
        for _ in 0..depth {
            let env = frame(global);
            cont_env = returning_to(local(&env, &cont_env));
            frames.push(env);
        }
        (cont_env, frames)
    }

    /// The frame bytes of `frames`, each charged once.
    fn sum_frames(frames: &[Rc<Environment>]) -> usize {
        frames.iter().map(|f| f.frame_bytes()).sum()
    }

    /// A capture made in `env` under `cont_env`.
    fn capture(env: &Rc<Environment>, cont_env: &ContEnv) -> CpsContinuation {
        CpsContinuation {
            body: Rc::new(CpsExpr::new(CpsExprKind::ContRef("k".into()))),
            param: Some(Rc::from("v")),
            env: Rc::clone(env),
            boundary: None,
            trampoline: crate::Trampoline::new(crate::TrampolineKind::Form, None),
            crosses_callback: false,
            dynamic_winds: vec![],
            prompt_stack: vec![],
            exception_handlers: HandlerChain::EMPTY,
            captured_cont_env: cont_env.clone(),
            resume: None,
        }
    }

    /// A clone of a wrapped continuation is a pointer to the same one (#769),
    /// and taking it out of one leaves the other whole.
    #[test]
    fn a_wrapped_continuation_is_shared_by_its_clones() {
        let kept = SharedCont::new(ContValue::PromptBoundary { id: 7 });
        let clone = kept.clone();
        assert!(Rc::ptr_eq(&kept.0, &clone.0));
        for taken in [clone.take(), kept.take()] {
            assert!(matches!(taken, ContValue::PromptBoundary { id: 7 }));
        }
    }

    /// A capture counts its own frame and each level below it, and a second
    /// capture of the same chain counts nothing.
    #[test]
    fn a_capture_counts_each_level_it_holds_once() {
        let global = namespace();
        let chain = recursion(&global, &ContEnv::new(), 5);
        let own = frame(&global);

        assert_eq!(capture(&own, &chain).charge_levels(1).levels, 6);
        assert_eq!(capture(&own, &chain).charge_levels(1).levels, 0);
    }

    /// Captures that share a tail: the first is charged for it, and each
    /// later one for the levels made since, wherever its chain joins.
    #[test]
    fn a_shared_tail_is_counted_by_the_first_capture_alone() {
        let global = namespace();
        let tail = recursion(&global, &ContEnv::new(), 1000);
        assert_eq!(
            capture(&frame(&global), &tail).charge_levels(1).levels,
            1001
        );

        let deeper = recursion(&global, &tail, 2);
        assert_eq!(capture(&frame(&global), &deeper).charge_levels(1).levels, 3);
        let beside = recursion(&global, &tail, 4);
        assert_eq!(capture(&frame(&global), &beside).charge_levels(1).levels, 5);
        // The levels are marked, not the captures: one made in a marked
        // frame, over a marked chain, costs nothing more.
        let own = frame(&global);
        assert_eq!(capture(&own, &deeper).charge_levels(1).levels, 1);
        assert_eq!(capture(&own, &deeper).charge_levels(1).levels, 0);
    }

    /// A level stamped this epoch ends the walk: nothing below it is
    /// visited. Here the continuation that resumes in a stamped frame is
    /// given a chain no capture has walked, which the evaluator never
    /// builds, so that a walk that went on would count it.
    #[test]
    fn a_level_stamped_this_epoch_ends_the_walk() {
        let global = namespace();
        let marked = frame(&global);
        assert_eq!(capture(&marked, &ContEnv::new()).charge_levels(1).levels, 1);

        let unwalked = recursion(&global, &ContEnv::new(), 5);
        let chain = returning_to(local(&marked, &unwalked));
        assert_eq!(capture(&frame(&global), &chain).charge_levels(1).levels, 1);
    }

    /// A capture made where no frame is, at a top level: its chain is
    /// counted, and nothing for the namespace.
    #[test]
    fn a_capture_in_a_namespace_counts_its_chain_alone() {
        let global = namespace();
        let chain = recursion(&global, &ContEnv::new(), 3);
        assert_eq!(capture(&global, &chain).charge_levels(1).levels, 3);
    }

    /// A namespace's continuation in the chain, as a top-level form's or an
    /// `eval`'s: it has no frame to mark, so every capture walks through it
    /// to the levels below, which are still counted once.
    #[test]
    fn the_walk_goes_through_a_namespaces_continuation() {
        let global = namespace();
        let below = recursion(&global, &ContEnv::new(), 4);
        let top_level = returning_to(local(&global, &below));
        let above = recursion(&global, &top_level, 2);

        assert_eq!(capture(&frame(&global), &above).charge_levels(1).levels, 7);
        let later = recursion(&global, &top_level, 1);
        assert_eq!(capture(&frame(&global), &later).charge_levels(1).levels, 2);
    }

    /// A namespace's continuation is entered once in a walk, however many
    /// entries hold it. Forty environments of two entries each, both holding
    /// the namespace's continuation over the environment below: a walk that
    /// entered it from each would take 2⁴⁰ steps.
    #[test]
    fn a_namespaces_continuation_is_entered_once_in_a_walk() {
        let global = namespace();
        let mut cont_env = recursion(&global, &ContEnv::new(), 1);
        for _ in 0..40 {
            let held = local(&global, &cont_env);
            cont_env = returning_to(held.clone()).insert(Rc::from("j"), held);
        }
        assert_eq!(
            capture(&frame(&global), &cont_env).charge_levels(1).levels,
            2
        );
    }

    /// A `let-cont`'s entry is followed by the environment its continuation
    /// was defined under, so that environment is reached twice from every
    /// entry. Sixty-four of them nested, in a namespace and in one frame:
    /// a walk that went both ways would take 2⁶⁴ steps.
    #[test]
    fn a_let_conts_definition_environment_is_walked_once() {
        let global = namespace();
        let shared = frame(&global);
        for env in [&global, &shared] {
            let mut cont_env = recursion(&global, &ContEnv::new(), 1);
            for i in 0..64 {
                let name: Rc<str> = Rc::from(format!("k{i}"));
                cont_env = cont_env.insert(name, local(env, &cont_env));
            }
            let levels = capture(&frame(&global), &cont_env).charge_levels(1).levels;
            // Its own frame and the level below, and the shared frame once.
            let expected = if env.is_namespace() { 2 } else { 3 };
            assert_eq!(levels, expected);
        }
    }

    /// A wrapper is not a level, and the continuation inside it is: each
    /// wrapper that carries one on, over a chain of two.
    #[test]
    fn a_wrapped_continuation_is_counted_through_its_wrappers() {
        let global = namespace();
        let wrappers: [fn(SharedCont) -> ContValue; 9] = [
            |original_cont| ContValue::CallWithValuesConsumer {
                consumer: TaggedValue::NULL,
                original_cont,
            },
            |original_cont| ContValue::ForceCache {
                promise: TaggedValue::NULL,
                original_cont,
            },
            |original_cont| ContValue::ResumePrimitive {
                index: 0,
                state: TaggedValue::NULL,
                original_cont,
            },
            |original_cont| ContValue::DynamicWindCleanup {
                after: TaggedValue::NULL,
                wind_id: 0,
                original_cont,
            },
            |original_cont| ContValue::DynamicWindAfterDone {
                result_value: TaggedValue::NULL,
                original_cont,
            },
            |original_cont| ContValue::ExceptionHandlerCleanup { original_cont },
            |original_cont| ContValue::RaiseHandlerReturn {
                continuable: true,
                original_exception: None,
                original_cont,
            },
            |original_cont| ContValue::DynamicWindSetup {
                before: TaggedValue::NULL,
                after: TaggedValue::NULL,
                body: TaggedValue::NULL,
                original_cont,
            },
            |cont| ContValue::AbortLanding {
                handler: TaggedValue::NULL,
                tag: TaggedValue::NULL,
                one: true,
                cont,
            },
        ];
        for wrap in wrappers {
            let below = recursion(&global, &ContEnv::new(), 2);
            let pending = local(&frame(&global), &below);
            // Twice wrapped, as a `dynamic-wind` inside a `call-with-values`.
            let wrapped = wrap(SharedCont::new(wrap(SharedCont::new(pending))));
            let chain = returning_to(wrapped);
            assert_eq!(capture(&frame(&global), &chain).charge_levels(1).levels, 4);
        }
    }

    /// A chain ends at its prompt's boundary and goes on from the prompt's
    /// frame, which the capture's prompt stack holds; and a capture resumes
    /// into `resume` where it has one. Both are walked.
    #[test]
    fn the_prompt_stack_and_the_resume_value_are_walked() {
        let global = namespace();
        let outside = recursion(&global, &ContEnv::new(), 3);
        let inside = recursion(
            &global,
            &returning_to(ContValue::PromptBoundary { id: 7 }),
            2,
        );
        let mut k = capture(&frame(&global), &inside);
        k.prompt_stack.push(PromptFrame {
            id: 7,
            tag: None,
            handler: TaggedValue::FALSE,
            cont: local(&frame(&global), &outside),
            wind_depth: 0,
            trampoline: crate::Trampoline::new(crate::TrampolineKind::Form, None),
            handlers: HandlerChain::EMPTY,
        });
        // Its frame, two levels inside the prompt, the prompt's own
        // continuation and three below it.
        assert_eq!(k.charge_levels(1).levels, 7);

        let mut k = capture(&global, &ContEnv::new());
        k.resume = Some(ContValue::DynamicWindCleanup {
            after: TaggedValue::NULL,
            wind_id: 0,
            original_cont: SharedCont::new(local(
                &frame(&global),
                &recursion(&global, &ContEnv::new(), 2),
            )),
        });
        assert_eq!(k.charge_levels(1).levels, 3);
    }

    /// What ends a chain, or goes on through an object charged on its own,
    /// counts nothing: the halt, an exit's landing, a prompt's boundary, and
    /// a captured continuation, as a jump's target is.
    #[test]
    fn a_chains_end_counts_nothing() {
        let global = namespace();
        let target = Rc::new(capture(
            &frame(&global),
            &recursion(&global, &ContEnv::new(), 5),
        ));
        let ends = [
            ContValue::Halt,
            ContValue::ExitLanding { status: 0 },
            ContValue::PromptBoundary { id: 1 },
            ContValue::Captured(Rc::clone(&target)),
            ContValue::Jump {
                entered: None,
                value: TaggedValue::NULL,
                target: Rc::clone(&target),
            },
        ];
        for end in ends {
            assert_eq!(
                capture(&global, &returning_to(end)).charge_levels(1).levels,
                0
            );
        }
        // A composable invoke's own continuation is walked; its target is
        // not.
        let invoke = ContValue::ComposableInvokeStep {
            target: Rc::clone(&target),
            value: TaggedValue::NULL,
            index: 0,
            cont: SharedCont::new(local(&frame(&global), &ContEnv::new())),
        };
        assert_eq!(
            capture(&global, &returning_to(invoke))
                .charge_levels(1)
                .levels,
            1
        );
        // The target was never walked from here: it is still to be counted.
        assert_eq!(target.charge_levels(1).levels, 6);
    }

    /// A chain is as deep as the program's recursion (#725), and the walk is
    /// a loop: 100,000 levels on a test thread's 2 MiB stack.
    #[test]
    fn a_chain_as_deep_as_a_recursion_is_walked_in_a_loop() {
        let global = namespace();
        let chain = recursion(&global, &ContEnv::new(), 100_000);
        assert_eq!(
            capture(&frame(&global), &chain).charge_levels(1).levels,
            100_001
        );
    }

    /// A later epoch charges again only what marking did not reach (#991,
    /// D9): two captures at epoch 1; a marking that reached the first's
    /// frames alone, as the first's levels, re-stamping them for epoch 2; then at epoch 2 the first
    /// capture again charges nothing, and the second is charged afresh, its
    /// stale levels and all.
    #[test]
    fn a_later_epoch_charges_again_only_what_marking_did_not_reach() {
        let global = namespace();
        let (first_chain, first_frames) = recursion_frames(&global, &ContEnv::new(), 3);
        let (second_chain, second_frames) = recursion_frames(&global, &ContEnv::new(), 2);
        let first_own = frame(&global);
        let second_own = frame(&global);
        let first = capture(&first_own, &first_chain).charge_levels(1);
        let second = capture(&second_own, &second_chain).charge_levels(1);
        assert_eq!(first.levels, 4);
        assert_eq!(second.levels, 3);

        // The marking: the first capture's frames alone, each at its first
        // visit and then as the level of the live capture it reached.
        let mut counted = 0;
        for env in first_frames.iter().chain([&first_own]) {
            counted += env.count_at_mark(1, 2);
        }
        for env in first_frames.iter().chain([&first_own]) {
            counted += env.count_level_at_mark(2);
        }
        assert_eq!(
            counted,
            sum_frames(&first_frames) + first_own.frame_bytes() + 4 * LEVEL_LINK_BYTES
        );

        let again = capture(&first_own, &first_chain).charge_levels(2);
        assert_eq!(
            again,
            LevelCharge {
                levels: 0,
                bytes: 0
            }
        );
        let afresh = capture(&second_own, &second_chain).charge_levels(2);
        assert_eq!(afresh.levels, 3);
        assert_eq!(
            afresh.bytes,
            sum_frames(&second_frames) + second_own.frame_bytes() + 3 * LEVEL_LINK_BYTES
        );
    }

    /// A level's links are two continuation entries, each in its `Rc`'s
    /// allocation (ruling 6 (ii)): pinned, so that a change in the entry
    /// fails here until the number `LEVEL_LINK_BYTES`'s comment gives is
    /// updated.
    #[test]
    fn level_link_bytes_is_two_continuation_entries() {
        assert_eq!(LEVEL_LINK_BYTES, 2 * (RC_COUNTS + size_of::<ContEnvNode>()));
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(size_of::<ContEnvNode>(), 88);
            assert_eq!(LEVEL_LINK_BYTES, 208);
        }
    }

    /// The level a non-tail call leaves pending, measured: the call's frame,
    /// one parameter bound under its scopes, the frame of temporaries its
    /// pending continuation resumes in, and the level's two entries — 900 B
    /// on a 64-bit target, #656's estimate now a measurement — and the
    /// capture's payload its own allocation alone.
    #[test]
    fn a_non_tail_level_is_900_bytes() {
        let global = namespace();
        let call = Environment::child_frame(Rc::clone(&global));
        let mut scopes = crate::scope::ScopeSet::new();
        scopes.add_scope(crate::scope::ScopeId(3));
        call.bind_scoped_definition("x", scopes, TaggedValue::fixnum(1));
        let call = Rc::new(call);
        let temporaries = frame(&call);
        let k = capture(&global, &returning_to(local(&temporaries, &ContEnv::new())));
        let charge = k.charge_levels(1);
        assert_eq!(charge.levels, 1);
        assert_eq!(
            charge.bytes,
            call.frame_bytes() + temporaries.frame_bytes() + LEVEL_LINK_BYTES
        );
        #[cfg(target_pointer_width = "64")]
        assert_eq!(charge.bytes, 500 + 192 + 208);
        assert_eq!(
            cps_continuation_payload(&k),
            RC_COUNTS + size_of::<CpsContinuation>()
        );
    }

    /// The account, through `Heap::alloc_continuation` (#991, D11): a
    /// capture is charged its slot, its own allocation, and the frames and
    /// level links no capture this epoch charged; a second capture over the
    /// same tail, its slot, its own allocation, and its one new level. With
    /// only the second rooted, a collection keeps the shared tail in L, and
    /// reclaims the first's slot, its own allocation, and its own frame and
    /// level, which no live path reaches. The host payload table's slab,
    /// which holds each capture's `Rc` (#987) and charges its capacity as it
    /// grows, is left out of each reading.
    #[test]
    fn a_second_captures_tail_stays_in_l_after_the_first_dies() {
        let shared = new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let (chain, tail) = recursion_frames(&global, &ContEnv::new(), 10);
        let first_own = frame(&global);
        let second_own = frame(&global);
        let own = RC_COUNTS + size_of::<CpsContinuation>();
        let mut heap = shared.borrow_mut();
        let heap: &mut Heap = &mut heap;
        let charged = |heap: &Heap| heap.bytes_allocated() - heap.host_payload_bytes() as u64;

        let before = charged(heap);
        let first = heap.alloc_continuation(Rc::new(capture(&first_own, &chain)));
        let firsts = HANDLE_BYTES
            + own
            + first_own.frame_bytes()
            + sum_frames(&tail)
            + 11 * LEVEL_LINK_BYTES;
        assert_eq!(charged(heap) - before, firsts as u64);
        let before = charged(heap);
        let second = heap.alloc_continuation(Rc::new(capture(&second_own, &chain)));
        let seconds = HANDLE_BYTES + own + second_own.frame_bytes() + LEVEL_LINK_BYTES;
        assert_eq!(charged(heap) - before, seconds as u64);
        let first_frame = first_own.frame_bytes();
        drop(first_own);

        collect_from(heap, &[first, second]);
        let balance = |heap: &Heap| {
            assert_eq!(
                heap.bytes_allocated() - heap.bytes_freed(),
                heap.live_bytes() as u64,
                "allocated = reclaimed + L"
            );
        };
        balance(heap);
        let both = heap.live_bytes();
        let (reclaimed, freed) = (heap.bytes_reclaimed(), heap.bytes_freed());
        collect_from(heap, &[second]);
        // The first's slot and allocation, its own frame and that level's
        // links: the tail's ten frames and links stay in L, held by the
        // second.
        let dead = HANDLE_BYTES + own + first_frame + LEVEL_LINK_BYTES;
        assert_eq!(both - heap.live_bytes(), dead);
        assert_eq!(heap.bytes_freed() - freed, dead as u64);
        assert_eq!(
            heap.bytes_reclaimed() - reclaimed,
            (HANDLE_BYTES + own) as u64,
            "the frame and links are external bytes given back"
        );
        assert_eq!(
            heap.frame_account().0,
            sum_frames(&tail) + second_own.frame_bytes() + 11 * LEVEL_LINK_BYTES
        );
        balance(heap);
    }

    /// A capture under a 100,000-deep chain of levels (#991, D9; AGENTS.md,
    /// "A walk of code grows its stack"): charged in a loop, counted by the
    /// marking in a loop, and charged nothing more by a second capture of it
    /// after two collections, on a 2 MiB thread. The chain drops through
    /// `ContEnvNode`'s deep drop.
    #[test]
    fn a_capture_under_a_100000_deep_level_chain_is_charged_and_counted_in_a_loop() {
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(|| {
                let shared = new_shared_heap();
                let global = Rc::new(Environment::with_heap(&shared));
                let (chain, frames) = recursion_frames(&global, &ContEnv::new(), 100_000);
                let own = frame(&global);
                let mut heap = shared.borrow_mut();
                let heap: &mut Heap = &mut heap;
                let k = heap.alloc_continuation(Rc::new(capture(&own, &chain)));
                let bytes = sum_frames(&frames) + own.frame_bytes() + 100_001 * LEVEL_LINK_BYTES;
                assert_eq!(heap.frame_account(), (0, bytes));
                collect_from(heap, &[k]);
                assert_eq!(heap.frame_account(), (bytes, 0));
                assert!(heap.live_bytes() >= bytes);
                collect_from(heap, &[k]);
                assert_eq!(heap.frame_account(), (bytes, 0));
                let again = heap.alloc_continuation(Rc::new(capture(&own, &chain)));
                assert_eq!(heap.frame_account(), (bytes, 0));
                collect_from(heap, &[k, again]);
                assert_eq!(heap.frame_account(), (bytes, 0));
                collect_from(heap, &[]);
                assert_eq!(heap.frame_account(), (0, 0));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// The two stacks a capture copies are its own bytes, at capacity.
    #[test]
    fn a_captures_stacks_are_charged_at_capacity() {
        let global = namespace();
        let mut k = capture(&global, &ContEnv::new());
        k.dynamic_winds = Vec::with_capacity(4);
        k.prompt_stack = Vec::with_capacity(2);
        assert_eq!(
            cps_continuation_payload(&k),
            RC_COUNTS
                + size_of::<CpsContinuation>()
                + 4 * size_of::<DynamicWindRecord>()
                + 2 * size_of::<PromptFrame>()
        );
    }
}
