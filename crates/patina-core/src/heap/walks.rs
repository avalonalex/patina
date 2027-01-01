//! Core's walks of the structures shared off the heap through `Rc` (D1 (b)
//! on #1053): environments, which both backends' namespaces and the
//! tree-walker's frames are, the tree-walker's continuations and
//! continuation environments, and code's literals. Each is shared by any
//! number of paths, so a collection walks it once however many reach it,
//! keyed by its identity in the visitor's walk state, [`TreeWalks`],
//! `CoreModel`'s walk state, which every [`SlotVisitor`] answers from
//! `patina_gc::SlotVisitor::walks`.
//!
//! Not `crate::walk`, the stack growth and depth limit of the walks of code
//! (#617): this module is the collector's walk state, and its one deep
//! walk, of code's literals, grows its stack through that one.
//!
//! An environment, a continuation and a continuation environment reported
//! to a visitor are recorded in its walk state and queued ([`env`],
//! [`continuation`], [`cont_env`]); only [`drain`], `TreeWalks`' drain
//! (`WalkState::drain`), which the marker runs through
//! `CoreModel::drain_walks` whenever its heap worklist is empty, walks what
//! is queued. So a visitor
//! that marks nothing, a test's, is shown the edge and never what is behind
//! it. Code's literals are the exception: [`expr_literals`] walks them at
//! once, for every visitor, since its callers lend a borrowed `CpsExpr`
//! that cannot be queued.
//!
//! The marker's walk state also keeps the frame account (#991): each frame
//! the env walk visits is counted after its trace, and each live
//! continuation's levels' links after their frames have been visited, which
//! is why the drain walks the environments a continuation's trace queued
//! before it counts the links (`drain`'s inner [`visit_env`]).
//!
//! And it keeps what a marking knows of scopes ([`ScopeWatch`], 5c.9 on
//! #1055), on a heap whose namespaces hold macro-introduced definitions:
//! which scopes a live holder carries ([`carry_set`], [`carried`]), and the
//! definitions that wait for theirs ([`introduced`]).
//!
//! [`TreeWalks`] is `CoreModel::Walks` (5a.3, #1053): the visitor contract
//! is `patina-gc`'s, generic over the model, and core names its visitors
//! through the alias [`SlotVisitor`].

use std::rc::Rc;

use rustc_hash::{FxHashMap, FxHashSet};
use smallvec::SmallVec;

use super::Heap;
#[cfg(any(debug_assertions, feature = "gc-check"))]
use super::account::SharedCounts;
use super::gc::{BitSet, MarkBits, SlotVisitor};
use super::layouts::CoreModel;
use super::trace::Trace;
use crate::cont_value::ContEnv;
use crate::continuation::CpsContinuation;
use crate::cps_expr::CpsExpr;
use crate::environment::{Environment, next_epoch};
use crate::scope::{ScopeId, ScopeSet};
use crate::tagged_value::TaggedValue;

/// Core's walk state for one visitor (D1 (b), #1053): the structures shared
/// off the heap through `Rc` that a collection must walk once however many
/// paths reach them — environments (the VM's namespaces as well as the
/// tree-walker's frames), the tree-walker's continuations and continuation
/// environments, and code's literals — with their dedup sets, the queues of
/// the first three (code's literals are walked at once, so only recorded),
/// and the frame account a marking counts (#991). A default one belongs to
/// a visitor that marks nothing: it records and queues, and has no account.
/// Outside this module's tests only the marker drains one, through
/// `CoreModel::drain_walks` (decision 10 on #1053): a check build panics on
/// a drain entered from inside a drain, which would undercount the frame
/// account.
///
/// It holds no heap pointer or reference (Q1 (d) on #1053): `walks()` lends
/// it to safe code, which may take, swap or keep it, so nothing here may be
/// trusted to name a live heap. What a provider reads of the heap comes
/// through `patina_gc::SlotVisitor::heap`, tied to the visitor's borrow. A check
/// build's account holds the ledger by `Rc`, so a kept state keeps only the
/// ledger alive, and a swapped account fails settlement loudly.
///
/// Every environment in its dedup set has been walked or is still queued: a
/// queued one is recorded when it is queued, and a parent when the chain
/// walk that walks it reaches it. So no environment is walked, nor its frame
/// counted, twice in one marking.
#[derive(Default)]
pub struct TreeWalks {
    /// The environments recorded, by `Environment::gc_identity`.
    seen_envs: FxHashSet<usize>,
    /// The continuations recorded, by `Rc::as_ptr`.
    seen_conts: FxHashSet<usize>,
    /// The code nodes whose literals were walked, by address.
    seen_exprs: FxHashSet<usize>,
    /// The continuation environments recorded, by `ContEnv::gc_identity`.
    seen_cont_envs: FxHashSet<usize>,
    /// The environments recorded and not yet walked.
    env_worklist: Vec<Rc<Environment>>,
    /// The continuations recorded and not yet walked.
    cont_worklist: Vec<Rc<CpsContinuation>>,
    /// The continuation environments recorded and not yet walked.
    cont_env_worklist: Vec<ContEnv>,
    /// The frame account a marking counts (#991): `None` in a visitor that
    /// marks nothing, which then re-stamps no frame.
    account: Option<FrameCount>,
    /// What the marking knows of scopes (5c.9): `None` in a visitor that
    /// marks nothing, to which every definition is an ordinary edge, and in
    /// a marking of a heap that never held one ([`Heap::holds_introduced`]).
    watch: Option<Box<ScopeWatch>>,
    /// The entries of the heap's tables that marked objects name: `None` in
    /// a visitor that marks nothing, which notes none.
    entries: Option<MarkedEntries>,
    /// Whether a drain of this state is running, in a check build: one
    /// entered from inside it panics (decision 10 on #1053).
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    draining: bool,
}

/// The entries of the heap's scope-set tables (#788, #1640) and document
/// tables (#791) that the marked identifiers, macro objects and syntax objects
/// name, a bit each: [`MarkBits`]' own three sets, which a marking keeps here while it runs, so
/// that every trace of an object notes them alike (5c.10, #1055).
struct MarkedEntries {
    scope_sets: BitSet,
    /// The sets that the marked syntax objects name (#1640), and those these
    /// name in turn.
    syntax_sets: BitSet,
    /// The ones first noted since the last drain, which has to follow them.
    syntax_noted: Vec<usize>,
    sources: BitSet,
    /// The scope sets first noted since the last drain, whose scopes a live
    /// holder carries: read by [`drain`], since the marker notes one where
    /// it has no heap to read the table from.
    noted: Vec<usize>,
}

/// What a marking counts of the frame account (#991): the epoch it counts
/// in, the one its sweep starts, which a counted frame is re-stamped for
/// (`Environment::count_at_mark`), and the bytes counted so far.
struct FrameCount {
    epoch: u32,
    next: u32,
    /// Folded into `MarkBits::frame_bytes` when marking finishes: a sum,
    /// which the order of the visits does not change.
    bytes: usize,
    /// The recount's ledger, which a check build holds each count to
    /// (4f.6b).
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    ledger: Rc<SharedCounts>,
}

/// What a marking knows of scopes, for the definitions a namespace holds
/// weakly: those a macro introduced at top level, on either backend (5c.9,
/// #1055; `introduced.rs`, `ScopedBinding::weak`). And for the binders of
/// syntax objects (#1640, `heap/binders.rs`), which wait for their scopes in
/// the same way.
///
/// A fixpoint as an ephemeron's is, with a scope the key. A definition met
/// before its introducing scope is carried waits; a holder of the scope,
/// marked at any point after, wakes it; and [`drain`] marks what woke, whose
/// own trace may carry more scopes. The marker drains the walk state after
/// everything it traces, so when marking ends nothing that waits has a live
/// holder of its scope.
#[derive(Debug, Default)]
pub(crate) struct ScopeWatch {
    /// The scopes a live holder carries, found so far: each set a marked
    /// identifier or macro object holds in the heap's table, and each
    /// reference's in the tree-walker's live code.
    carried: FxHashSet<ScopeId>,
    /// The records of the definitions met whose scope is not in `carried`,
    /// by that scope.
    waiting: FxHashMap<ScopeId, SmallVec<[TaggedValue; 1]>>,
    /// The ones a scope woke, not marked yet.
    woken: Vec<TaggedValue>,
    /// The namespaces walked that hold such definitions, for the pass after
    /// the major to drop those no mark reached
    /// (`Environment::release_introduced`).
    homes: Vec<Rc<Environment>>,
}

impl ScopeWatch {
    /// A watch for a marking of `heap`, where one is needed: for introduced
    /// definitions, which the walk of their namespace adds, and for the
    /// binders of syntax objects (#1640), which the heap's table has.
    fn over(heap: &Heap) -> Option<Self> {
        heap.syntax.with(|tables| {
            if !heap.holds_introduced() && tables.binders.is_empty() {
                return None;
            }
            let mut watch = Self::default();
            for (scope, binding) in tables.binders.iter() {
                if !binding.is_immediate() {
                    watch.waiting.entry(scope).or_default().push(binding);
                }
            }
            Some(watch)
        })
    }

    /// A live holder carries `scope`.
    #[inline]
    fn carry(&mut self, scope: ScopeId) {
        if self.carried.insert(scope)
            && !self.waiting.is_empty()
            && let Some(records) = self.waiting.remove(&scope)
        {
            self.woken.extend(records);
        }
    }

    /// Whether the marking found a live holder of `scope`.
    pub(crate) fn is_carried(&self, scope: ScopeId) -> bool {
        self.carried.contains(&scope)
    }

    /// The namespaces to pass over, taken.
    pub(crate) fn take_homes(&mut self) -> Vec<Rc<Environment>> {
        std::mem::take(&mut self.homes)
    }
}

impl TreeWalks {
    /// The walk state of a marking of `heap`: its frame account, in the
    /// epoch the heap counts in, and its watch on scopes, where the heap has
    /// held a definition that asks for one. `run_major` calls it, and
    /// the reference marker.
    pub(crate) fn marking(heap: &Heap) -> Self {
        let epoch = heap.account.frame_epoch;
        Self {
            account: Some(FrameCount {
                epoch,
                next: next_epoch(epoch),
                bytes: 0,
                #[cfg(any(debug_assertions, feature = "gc-check"))]
                ledger: Rc::clone(&heap.account.shared),
            }),
            watch: ScopeWatch::over(heap).map(Box::new),
            ..Self::default()
        }
    }

    /// The marking's watch on scopes, taken when it ends, for the pass
    /// after it.
    pub(crate) fn take_watch(&mut self) -> Option<Box<ScopeWatch>> {
        self.watch.take()
    }

    /// Hold `marks`' three sets of tables' entries for a marking that starts.
    pub(super) fn take_entries(&mut self, marks: &mut MarkBits) {
        self.entries = Some(MarkedEntries {
            scope_sets: std::mem::replace(&mut marks.scope_sets, BitSet::new(0)),
            syntax_sets: std::mem::replace(&mut marks.syntax_sets, BitSet::new(0)),
            syntax_noted: Vec::new(),
            sources: std::mem::replace(&mut marks.sources, BitSet::new(0)),
            noted: Vec::new(),
        });
    }

    /// Give [`Self::take_entries`]' sets back, once the marking has ended.
    pub(super) fn give_entries_back(&mut self, marks: &mut MarkBits) {
        let entries = self.entries.take().expect("the sets a marking took");
        debug_assert!(
            entries.noted.is_empty() && entries.syntax_noted.is_empty(),
            "a scope set noted after the drain"
        );
        marks.scope_sets = entries.scope_sets;
        marks.syntax_sets = entries.syntax_sets;
        marks.sources = entries.sources;
    }

    /// A marked identifier or macro object holds the entry `index` of the
    /// heap's scope-set table.
    #[inline]
    pub(super) fn note_scope_set(&mut self, index: usize) {
        if let Some(entries) = &mut self.entries
            && entries.scope_sets.set(index)
            && self.watch.is_some()
        {
            entries.noted.push(index);
        }
    }

    /// A marked syntax object holds the entry `index` of the heap's table of
    /// sets (#1640).
    #[inline]
    pub(super) fn note_syntax_set(&mut self, index: usize) {
        if let Some(entries) = &mut self.entries
            && entries.syntax_sets.set(index)
        {
            entries.syntax_noted.push(index);
        }
    }

    /// A marked identifier holds the entry `index` of the heap's document
    /// tables.
    #[inline]
    pub(super) fn note_source(&mut self, index: usize) {
        if let Some(entries) = &mut self.entries {
            entries.sources.set(index);
        }
    }

    /// Every scope of `set`, which a live holder carries.
    #[inline]
    pub(crate) fn carry_set(&mut self, set: &ScopeSet) {
        if let Some(watch) = &mut self.watch {
            for &scope in set.iter() {
                watch.carry(scope);
            }
        }
    }

    /// `env` walked: a namespace that holds definitions weakly is one the
    /// pass after the major visits.
    #[inline]
    fn note_home(&mut self, env: &Rc<Environment>) {
        if let Some(watch) = &mut self.watch
            && env.holds_introduced()
        {
            watch.homes.push(Rc::clone(env));
        }
    }

    /// Record and queue an environment the caller owns, a host payload's,
    /// if this state has not seen it.
    #[inline]
    pub(crate) fn push_env(&mut self, env: Rc<Environment>) {
        if self.seen_envs.insert(env.gc_identity()) {
            self.env_worklist.push(env);
        }
    }

    /// Record and queue a continuation the caller owns, a capture object's
    /// payload, if this state has not seen it. By `Rc` identity, as every
    /// continuation is, since the tree-walker's parked escape holds the
    /// same `Rc` bare.
    #[inline]
    pub(crate) fn push_continuation(&mut self, k: Rc<CpsContinuation>) {
        if self.seen_conts.insert(Rc::as_ptr(&k) as usize) {
            self.cont_worklist.push(k);
        }
    }

    /// The frame bytes the account has counted, for the marking's end to
    /// add to `MarkBits::frame_bytes`; 0 without an account.
    pub(crate) fn take_frame_bytes(&mut self) -> usize {
        self.account
            .as_mut()
            .map_or(0, |account| std::mem::take(&mut account.bytes))
    }

    /// The environments queued and not walked: in a state no one drains,
    /// every distinct one reported.
    #[cfg(test)]
    pub(crate) fn queued_envs(&self) -> &[Rc<Environment>] {
        &self.env_worklist
    }

    /// The continuations queued and not walked.
    #[cfg(test)]
    pub(crate) fn queued_continuations(&self) -> &[Rc<CpsContinuation>] {
        &self.cont_worklist
    }

    /// The continuation environments queued and not walked.
    #[cfg(test)]
    pub(crate) fn queued_cont_envs(&self) -> &[ContEnv] {
        &self.cont_env_worklist
    }

    /// Whether this state was handed nothing: nothing queued, and no code's
    /// literals walked.
    #[cfg(test)]
    pub(crate) fn is_idle(&self) -> bool {
        self.env_worklist.is_empty()
            && self.cont_worklist.is_empty()
            && self.cont_env_worklist.is_empty()
            && self.seen_exprs.is_empty()
    }

    /// The frame account (#991): `env` counted at its one visit, after its
    /// trace has let go of the frame's tables, and checked against the
    /// recount's ledger in a check build (4f.6b). Nothing without an
    /// account.
    #[inline]
    fn count_frame(&mut self, env: &Environment) {
        if let Some(account) = &mut self.account {
            let counted = env.count_at_mark(account.epoch, account.next);
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            if counted != 0 {
                account
                    .ledger
                    .ledger_count(env.env_id(), account.epoch, counted);
            }
            account.bytes += counted;
        }
    }

    /// The links of the level `level` heads (#991), once its frame has been
    /// visited: `Environment::count_level_at_mark` counts only a frame the
    /// marking has re-stamped.
    #[inline]
    fn count_links(&mut self, level: &Environment) {
        if let Some(account) = &mut self.account {
            let links = level.count_level_at_mark(account.next);
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            if links != 0 {
                account.ledger.ledger_count_links(links);
            }
            account.bytes += links;
        }
    }
}

/// An environment and every environment it keeps live: the chain its
/// parents make, which its own trace leaves to the walk, and what each
/// environment's trace reports. Recorded and queued if the visitor's walk
/// state has not seen it, by its `Rc`, so that the walk is a loop however
/// the environments it reaches nest; walked by [`drain`].
#[inline]
pub(crate) fn env<V: SlotVisitor + ?Sized>(visitor: &mut V, env: &Rc<Environment>) {
    let walks = visitor.walks();
    if walks.seen_envs.insert(env.gc_identity()) {
        walks.env_worklist.push(Rc::clone(env));
    }
}

/// A tree-walker continuation held by `Rc`: the parked escape's, and a
/// continuation value's `Jump` or `ComposableInvokeStep` `target` (a full
/// jump's, or an abort's or exit's landing), whether that value is on the
/// trampoline or nested in another continuation, a capture object's
/// payload included. (`Captured` holds one too, but nothing constructs
/// it.) A capture object's own continuation is its host payload, which the
/// object's arm reports (`trace_host`), not this. Recorded and
/// queued, by `Rc` identity.
#[inline]
pub(crate) fn continuation<V: SlotVisitor + ?Sized>(visitor: &mut V, k: &Rc<CpsContinuation>) {
    let walks = visitor.walks();
    if walks.seen_conts.insert(Rc::as_ptr(k) as usize) {
        walks.cont_worklist.push(Rc::clone(k));
    }
}

/// A tree-walker continuation environment, a persistent `Rc` list, recorded
/// by chain identity and queued as an O(1) snapshot.
///
/// Every `ContValue::Local` captures the chain below it, so a walk with no
/// memo is exponential: `2ⁿ − 1` node visits, which measured 6.8 s for one
/// collection at nesting depth 26. Skipping a chain already recorded is
/// safe: its entries, and so its whole tail, were queued when it was first
/// seen. Queued rather than traced at once, since a local continuation can
/// capture another environment at every Scheme call depth.
#[inline]
pub(crate) fn cont_env<V: SlotVisitor + ?Sized>(visitor: &mut V, cont_env: &ContEnv) {
    let walks = visitor.walks();
    if walks.seen_cont_envs.insert(cont_env.gc_identity()) {
        walks.cont_env_worklist.push(cont_env.clone());
    }
}

/// A definition a macro introduced at top level, whose binding record is
/// `record` and whose introducing scope is `scope` (5c.9, #1055): marked now
/// if a live holder carries the scope, and otherwise once one is found, or
/// never ([`ScopeWatch`]). A visitor that marks nothing is shown the edge as
/// any other, and so is one at the empty set, which every reference reaches.
#[inline]
pub(crate) fn introduced<V: SlotVisitor + ?Sized>(
    visitor: &mut V,
    scope: Option<ScopeId>,
    record: TaggedValue,
) {
    if let Some(scope) = scope
        && let Some(watch) = &mut visitor.walks().watch
        && !watch.carried.contains(&scope)
    {
        watch.waiting.entry(scope).or_default().push(record);
        return;
    }
    record.trace(visitor);
}

/// The scopes of a reference in the tree-walker's live code, which it is
/// resolved by each time it runs (5c.9, #1055): each keeps the definition it
/// introduced. The VM resolves a reference once, as it compiles it, and its
/// code links the record. A binder's set is not reported here, or a
/// definition would keep itself.
#[inline]
pub(crate) fn carried<V: SlotVisitor + ?Sized>(visitor: &mut V, scopes: &ScopeSet) {
    if !scopes.is_empty() {
        visitor.walks().carry_set(scopes);
    }
}

/// The literals of code held outside the heap, through the expression's
/// derived trace (#686), whose shared children come back here: walked at
/// once, for every visitor, since its callers lend a borrowed `CpsExpr` (a
/// suspended step's current expression), which cannot be queued. Memoized
/// by node address, since bodies are shared through `Rc` across closures. A
/// collection walks every closure's body, which is as deep as the code it
/// came from, so the stack is grown as it goes (#617); a leaf goes no
/// deeper, and the desugarer bounds the depth (`walk::MAX_FORM_DEPTH`).
pub(crate) fn expr_literals<V: SlotVisitor + ?Sized>(visitor: &mut V, expr: &CpsExpr) {
    if !visitor
        .walks()
        .seen_exprs
        .insert(expr as *const CpsExpr as usize)
    {
        return;
    }
    crate::walk::ensure_sufficient_stack_if(expr.kind.is_nested(), || expr.trace(visitor));
}

/// The walk state's drain (`walks::drain`) for the collector, which calls it
/// through `CoreModel::drain_walks` whenever its own worklist is empty. The drain is the collector's alone: a check build
/// panics on one entered from inside another, from a trace or a visitor's
/// report during a walk, since the inner one would count a frame the outer
/// is still walking, and so undercount the frame account (#991).
impl patina_gc::WalkState<CoreModel> for TreeWalks {
    #[inline]
    fn drain<V: patina_gc::SlotVisitor<CoreModel> + ?Sized>(visitor: &mut V) -> bool {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            let walks = visitor.walks();
            assert!(
                !walks.draining,
                "a walk state's drain entered from inside its drain: the drain is the collector's alone (decision 10 on #1053)"
            );
            walks.draining = true;
        }
        let walked = drain(visitor);
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            visitor.walks().draining = false;
        }
        walked
    }
}

/// Walk queued work: one item, if any is queued, answering whether there
/// was any. The marker calls it, through `TreeWalks`' `WalkState::drain`,
/// whenever its own worklist is empty, until it answers false
/// (`CoreModel::drain_walks`). Environments first, then
/// continuations, then continuation environments, then the introduced
/// definitions whose scopes a live holder was found to carry (5c.9), then
/// the scopes of a set a marked object was found to hold, of either kind of
/// set.
pub(crate) fn drain<V: SlotVisitor + ?Sized>(visitor: &mut V) -> bool {
    let walks = visitor.walks();
    if let Some(head) = walks.env_worklist.pop() {
        visit_env_chain(visitor, head);
    } else if let Some(k) = walks.cont_worklist.pop() {
        // The continuation itself: an `Rc<CpsContinuation>`'s own trace
        // would hand it back to the walk state, which has seen it.
        k.as_ref().trace(visitor);
        // Its levels' links (#991), once their frames have been visited:
        // the trace above queued them, so they are walked first (F1).
        visit_env(visitor);
        let walks = visitor.walks();
        k.for_each_level(|level| walks.count_links(level));
    } else if let Some(cont_env) = walks.cont_env_worklist.pop() {
        // Each entry is a continuation variable's name, which holds no
        // value, and its value, whose level's links count (#991) once its
        // trace has visited the level's frame.
        for (_, value) in cont_env.iter() {
            value.trace(visitor);
            // The frames the trace queued, walked before the count (F1).
            visit_env(visitor);
            // The level's frame; the continuation environment it resumes
            // under is queued by the trace above.
            if let Some((frame, _)) = value.level() {
                visitor.walks().count_links(frame);
            }
        }
    } else if let Some(record) = walks.watch.as_mut().and_then(|watch| watch.woken.pop()) {
        record.trace(visitor);
    } else if let Some(index) = walks
        .entries
        .as_mut()
        .and_then(|entries| entries.noted.pop())
    {
        let heap = visitor.heap().expect("a marking lends its heap to a drain");
        let set = heap.scope_sets.with(|table| table.at(index).clone());
        visitor.walks().carry_set(&set);
    } else if let Some(index) = walks
        .entries
        .as_mut()
        .and_then(|entries| entries.syntax_noted.pop())
    {
        carry_chain(visitor, index);
    } else {
        return false;
    }
    true
}

/// The set numbered `index` and those it names, in a loop, since there are as
/// many as the code is deep (#1640): each is marked, and its newest scope is
/// carried. It stops at the first that was marked before, whose own rest was
/// followed then.
fn carry_chain<V: SlotVisitor + ?Sized>(visitor: &mut V, mut index: usize) {
    loop {
        let heap = visitor.heap().expect("a marking lends its heap to a drain");
        let (newest, rest, marks) = heap.syntax.with(|tables| tables.sets.step(index));
        let walks = visitor.walks();
        if let Some(watch) = &mut walks.watch {
            watch.carry(newest);
        }
        walks.note_syntax_set(marks);
        let entries = walks.entries.as_mut().expect("a marking's");
        if !entries.syntax_sets.set(rest) {
            return;
        }
        index = rest;
    }
}

/// Walk every queued environment, and every one their walks queue.
fn visit_env<V: SlotVisitor + ?Sized>(visitor: &mut V) {
    while let Some(head) = visitor.walks().env_worklist.pop() {
        visit_env_chain(visitor, head);
    }
}

/// Mark the values of a queued environment and of its parents, by
/// reference, and queue the other environments they reach. The chain stops
/// at the first parent the walk state has recorded: it was walked with its
/// own chain, or is queued to be. Each frame is counted at its visit.
fn visit_env_chain<V: SlotVisitor + ?Sized>(visitor: &mut V, head: Rc<Environment>) {
    // The head was recorded when it was queued, so it is walked whatever
    // the set says: by its own trace, since its `Rc`'s would hand it to
    // `env` again, which has seen it, and stop there.
    Environment::trace(&head, visitor);
    visitor.walks().count_frame(&head);
    visitor.walks().note_home(&head);
    let mut current = head.parent();
    while let Some(env) = current {
        if !visitor.walks().seen_envs.insert(env.gc_identity()) {
            break;
        }
        Environment::trace(env, visitor);
        visitor.walks().count_frame(env);
        visitor.walks().note_home(env);
        current = env.parent();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cont_value::{ContValue, SharedCont};
    use crate::cps_expr::CpsExprKind;
    use crate::environment::{STAMP_CHARGED, STAMP_SHIFT};
    use crate::heap::HostId;
    use crate::tagged_value::TaggedValue;
    use patina_gc::ObjectModel;

    /// Counts the values it is shown, with a walk state of its own that it
    /// drains itself: a visitor that is not the marker. With `nested`, it
    /// drains its walk state again from inside each report, as a trace that
    /// drained would.
    #[derive(Default)]
    struct Counting {
        values: usize,
        walks: TreeWalks,
        nested: bool,
    }

    impl Counting {
        fn report(&mut self) {
            self.values += 1;
            if self.nested {
                CoreModel::drain_walks(self);
            }
        }
    }

    // SAFETY: test-only. It stores into no slot, answers its own walk
    // state, and lends no heap.
    unsafe impl patina_gc::SlotVisitor<crate::CoreModel> for Counting {
        fn slot(&mut self, _: &patina_gc::HeapSlot) {
            self.report();
        }
        fn pinned(&mut self, _: patina_gc::Word) {
            self.report();
        }
        fn host(&mut self, _: HostId) {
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
        fn walks(&mut self) -> &mut TreeWalks {
            &mut self.walks
        }
    }

    /// A continuation environment 26 deep, each entry a local continuation
    /// capturing the chain below it, inside a wrapper that holds one value,
    /// as a recursion through `call-with-values` leaves one: drained, each
    /// distinct chain is walked once, 26 + 25 + … + 1 = 351 entries each
    /// reporting its one value, where a walk with no memo makes `2²⁶ − 1`
    /// visits (`cont_env`'s doc). The drain is generic, and a default walk
    /// state counts no frame: the frame's stamp is what it was.
    #[test]
    fn a_cont_env_nest_is_walked_once_per_entry() {
        const DEPTH: usize = 26;
        let global = Rc::new(Environment::with_heap(&crate::heap::new_shared_heap()));
        let frame = Rc::new(Environment::for_temporaries(Rc::clone(&global)));
        let stamp = 3 << STAMP_SHIFT | STAMP_CHARGED;
        frame.set_stamp_for_test(stamp);
        // What the walk of the frame and its parent reports, apart.
        let mut alone = Counting::default();
        env(&mut alone, &frame);
        while drain(&mut alone) {}
        let body = Rc::new(CpsExpr::new(CpsExprKind::ContRef(Rc::from("k"))));
        let mut chain = ContEnv::new();
        for i in 0..DEPTH {
            let below = chain.clone();
            chain = chain.insert(
                Rc::from("k"),
                ContValue::CallWithValuesConsumer {
                    consumer: TaggedValue::fixnum(i as i64),
                    original_cont: SharedCont::new(ContValue::Local {
                        param: Some(Rc::from("v")),
                        body: Rc::clone(&body),
                        env: Rc::clone(&frame),
                        cont_env: below,
                    }),
                },
            );
        }
        let mut counting = Counting::default();
        cont_env(&mut counting, &chain);
        assert_eq!(counting.walks.queued_cont_envs().len(), 1);
        assert_eq!(counting.values, 0, "queued, not walked");
        let mut steps = 0;
        while drain(&mut counting) {
            steps += 1;
        }
        assert_eq!(counting.values, DEPTH * (DEPTH + 1) / 2 + alone.values);
        // One step a distinct chain, the empty one under the deepest entry
        // included; the frame is walked inside the first, before its
        // entry's count (F1).
        assert_eq!(steps, DEPTH + 1);
        assert_eq!(counting.walks.seen_cont_envs.len(), DEPTH + 1);
        assert!(counting.walks.queued_envs().is_empty());
        assert_eq!(frame.stamp(), stamp, "a default walk state counts no frame");
    }

    /// A continuation environment of one entry, whose value reports one
    /// value: a local continuation's consumer.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn one_entry_cont_env() -> ContEnv {
        let global = Rc::new(Environment::with_heap(&crate::heap::new_shared_heap()));
        let frame = Rc::new(Environment::for_temporaries(global));
        let body = Rc::new(CpsExpr::new(CpsExprKind::ContRef(Rc::from("k"))));
        ContEnv::new().insert(
            Rc::from("k"),
            ContValue::CallWithValuesConsumer {
                consumer: TaggedValue::fixnum(1),
                original_cont: SharedCont::new(ContValue::Local {
                    param: Some(Rc::from("v")),
                    body,
                    env: frame,
                    cont_env: ContEnv::new(),
                }),
            },
        )
    }

    /// Drained through the model to a fixpoint, one step at a time, the walk
    /// state walks what was queued, and each step clears the check build's
    /// flag (decision 10 on #1053): the entry's continuation environment
    /// queues an empty one, so the fixpoint takes two steps, and a flag left
    /// set fails the second.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[test]
    fn sequential_drains_clear_the_flag() {
        let mut sequential = Counting::default();
        cont_env(&mut sequential, &one_entry_cont_env());
        let mut steps = 0;
        while CoreModel::drain_walks(&mut sequential) {
            steps += 1;
        }
        assert!(
            steps >= 2,
            "the fixpoint took {steps} steps, not two or more"
        );
        assert!(sequential.values > 0, "the entry's value was reported");
        assert!(!sequential.walks.draining, "and the flag cleared");
    }

    /// The walk state's drain is the collector's alone (decision 10 on
    /// #1053): a drain entered from inside a walk, here a visitor's report
    /// while the drain traces a continuation environment, panics in a check
    /// build, since it would count frames the outer walk has not finished,
    /// and so undercount the frame account.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[test]
    #[should_panic(expected = "the drain is the collector's alone")]
    fn a_drain_entered_from_inside_a_drain_panics() {
        let mut nested = Counting {
            nested: true,
            ..Counting::default()
        };
        cont_env(&mut nested, &one_entry_cont_env());
        while CoreModel::drain_walks(&mut nested) {}
    }
}
