//! Garbage collection infrastructure (`docs/GC_DESIGN.md`).
//!
//! The heap's collector is patina-gc's `MarkRegion<CoreModel>`, whose spaces
//! hold every heap object. Here is what core puts around it: when a
//! collection may run and who may run it ([`GcController`], [`GcDriver`]),
//! what paces it ([`MajorGc`]), how a major is driven ([`drive_collection`],
//! `heap/major.rs`), and what the heap settles by the marks once one returns
//! ([`Heap::sweep_after_epilogue`]).
//!
//! A backend supplies roots and safe points, and never implements
//! collection: a [`RootProvider`] is anything that owns live values (backend
//! state, registries, transient loop state). Collection moves nothing.
//!
//! Collection never happens on its own: a backend drives it by calling
//! [`GcController::safe_point`] at a point where every live value is
//! reachable from the roots it supplies. Whether that collects is decided
//! *ahead of time*, where the answer changes: `Heap::charge_refills` posts a
//! collection to the heap's carrier, in its `Mutator`
//! (`patina_gc::mutator`, #699), when the bytes a refill hands out cross the
//! [`GcMode`]-derived threshold (`heap/account.rs`, #606) — stress counts
//! polls instead, at each — `Heap::request_gc` posts one for a request
//! from elsewhere, and the safe point itself is a single load of the
//! carrier's poll word (design §6.1).
//!
//! The other way a collection starts is a primitive asking for one at its
//! call (`(gc)`, through `patina_primitives::Step::Collect`, #639): the
//! machine suspends the caller at the call's return pc and runs
//! [`GcController::collect_at_call`] before the caller's next instruction,
//! or posts the request where collection is deferred.
//!
//! `safe_point` and `collect_at_call` are the only ways in from outside this
//! crate, and each takes the carrier's [`GcDriver`], which only the
//! outermost driver holds (#702). [`MajorGc`], `Heap::sweep` and
//! `GcController::collect` are crate-private (#624), so no backend or host
//! can collect without the deferral rule both enforce. `patina-gc`'s public
//! `Collector<M>` names a contract, not this heap's collector, which nothing
//! outside this crate can reach (D18 on #1053). The one exception is
//! `collect_for_tests`, for tests that drive the collector against
//! hand-built state. It exists only under the `test-support` feature, which
//! only the dev-dependencies of `patina-vm`, `patina-tree-walker`,
//! `patina-runtime` and `patina-tests` enable.
//!
//! **Who may collect** (`PRD/GC_PRD.md` §11.3): the holder of the
//! [`GcDriver`], and only at depth 0, with no [`NoGcScope`] open. Every
//! nested entry into a loop, and every holder ([`GcDeferGuard::holding`]),
//! opens one.
//!
//! The deferral protocol is asserted, not only described (#624, design §7):
//! - every collection asserts the depth is 0;
//! - a holder's guard panics on drop if a collection ran inside its extent;
//! - every poll site panics inside an [`AssertNoGc`] scope, a window whose
//!   soundness rests on reaching no safe point.
//!
//! These three are compiled into check builds ([`GC_CHECK`]) only. The
//! balance of the scopes (`Carrier::exit_no_gc`) is checked in every build.

use std::pin::Pin;
use std::rc::Rc;
use std::time::Instant;

#[cfg(test)]
use rustc_hash::FxHashSet;

use std::cell::{Cell, RefCell};

use super::account::{self, GcThreshold};
#[cfg(test)]
use super::layouts::BindingRecord;
use super::layouts::CoreModel;
use super::mutator::Carrier;
use super::telemetry::{CollectReason, CollectionRecord};
use super::trace::Trace;
use super::verify::{self, GcVerify};
use super::{GC_CHECK, Heap, HostId, HostPayload, SharedHeap};
use crate::environment::next_epoch;
use crate::tagged_value::TaggedValue;
#[cfg(test)]
use patina_gc::{Address, HeapSlot, Word};

// ============================================================================
// Bit-vectors
// ============================================================================

/// A fixed-size bit set, one bit per entry of a table.
#[derive(Debug)]
pub(crate) struct BitSet {
    words: Vec<u64>,
    len: usize,
}

impl BitSet {
    pub(crate) fn new(len: usize) -> Self {
        Self {
            words: vec![0; len.div_ceil(64)],
            len,
        }
    }

    /// Set bit `i`. Returns `true` if the bit was previously clear.
    #[inline]
    pub(crate) fn set(&mut self, i: usize) -> bool {
        debug_assert!(i < self.len, "bit index {i} out of range {}", self.len);
        let word = &mut self.words[i / 64];
        let mask = 1u64 << (i % 64);
        let was_clear = *word & mask == 0;
        *word |= mask;
        was_clear
    }

    #[inline]
    pub(crate) fn get(&self, i: usize) -> bool {
        debug_assert!(i < self.len, "bit index {i} out of range {}", self.len);
        self.words[i / 64] & (1u64 << (i % 64)) != 0
    }

    /// The bits the set was made with.
    pub(crate) fn len(&self) -> usize {
        self.len
    }

    #[cfg(test)]
    pub(super) fn count_ones(&self) -> usize {
        self.words.iter().map(|w| w.count_ones() as usize).sum()
    }
}

/// What one marking found, for `Heap::sweep` and the account: who judges an
/// object's liveness, the counts and bytes of what was marked by kind, and
/// the bits of the tables whose entries identifiers name. Produced by a
/// major (`run_major` in `heap/major.rs`).
#[derive(Debug)]
pub(crate) struct MarkBits {
    /// Who answers whether an object was marked ([`Heap::survives`]).
    pub(crate) judge: Judge,
    /// The objects marking found live, of every kind: the immortal ones,
    /// which no marking marks, count from its start.
    pub(crate) objects: usize,
    /// Their bytes, but the code descriptors'.
    pub(crate) bytes: usize,
    /// The bytes of the code descriptors marking found live, what their
    /// store charged for each (5c.3, #1055).
    pub(crate) code_bytes: usize,
    /// While a marking runs its walk state holds this set and the next
    /// ([`TreeWalks::note_scope_set`]), where the marker of either kind can
    /// write them (5c.10, #1055).
    ///
    /// One bit per entry of the heap's scope-set table (#788): set for id 0
    /// when it is made, so that the empty set is never freed, and for the
    /// set of each identifier marking traces. The sweep frees the entries
    /// whose bit is clear (`heap/scope_sets.rs`).
    pub(crate) scope_sets: BitSet,
    /// The same for the sets that syntax objects name (#1640,
    /// `heap/syntax_sets.rs`), which the walk state holds while a marking
    /// runs, as it does these others. A marked set's rest and marks are
    /// marked with it, and so are the marks that a binder is filed with.
    pub(crate) syntax_sets: BitSet,
    /// One bit per entry of the heap's document tables (#791): set for the
    /// entry of each identifier marking traces, and for entry 0, which is
    /// no entry, by an identifier with no location. The sweep frees the
    /// entries whose bit is clear (`heap/documents.rs`).
    pub(crate) sources: BitSet,
    /// The bytes the marked objects hold outside themselves
    /// (`heap/account.rs`), as the reference marker's trace reports them: a
    /// major's are counted in `code` and `blocks`.
    #[cfg(test)]
    pub(crate) live_payload: usize,
    /// The frames payloads captured that marking reached, at
    /// `Environment::frame_bytes`, and their levels' links (#991, ruling 6
    /// (iii)): counted at each frame's first visit
    /// (`Environment::count_at_mark`). The driver settles the frame account
    /// against it after the sweep (`Heap::settle_frames`, Q1 (A) on #1053).
    pub(crate) frame_bytes: usize,
    /// What the marking found of scopes, with the namespaces that hold
    /// definitions weakly (5c.9, #1055), for the pass that
    /// [`Heap::sweep_after_epilogue`] starts with. `None` where the heap
    /// never held one.
    pub(crate) watch: Option<Box<super::walks::ScopeWatch>>,
    /// The introducing scopes of the definitions that pass dropped, for a
    /// check build's second opinion on it
    /// ([`Heap::check_released_scopes`]).
    pub(crate) released: Vec<crate::scope::ScopeId>,
    /// The frame epoch these bits were marked in, which the sweep checks is
    /// its own (#991), in a check build.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) frame_epoch: u32,
    /// Which marking of the heap made these bits (`ByteAccount`'s
    /// `markings`), in a check build: the sweep checks that no marking began
    /// since, since each re-stamps frames for the epoch its own sweep starts.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) marking: u64,
}

/// Who judges an object's liveness after a marking ([`Heap::survives`]).
#[derive(Debug)]
pub(crate) enum Judge {
    /// The heap's collector, whose major marked the objects (`run_major`):
    /// its marks answer until the next major.
    Region,
    /// The tests' reference marker (`heap/reference_marker.rs`): the
    /// addresses of the objects it marked.
    #[cfg(test)]
    Reference(FxHashSet<usize>),
    /// Nothing is live: a teardown's ([`Heap::teardown`]).
    Dead,
}

impl MarkBits {
    fn for_heap(heap: &Heap) -> Self {
        let mut scope_sets = BitSet::new(heap.scope_sets.with(|table| table.entries()));
        // The empty set, id 0, is never given up.
        scope_sets.set(0);
        let mut syntax_sets = BitSet::new(heap.syntax.with(|tables| tables.sets.entries()));
        syntax_sets.set(0);
        Self {
            judge: Judge::Dead,
            objects: 0,
            bytes: 0,
            code_bytes: 0,
            scope_sets,
            syntax_sets,
            sources: BitSet::new(heap.documents.with(|table| table.entries())),
            #[cfg(test)]
            live_payload: 0,
            frame_bytes: 0,
            watch: None,
            released: Vec::new(),
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            frame_epoch: heap.account.frame_epoch,
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            marking: heap.account.markings.get(),
        }
    }

    /// What a marking of `heap` starts from: the tables' sizes, and the
    /// immortal objects counted already. A check build counts the marking
    /// (`ByteAccount`'s `markings`), which a sweep must follow (#991).
    pub(super) fn begin_marking(heap: &Heap) -> Self {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        heap.account.markings.set(heap.account.markings.get() + 1);
        let mut marks = Self::for_heap(heap);
        // The immortal objects, primitives (5c.5, #1055) and syntactic
        // keywords' markers (5c.10), are live before anything is marked, and
        // no marking marks one.
        (marks.objects, marks.bytes) = heap.immortals.get();
        marks
    }

    /// The bytes marking found live: each object marked, what it holds
    /// outside itself, and the captured frames reached (#991).
    pub(crate) fn live_bytes(&self) -> usize {
        let live = self.bytes + self.code_bytes + self.frame_bytes;
        #[cfg(test)]
        let live = live + self.live_payload;
        live
    }
}

// ============================================================================
// Stats
// ============================================================================

// `GcStats` moved to `patina-gc` with the contract's other types (5a.3,
// #1053); its paths here and at the crate root are kept.
pub use patina_gc::stats::GcStats;

// ============================================================================
// Traits
// ============================================================================

/// Core's name for a visitor over its model, [`CoreModel`]: the bound that
/// [`Trace`], core's walks and `#[derive(Trace)]`'s tokens
/// (`::patina_core::SlotVisitor`) name; a root provider is lent the gc
/// trait's object, [`DynSlotVisitor`], which meets the bound too. Every
/// visitor of the contract over core's model has it, through the blanket
/// impl below; it cannot be implemented otherwise. Implement [`GcSlotVisitor`]`<CoreModel>`
/// (`patina_gc::SlotVisitor`, 5a.3 on #1053), whose `# Safety` clauses are
/// the contract: per-slot identity, the visitor's walk state (its own, or
/// the one a collector was lent), and the heap it lends.
///
/// What it reports to (`PRD/GC_PRD.md` §14, #682): each value where it
/// lives, as a slot, or by copy, pinned. The collector's marker is one;
/// a test is another, which rewrites every slot a provider
/// reports and restores it, to show that each is where the value lives
/// rather than a copy of it.
///
/// A structure outside the heap that holds values and is shared through `Rc`
/// is handed to core's walks (`heap/walks.rs`, D1 (b) on #1053), which
/// record it in the visitor's walk state ([`TreeWalks`], `CoreModel`'s
/// `Walks`), once however many paths reach it: an environment, since the
/// tree-walker's frames stay environments (`PRD/GC_PRD.md` §11.4); the
/// tree-walker's continuation environments and code, which 4f's host
/// payloads go on holding; and its continuations, which the parked escape
/// holds bare and a continuation value's `Jump` or `ComposableInvokeStep`
/// holds as its `target` (a full jump's, or an abort's or exit's landing),
/// wherever that value lives: on the trampoline, or inside another capture's
/// continuation when one is captured mid-jump, so a host payload's trace
/// reaches the continuation walk too (#993). Their `Trace` leaves call the
/// walks, which are functions of core's, not methods of this trait. An
/// environment, a continuation and a continuation environment are queued,
/// and walked only by the walk state's drain, which the marker runs
/// (`CoreModel::drain_walks`): a visitor that does not drain is shown the
/// edge and never what is behind it. Code's literals are walked at once, for
/// every visitor, since their callers lend a borrowed expression.
///
/// A slot is a [`HeapSlot`], the collector's word cell (D3 on #1053):
/// core reaches one only through a [`ValueSlot`](crate::ValueSlot)'s
/// `Trace`, which lends the slot itself (`value_slot.rs`), so a slot a
/// provider reports is where its value lives. A pinned value is its [`Word`]
/// ([`TaggedValue::to_word`]). The heap a visitor lends is core's [`Heap`]
/// (`CoreModel`'s `Heap`, Q1 (d) on #1053): the VM's walk of its frames
/// reads its register maps through it.
///
/// Safe code can still make a word of its own bits and report it
/// (`Word::from_raw` and a safe `Trace`, which a root provider may report
/// through): a logic error, not undefined behaviour, since the marker
/// refuses a word that names nothing in its spaces and reads nothing
/// outside them.
pub trait SlotVisitor: patina_gc::SlotVisitor<CoreModel> {}

impl<V: patina_gc::SlotVisitor<CoreModel> + ?Sized> SlotVisitor for V {}

/// The contract's visitor trait (`patina_gc::SlotVisitor`, 5a.3 on #1053),
/// for an `unsafe impl GcSlotVisitor<CoreModel>` in a crate with no
/// patina-gc dependency (the VM). Its methods are in scope through this
/// import where a concrete visitor calls them.
pub use patina_gc::SlotVisitor as GcSlotVisitor;

/// Implemented by anything that owns live values (`PRD/GC_PRD.md` §14):
/// patina-gc's unsafe trait since 5a.3 (#1053), generic over the model, so
/// core's providers are `unsafe impl RootProvider<CoreModel> for P`, and
/// each is lent a [`DynSlotVisitor`]. The trait's `# Safety` clauses are
/// the contract: completeness, its own values, the lend and readiness. A
/// provider reaches a collection one of two ways (#682):
/// - registered with the heap's [`RootSet`], for every collection until its
///   [`RootToken`] drops: the library registry, through [`WeakRoots`]
///   (Q3 (a) on #1053, since its crate forbids unsafe code), a
///   compilation's literal pool, and whatever a host or a debugger keeps. A
///   collection asks each registered provider whether it is ready;
/// - lent to one collection by the running machine, which passes its own
///   state at each safe point: the VM's `VmState`, the tree-walker's
///   evaluator and in-flight `StepResult`. A lender guarantees its
///   providers are ready (the fourth clause), and `ready` is not asked of
///   them. The contract's `collect` takes both kinds as one view,
///   `patina_gc::Roots`, lent ones first (D6 (a) on #1053). Its
///   `MutatorSet` lends the carriers and threads, not their roots.
///
/// [`WeakRoots`]: super::WeakRoots
pub use patina_gc::RootProvider;

/// Which collection a provider reports for (`PRD/GC_PRD.md` §14): every
/// collection passes [`RootPass::Major`] until generations come.
pub use patina_gc::RootPass;

/// The root providers registered with a heap (patina-gc's
/// `RootSet<CoreModel>`, 5a.3 on #1053), each until its [`RootToken`] drops.
pub type RootSet = patina_gc::RootSet<CoreModel>;

/// A provider's registration with a heap's [`RootSet`] (patina-gc's
/// `RootToken<CoreModel>`). Dropping it unregisters the provider.
pub type RootToken = patina_gc::RootToken<CoreModel>;

/// A visitor over core's model as a root provider is lent it
/// (`&mut DynSlotVisitor<'_>`): the trait object of the contract's visitor
/// trait, `dyn patina_gc::SlotVisitor<CoreModel>`, which core's alias
/// [`SlotVisitor`] cannot name as `dyn SlotVisitor`.
pub type DynSlotVisitor<'a> = dyn patina_gc::SlotVisitor<CoreModel> + 'a;

/// What one collection hands its driver ([`MajorGc::collect_accounted`]).
pub(crate) struct Collected {
    /// The collection's stats.
    pub(crate) stats: GcStats,
    /// The external bytes the sweep read as it set L, for the record.
    pub(crate) external: usize,
    /// The frame bytes the marking counted ([`MarkBits::frame_bytes`]),
    /// which the driver settles the frame account from (#991).
    pub(crate) frame_bytes: usize,
}

/// One collection of `heap` from `lent`, the providers the machine lends
/// it, and the ones registered with the heap, in the order the contract's
/// driver keeps (Q1 (A) on #1053, the owner's ruling of 2026-12-10;
/// `patina_gc::Collector::collect`):
/// 1. the copy of the registered providers, taken now, after the
///    controller asked them `ready` with nothing registered since;
/// 2. the collection, from the lent providers, then the copy, with the
///    verifier's walks before and after it where `verify` asks for them
///    (`heap/verify.rs`, 5a.9), from the same providers;
/// 3. the frame account's settlement (`Heap::settle_frames`), from the
///    frame bytes the marking counted, which left the sweep at 5a.3;
/// 4. the copy's drop. It can be a holder's last owner: a provider whose
///    token dropped while the collection ran is dropped with it, here,
///    after the settlement and the sweep's reading of the external bytes,
///    and what it gives back then is out of both, and still in L until
///    the collection's finish (`GcController::finish_collection`).
///
/// `GcController::collect` and the tests' [`MajorGc::collect`] call it:
/// crate-private, with every other way to run a collection (#624).
pub(crate) fn drive_collection(
    collector: &mut MajorGc,
    heap: &mut Heap,
    lent: &[&dyn RootProvider<CoreModel>],
    verify: GcVerify,
) -> (GcStats, usize) {
    // The providers registered with the heap, beside those the machine
    // lends this collection (#682).
    let registered = heap.root_set().snapshot();
    let providers: Vec<&dyn RootProvider<CoreModel>> = (lent.iter().copied())
        .chain(registered.iter().map(|provider| &**provider))
        .collect();
    verify::run(heap, &providers, verify, verify::Phase::Before);
    let collected = collector.collect_accounted(heap, &providers);
    verify::run(heap, &providers, verify, verify::Phase::After);
    heap.settle_frames(collected.frame_bytes, false);
    drop(providers);
    drop(registered);
    (collected.stats, collected.external)
}

// ============================================================================
// Who may collect (#702)
// ============================================================================

/// The capability to collect (`PRD/GC_PRD.md` §11.3): what
/// [`GcController::safe_point`] and [`GcController::collect_at_call`] take,
/// so a loop that has none cannot reach a collection (#702).
///
/// One per carrier (addition C2): the carrier marks it held, in a word of
/// its [`Mutator`](super::mutator::Mutator), and
/// [`GcDriver::acquire`] answers `None` while it is. The outermost drivers
/// take it for their extent:
/// - the VM's `execute`, which lends it to the loop it runs;
/// - the tree-walker's run of a form, from outside any run;
/// - the loaders where a library's load ends at the top level (point B);
/// - the loaders where a library read ran out of descriptors, for one
///   collection before the load parses again (`collect_for_loader`, #783).
///
/// Every other entry into a loop is nested: it has no driver, and runs under
/// a [`NoGcScope`]. Not `Clone`, since the capability is unique. It
/// is the one way to the heap whole, and so to
/// `patina_gc::Collector::collect` (T2-13a (a) on #1053, `PRD/GC_PRD.md`
/// §11.3); everything else shares the heap (5e.2, #1057; `heap/cell.rs`).
pub struct GcDriver {
    heap: SharedHeap,
    mutator: Pin<Rc<Carrier>>,
}

impl GcDriver {
    /// The carrier's driver, or `None` if a driver entry holds it: beneath
    /// another driver's extent the entry is nested.
    pub fn acquire(heap: &SharedHeap) -> Option<Self> {
        let mutator = Pin::clone(heap.borrow().mutator());
        mutator.take_driver().then(|| Self {
            heap: heap.clone(),
            mutator,
        })
    }
}

impl GcDriver {
    /// Run `f` with a mutation context over the driver's heap, carrying
    /// `instance` (#703). The `&mut` borrow keeps the driver from reaching a
    /// collection while the context lives: the borrow checker refuses a safe
    /// point inside `f` (the [`Cx`](crate::Cx) docs show it).
    pub fn mutate<R>(
        &mut self,
        instance: &crate::Instance,
        f: impl for<'gc> FnOnce(&mut crate::Cx<'gc>) -> R,
    ) -> R {
        super::cx::enter(&self.heap, &self.mutator, instance, f)
    }

    /// The driver's heap whole, for a collection: the one way there is to a
    /// `&mut Heap` but a teardown's (5e.2, #1057).
    ///
    /// # Panics
    ///
    /// If a [`HeapCell::borrow`](super::HeapCell::borrow) is alive, or a
    /// [`NoGcScope`] is open, which the callers ask about first.
    #[track_caller]
    fn heap_whole(&mut self) -> super::cell::HeapMut<'_> {
        assert_eq!(
            self.mutator.no_gc_depth(),
            0,
            "a collection beneath a `NoGcScope`"
        );
        // SAFETY: a reference that nothing counts is a context's, or a
        // machine's own between its safe points, of which this is one. No
        // context is alive: one the driver made borrows the driver, which
        // this borrows; one made beneath a `NoGcScope` ends before the scope
        // does, and none is open; and a machine's call of a primitive ends
        // before the machine's next safe point (`cx::enter_call`'s
        // contract). None is made while this lives: each of those borrows
        // the heap first, or takes the driver.
        unsafe { self.heap.exclusive() }
    }
}

impl Drop for GcDriver {
    fn drop(&mut self) {
        self.mutator.return_driver();
    }
}

/// An extent beneath which nothing collects (`PRD/GC_PRD.md` §11.3): a
/// nested entry into a loop, or a holder's ([`GcDeferGuard::holding`]).
///
/// It raises the carrier's `no_gc_depth`
/// ([`Mutator::no_gc_depth`](super::mutator::Mutator::no_gc_depth)), and a
/// collection runs only at depth 0. So a poll beneath one leaves the event
/// posted for the outermost loop's next poll, and a collection asked for at
/// a call is posted and counted. In a check build every collection asserts
/// the depth is 0 (#702).
///
/// The first scope open opens a deferral window at its site, whose bytes
/// K16's second high-water mark measures; a collection posted while it is
/// open names it as the window it waited on (#648).
///
/// Its drop borrows the heap when it closes the last scope, to close the
/// window there, so it is not dropped inside a collection.
#[must_use = "a NoGcScope covers the extent of the binding that holds it"]
pub struct NoGcScope {
    heap: SharedHeap,
    mutator: Pin<Rc<Carrier>>,
}

impl NoGcScope {
    /// Open a scope. `#[track_caller]`, so that a deferral window it opens
    /// is named by the entry or the holder that opened it.
    #[track_caller]
    pub fn enter(heap: &SharedHeap) -> Self {
        let site = std::panic::Location::caller();
        let mutator = Pin::clone(heap.borrow().mutator());
        if mutator.enter_no_gc() == 0 {
            heap.borrow().open_deferral_window(site);
        }
        Self {
            heap: heap.clone(),
            mutator,
        }
    }
}

impl NoGcScope {
    /// Run `f` with a mutation context over the scope's heap, carrying
    /// `instance` (#703): where no driver is to hand, a nested entry's. No
    /// collection runs while the scope is open, so none runs while the
    /// context lives.
    pub fn mutate<R>(
        &self,
        instance: &crate::Instance,
        f: impl for<'gc> FnOnce(&mut crate::Cx<'gc>) -> R,
    ) -> R {
        super::cx::enter(&self.heap, &self.mutator, instance, f)
    }

    /// Run `f` in a context over `heap`, beneath a scope open for its extent,
    /// carrying the instance the heap holds until #707: how code with no
    /// driver to hand (a host, a primitive, the library loader) reads into
    /// the heap until it is given a context (#704). What `f` answers cannot
    /// name `'gc`, so no value leaves it.
    #[track_caller]
    pub fn with_cx<R>(heap: &SharedHeap, f: impl for<'gc> FnOnce(&mut crate::Cx<'gc>) -> R) -> R {
        let instance = Rc::clone(heap.borrow().instance());
        let scope = NoGcScope::enter(heap);
        scope.mutate(&instance, f)
    }

    /// [`NoGcScope::with_cx`], with `words` handed to `f` as values: how a
    /// caller that still works in words, a host or code not yet converted,
    /// hands them to code that takes a context (`PRD/GC_PRD.md` §11.3,
    /// #704). Each crosses as an embedder's value does (#605), through an
    /// [`Owned`](crate::Owned) handle read back inside the context, so this
    /// makes no word a value that a handle would not.
    #[track_caller]
    pub fn cross<const N: usize, R>(
        heap: &SharedHeap,
        words: [TaggedValue; N],
        f: impl for<'gc> FnOnce(&mut crate::Cx<'gc>, [crate::Value<'gc>; N]) -> R,
    ) -> R {
        let handles = {
            let heap = heap.borrow();
            words.map(|word| heap.hold(word))
        };
        NoGcScope::with_cx(heap, |cx| {
            let values = handles.each_ref().map(|handle| cx.held(handle));
            f(cx, values)
        })
    }

    /// [`NoGcScope::cross`] for a number of words known only at run time.
    #[track_caller]
    pub fn cross_all<R>(
        heap: &SharedHeap,
        words: &[TaggedValue],
        f: impl for<'gc> FnOnce(&mut crate::Cx<'gc>, &[crate::Value<'gc>]) -> R,
    ) -> R {
        let handles: Vec<_> = {
            let heap = heap.borrow();
            words.iter().map(|&word| heap.hold(word)).collect()
        };
        NoGcScope::with_cx(heap, |cx| {
            let values: Vec<_> = handles.iter().map(|handle| cx.held(handle)).collect();
            f(cx, &values)
        })
    }
}

impl Drop for NoGcScope {
    fn drop(&mut self) {
        if self.mutator.exit_no_gc() == 0 {
            self.heap.borrow().close_deferral_window();
        }
    }
}

/// A holder's extent: a Rust scope or value that keeps heap values no root
/// provider sees across a call that can evaluate. A library's unevaluated
/// body (`ParsedLibrary`, until it is handed to the load's registry entry,
/// #677), the tree-walker's detached `ApplyContext`. A form being expanded
/// while its imports load needs none: it is values of the context the
/// expansion runs in, beneath which nothing collects (#704).
///
/// A [`NoGcScope`], so nothing collects inside it. In a check build it also
/// records how many collections the heap has run, and its drop panics if that
/// number has changed: a collection inside the extent could have freed what
/// the holder holds (#624). It stays until each holder's data is rooted or
/// held by the machine (`PRD/GC_PRD.md` §19).
///
/// It owns its heap handle, so that a value whose life is the extent can hold
/// it, as `ParsedLibrary` does.
///
/// On a machine it does not reach the values a primitive holds across
/// `ApplyContext::apply_proc`, which takes no guard of its own there: the
/// nested loop's [`NoGcScope`] is the only deferral. The tree-walker's
/// detached `ApplyContext for Evaluator`, which no loop runs above, takes one
/// of these in each of its methods instead (#622).
pub struct GcDeferGuard {
    scope: NoGcScope,
    /// In a check build: the heap's collection count when the guard was
    /// taken, which must not have moved when it drops.
    collections_at_entry: Option<u64>,
}

impl GcDeferGuard {
    /// A holder's guard. `#[track_caller]`, so the deferral window it opens
    /// is named by the holder.
    #[track_caller]
    pub fn holding(heap: &SharedHeap) -> Self {
        let scope = NoGcScope::enter(heap);
        let collections_at_entry = GC_CHECK.then(|| heap.borrow().gc_collections());
        Self {
            scope,
            collections_at_entry,
        }
    }
}

impl Drop for GcDeferGuard {
    fn drop(&mut self) {
        // Not while unwinding: a second panic would abort the process and
        // lose the first one's message.
        if GC_CHECK
            && let Some(at_entry) = self.collections_at_entry
            && !std::thread::panicking()
        {
            let collections = self.scope.heap.borrow().gc_collections();
            if collections != at_entry {
                collected_inside_a_holder(collections - at_entry);
            }
        }
    }
}

/// The panic of a holder's guard, out of line: the drop runs on every
/// library load and every expanded form.
#[cold]
#[inline(never)]
fn collected_inside_a_holder(collections: u64) -> ! {
    panic!(
        "GC deferral violated: {collections} collection(s) ran inside a \
         GcDeferGuard::holding extent, whose holder keeps heap values no root \
         provider sees (docs/GC_DESIGN.md §7)"
    )
}

/// The panic of a collection's depth check (#702).
#[cold]
#[inline(never)]
fn collected_inside_a_no_gc_scope(depth: u32) -> ! {
    panic!(
        "GC deferral violated: a collection ran with {depth} NoGcScope(s) \
         open; a collection runs only at depth 0 (docs/GC_DESIGN.md §7)"
    )
}

// ============================================================================
// No-collection windows
// ============================================================================

/// RAII scope over a window that must not reach a GC poll: a stretch of code
/// whose soundness a comment argues from where the safe points are, such as
/// a value held only in a Rust local until the next write, as a capture's
/// extents are until its object holds them (#624, design §7). Every poll
/// site asserts that no scope is open
/// ([`AssertNoGcCount::assert_none_open`]), a poll inside one of the VM's
/// instructions as well as a loop's iteration (#864), so a poll added inside
/// a window, or a dispatch loop entered from one, panics at once, even while
/// it is nested or would not collect, instead of freeing a live value on the
/// day it can.
///
/// The rule it carries: a comment that argues "no safe point here" comes
/// with an `AssertNoGc` over the same lines (AGENTS.md).
///
/// Not a [`NoGcScope`]: a collection posted beneath one waits for depth 0,
/// where it runs; inside an `AssertNoGc` no poll may be reached at all.
///
/// A depth counter on the heap, maintained in check builds
/// ([`GC_CHECK`]) only: a plain release build keeps no count
/// and checks nothing. The scope holds its own handle on the counter, so
/// opening it takes one shared heap borrow and closing it takes none; it may
/// be dropped while the heap is borrowed.
///
/// To end a window partway through a function, pass the scope on by value and
/// drop it where the window closes, as the VM's stub pushers do once they
/// have written a transfer's operands back.
#[must_use = "an AssertNoGc covers the extent of the binding that holds it"]
pub struct AssertNoGc {
    open: Option<Rc<Cell<u32>>>,
}

impl AssertNoGc {
    /// Open a window. Must not be called inside a collection.
    #[inline]
    pub fn new(heap: &SharedHeap) -> Self {
        let open = GC_CHECK.then(|| {
            let open = heap.borrow().open_assert_no_gc.clone();
            open.set(open.get() + 1);
            open
        });
        Self { open }
    }
}

impl Drop for AssertNoGc {
    #[inline]
    fn drop(&mut self) {
        if GC_CHECK && let Some(open) = &self.open {
            open.set(open.get() - 1);
        }
    }
}

/// The poll-site half of [`AssertNoGc`]: the heap's count of open scopes,
/// taken once at loop entry like the carrier, or once by a machine that
/// keeps it for its polls (the VM's `VmState`, #864), so a poll's check is
/// one load and one compare in a check build and nothing in a plain
/// release.
///
/// Empty in a plain release build, which keeps no count: a machine that
/// holds one keeps its layout, and taking one borrows nothing.
pub struct AssertNoGcCount {
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    open: Rc<Cell<u32>>,
}

impl AssertNoGcCount {
    pub fn of(heap: &SharedHeap) -> Self {
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        let _ = heap;
        Self {
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            open: heap.borrow().open_assert_no_gc.clone(),
        }
    }

    /// Panic if an [`AssertNoGc`] scope is open. Call at every poll site,
    /// before its safe point, on every iteration: not inside
    /// [`GcController::safe_point`], which returns before it would get there
    /// unless a collection is pending and the loop holds the driver at depth
    /// 0, so a check there would almost never run.
    #[inline(always)]
    pub fn assert_none_open(&self) {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            let n = self.open.get();
            if n != 0 {
                polled_inside_an_assert_no_gc(n);
            }
        }
    }
}

#[cfg(any(debug_assertions, feature = "gc-check"))]
#[cold]
#[inline(never)]
fn polled_inside_an_assert_no_gc(open: u32) -> ! {
    panic!(
        "GC poll inside an AssertNoGc scope ({open} open): a safe point was \
         reached in a window whose soundness assumes none (docs/GC_DESIGN.md §7)"
    )
}

// ============================================================================
// Policy
// ============================================================================

/// What kind of collection a primitive asks for at its call
/// (`patina_primitives::Step::Collect`, #639): `patina-gc`'s
/// [`CollectionKind`](patina_gc::CollectionKind) since 5a.3 (D14 on #1053),
/// kept at this name and path (`docs/README.md`).
pub use patina_gc::CollectionKind as CollectKind;

/// What a machine collects for at a call, between a primitive's start and
/// its resumption ([`GcController::collect_at_call`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AtCall {
    /// The primitive asked for a collection of this kind.
    Asked(CollectKind),
    /// The primitive is a read that is about to wait, and an idle collection
    /// is due (5e.6, #1057; [`Cx::idle_due`](crate::Cx::idle_due)). Where it
    /// cannot run, nothing is posted: a later point is no wait.
    Idle,
    /// The primitive is about to make something large, and the heap's limit
    /// has no room for it (5e.8, #1057; [`Cx::room_for`](crate::Cx::room_for)).
    /// Asked for only where it can run, so nothing is posted either.
    Room,
}

/// When automatic collection fires. Shared by both backends: `PATINA_GC` and
/// `PATINA_GC_STRESS` are process-global, so the mode table lives here rather
/// than being re-derived per backend (design §6).
///
/// A backend reads it from the environment when it is made
/// ([`GcMode::from_env`]). A test that compares collecting with not
/// collecting names its mode instead, through the backends' `with_gc_mode`
/// constructors, so that a stress lane's variable does not turn its
/// not-collecting side into a collecting one (#626).
#[derive(Clone, Copy, Debug)]
pub enum GcMode {
    /// Collect only when `(gc)` has been called, or an open or a library
    /// read has run out of descriptors (#607, #783). **Testing lanes only**
    /// (`PATINA_GC=0`): the differential suite needs a no-collection
    /// reference run to diff the collecting modes against. Not a supported
    /// user configuration — Patina always runs with GC.
    Off,
    /// Collect on the collector's adaptive threshold, in bytes: after
    /// `max(8 MiB, 2·L)` of allocation (#606). The default since 2026-08-03
    /// (#11): the §6.1 trigger redesign made the standing cost of an enabled
    /// collector indistinguishable from off, so enabling costs only the
    /// pauses themselves.
    On,
    /// Collect at the `n`th poll since the last collection, whatever was
    /// allocated, ignoring the adaptive floor (5e.4, #1057; the `n`th
    /// allocation until then). A nested loop's polls count too, and the
    /// collection they make due waits for a poll that may run it. The
    /// differential-testing lane.
    Stress(usize),
    /// Collect once `n` allocations have happened since the last collection,
    /// whatever their size: the survival of an `n`-allocation nursery, in the
    /// census build alone (`PATINA_GC_CENSUS_NURSERY`, `census.rs`).
    #[cfg(feature = "gc-census")]
    Nursery(usize),
    /// Collect at every outermost safe point (`PATINA_GC_ZEAL=entry`, #625).
    /// Its threshold is 0, so the pending flag is raised again as soon as a
    /// collection re-installs it: what stress does at an interval of 1,
    /// under a name of its own. A torture lane, which runs on a subset of
    /// the suite (`scripts/run_gc_zeal.sh`).
    Zeal,
    /// Collect as [`GcMode::Zeal`] does, with the verifier on before and
    /// after every collection, the heap's walk and the roots' both
    /// (`PATINA_GC_ZEAL=major`; Q-Z1 (b) on #1053, the owner's ruling of
    /// 2026-12-15; `heap/verify.rs`). Every collection is a major until
    /// stage 7's minors, and `entry` already collects at every outermost
    /// poll, so the two differ only in the verifier until then; the name
    /// says what is collected, so that `major`, `minor` and `alternate`
    /// stay one family at stage 7. Its verifier reads the stale-reference
    /// checks: a check build's mode.
    ZealMajor,
    /// Never collect, `(gc)` and a descriptor retry included
    /// (`PATINA_GC=null`; `PRD/GC_PRD.md` §16, 5a.9 on #1053): the lower
    /// bound the GC benchmark set reads its collectors against, as
    /// `NullGc` is the conformance suite's. A collection posted anyway, by
    /// descriptor pressure or a nested loop's `(gc)`, is dropped at the next
    /// safe point; `(gc)` does nothing, and an open or a library read that
    /// ran out of descriptors reports its error without retrying. Memory
    /// grows without bound: a measurement mode, never a configuration.
    Null,
}

impl GcMode {
    /// Read the mode from the environment. Adaptive collection is always on;
    /// the variables exist for the differential test lanes
    /// (`docs/GC_DESIGN.md` §11): `PATINA_GC=0` produces the no-collection
    /// reference run, `PATINA_GC_STRESS` takes an optional count of polls
    /// (`=1`, the default, collects at every one; larger values trade
    /// coverage for runtime), and `PATINA_GC_ZEAL=entry` collects at every
    /// outermost safe point. A census build reads
    /// `PATINA_GC_CENSUS_NURSERY` too, after those two.
    ///
    /// Zeal wins over stress, and stress over `PATINA_GC=0`. `entry` and
    /// `major` ([`GcMode::ZealMajor`], 5a.9) are the zeal modes today's
    /// collector has, spelled as GC_PRD §14 spells them; the PRD's others
    /// (`minor`, `alternate`, `move-all`) come with the redesign. Any other
    /// value panics rather than run a torture lane that is quietly not
    /// torturing anything, and so does `major` in a build without the
    /// stale-reference checks, which its verifier reads.
    ///
    /// `PATINA_GC` takes `0`, `null` ([`GcMode::Null`], 5a.9), and `1` for
    /// the default; unset or empty is the default too. Any other value
    /// panics, whatever the other two say, so that a lane asking for a mode
    /// this build does not have, or a misspelling, does not run as an
    /// ordinary collecting one (#1053). `null` with zeal or stress set
    /// panics too: one says never collect, the other collect often.
    pub fn from_env() -> Self {
        fn flag(name: &str) -> Option<String> {
            std::env::var(name)
                .ok()
                .filter(|v| !v.is_empty() && v != "0")
        }

        const VALUES: &str = "the values are `0` (collect only on request), `null` \
                              (never collect) and `1` or unset (the default)";
        let (off, null) = match std::env::var("PATINA_GC").as_deref() {
            Ok("0") => (true, false),
            Ok("null") => (false, true),
            Ok("" | "1") | Err(std::env::VarError::NotPresent) => (false, false),
            Ok(other) => panic!("PATINA_GC={other}: {VALUES}"),
            Err(std::env::VarError::NotUnicode(other)) => {
                panic!("PATINA_GC={}: {VALUES}", other.to_string_lossy())
            }
        };
        if null {
            for name in ["PATINA_GC_ZEAL", "PATINA_GC_STRESS"] {
                if let Some(v) = flag(name) {
                    panic!(
                        "PATINA_GC=null with {name}={v}: `null` never collects, \
                         so it takes no torture mode"
                    );
                }
            }
            return GcMode::Null;
        }

        if let Some(v) = flag("PATINA_GC_ZEAL") {
            match v.as_str() {
                "entry" => GcMode::Zeal,
                "major" => {
                    verify::require_checks("PATINA_GC_ZEAL=major");
                    GcMode::ZealMajor
                }
                other => panic!(
                    "PATINA_GC_ZEAL={other}: today's collector has two zeal modes, \
                     `entry` (collect at every outermost safe point) and `major` \
                     (the same, with the verifier on); GC_PRD §14's others come \
                     with the redesign"
                ),
            }
        } else if let Some(v) = flag("PATINA_GC_STRESS") {
            GcMode::Stress(v.parse().unwrap_or(1).max(1))
        } else if let Some(nursery) = Self::census_nursery() {
            nursery
        } else if off {
            GcMode::Off
        } else {
            GcMode::On
        }
    }

    /// The nursery `PATINA_GC_CENSUS_NURSERY` asks a census build for.
    fn census_nursery() -> Option<Self> {
        #[cfg(feature = "gc-census")]
        if let Ok(v) = std::env::var("PATINA_GC_CENSUS_NURSERY") {
            let n = v.parse().ok().filter(|n| *n > 0);
            let n = n.unwrap_or_else(|| {
                panic!("PATINA_GC_CENSUS_NURSERY={v}: a number of allocations, over 0")
            });
            return Some(GcMode::Nursery(n));
        }
        None
    }
}

/// The variable that sets each mode, spelled as a lane sets it: what the
/// collection-count record (`PATINA_GC_COUNT_DIR`) says the process ran under.
impl std::fmt::Display for GcMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GcMode::Off => f.write_str("PATINA_GC=0"),
            GcMode::On => f.write_str("adaptive"),
            GcMode::Stress(n) => write!(f, "PATINA_GC_STRESS={n}"),
            #[cfg(feature = "gc-census")]
            GcMode::Nursery(n) => write!(f, "PATINA_GC_CENSUS_NURSERY={n}"),
            GcMode::Zeal => f.write_str("PATINA_GC_ZEAL=entry"),
            GcMode::ZealMajor => f.write_str("PATINA_GC_ZEAL=major"),
            GcMode::Null => f.write_str("PATINA_GC=null"),
        }
    }
}

/// A GC mode paired with the collector instance a backend owns.
///
/// Shared by both backends so the mode table, the `(gc)`-request rule, and the
/// env-var grammar have one implementation rather than one per backend.
pub struct GcController {
    mode: GcMode,
    collector: MajorGc,
    /// The verifier's walks around each collection (`heap/verify.rs`):
    /// what `PATINA_GC_VERIFY` and `PATINA_GC_VERIFY_ROOTS` ask for, and
    /// both under [`GcMode::ZealMajor`].
    verify: GcVerify,
    /// What the last collection's finish has still to tell the idle
    /// collections' back-off (`heap/idle.rs`).
    owed: Option<Owed>,
}

/// [`GcController::owed`].
enum Owed {
    /// The byte trigger or the heap's limit brought it: one of those the
    /// back-off counts.
    Paced,
    /// It was an idle one, which found this footprint: the rest of its work.
    Idle { footprint: usize },
}

impl GcController {
    /// A controller in the mode the environment selects: what every backend
    /// uses unless a test names a mode.
    pub fn from_env() -> Self {
        Self::new(GcMode::from_env())
    }

    /// A controller in `mode`, whatever the environment says: for the
    /// backends' `with_gc_mode` constructors, which a test that compares
    /// collecting with not collecting uses (#626). Not an interface: an
    /// embedder's interpreter collects in the mode the environment selects.
    ///
    /// The verifier is read from the environment whatever the mode: it
    /// changes no output, only panics where a check fails, so a test that
    /// names its mode still runs it in a verifying lane.
    #[doc(hidden)]
    pub fn new(mode: GcMode) -> Self {
        count_log::open_if_asked();
        // A misspelt `PATINA_DETERMINISTIC` ends the process here, as the
        // other variables' do, and not at some wait.
        super::idle::deterministic();
        let by_mode = match mode {
            GcMode::ZealMajor => GcVerify::ALL,
            _ => GcVerify::OFF,
        };
        Self {
            mode,
            collector: MajorGc::new(),
            verify: by_mode.union(GcVerify::from_env()),
            owed: None,
        }
    }

    /// Name `backend` in the collection-count record (`PATINA_GC_COUNT_DIR`)
    /// as one this process made, so that the nightly stress lane can check
    /// that its tree-walker job ran the tree-walker (#626). Each backend
    /// calls it when it makes its controller. Not an interface.
    #[doc(hidden)]
    pub fn note_backend(backend: &'static str) {
        count_log::note_backend(backend);
    }

    /// The threshold at which `Heap::charge_refills` should raise the
    /// collection-pending flag — the mode made concrete, and the single owner
    /// of that mapping. A backend installs this into its heap when the pair
    /// is wired up (`Heap::set_gc_threshold`); `GcController::collect`
    /// re-installs it after each collection, and
    /// [`GcController::finish_collection`] again when the backend's work
    /// after the collection moved L: the only points the adaptive term
    /// changes. A heap with no controller attached keeps its inert
    /// [`GcThreshold::NEVER`] default, where only `(gc)` raises the flag.
    ///
    /// The adaptive default counts bytes (#606); stress counts polls, as its
    /// lanes' pinned collection counts assume. Every mode that
    /// collects on its own counts descriptor pressure too (#607,
    /// `heap/account.rs`); `PATINA_GC=0` does not, so its reference run
    /// collects only where `(gc)`, or an open or a library read that ran
    /// out of descriptors (#607, #783), asks to.
    pub fn current_threshold(&self) -> GcThreshold {
        let threshold = match self.mode {
            GcMode::Off | GcMode::Null => return GcThreshold::NEVER,
            GcMode::On => GcThreshold::bytes(self.collector.auto_threshold()),
            GcMode::Stress(n) => GcThreshold::polls(n),
            #[cfg(feature = "gc-census")]
            GcMode::Nursery(n) => GcThreshold::allocations(n),
            // Already crossed: installing it raises the pending flag, and
            // `collect` re-installs it after every sweep.
            GcMode::Zeal | GcMode::ZealMajor => GcThreshold::polls(0),
        };
        threshold.with_descriptors(account::descriptor_pressure_threshold())
    }

    /// Collect now. Crate-private (#624): a backend collects through
    /// [`GcController::safe_point`] and [`GcController::collect_at_call`],
    /// each of which takes the driver and decides by the depth. In a check
    /// build this asserts the depth again, at every collection, so a path
    /// that reached here beneath a [`NoGcScope`] panics rather than freeing
    /// what the scope's holder holds (#702).
    ///
    /// `reason`: why, for a collection at a call (`collect_at_call`);
    /// otherwise the pending flag brought it, and the counts say why. The
    /// collection is recorded for the telemetry (#648),
    /// and the backend completes it with
    /// [`GcController::finish_collection`] once its own work after the
    /// collection is done. The L and the threshold set here are the
    /// sweep's, and stand if no backend finishes the collection.
    pub(crate) fn collect(
        &mut self,
        heap: &mut Heap,
        roots: &[&dyn RootProvider<CoreModel>],
        reason: Option<CollectReason>,
    ) -> GcStats {
        if GC_CHECK {
            let depth = heap.mutator().no_gc_depth();
            if depth != 0 {
                collected_inside_a_no_gc_scope(depth);
            }
        }
        let started = Instant::now();
        let reason = reason.unwrap_or_else(|| self.reason(heap));
        self.owed = match reason {
            CollectReason::Bytes | CollectReason::Limit => Some(Owed::Paced),
            CollectReason::Idle => Some(Owed::Idle {
                footprint: heap.footprint(),
            }),
            _ => None,
        };
        let allocated = heap.bytes_since_gc() as u64;
        let held = heap.live_bytes().saturating_add(allocated as usize);
        let reclaimed = heap.bytes_reclaimed();
        let (wait_bytes, wait) = heap.take_collection_wait(started);
        let (stats, external) = drive_collection(&mut self.collector, heap, roots, self.verify);
        count_log::note_collection();
        // An idle one freed nothing, as the pacing goes: it neither makes a
        // poor pair nor ends the boost.
        let held = if reason == CollectReason::Idle {
            0
        } else {
            held
        };
        self.collector
            .judge_yield(held, reason == CollectReason::Bytes);
        // Sweep lowered the pending flag; re-arm the threshold that raises it.
        // This is what lets a refill compare against a stored number
        // instead of safe points re-deriving the policy per instruction.
        heap.set_gc_threshold(heap.within_limit(self.current_threshold()));
        heap.record_collection(CollectionRecord {
            start: started.saturating_duration_since(super::telemetry::epoch()),
            reason,
            phases: stats.last_phases,
            number: heap.gc_collections(),
            allocated,
            live: heap.live_bytes(),
            freed: heap.bytes_reclaimed().saturating_sub(reclaimed),
            // The sweep's reading, the one L was set from, and not the
            // bytes held now: the finish's settle takes what marking found
            // from the two (`Heap::settle_live_bytes`).
            external,
            live_objects: stats.last_marked,
            work: stats.last_work,
            wait_bytes,
            wait,
        });
        stats
    }

    /// Finish the collection just run, once the backend has done its work
    /// after it, which took `after`: the VM's code release, timed; nothing
    /// on the tree-walker, which passes zero. A collection is complete only
    /// here, in two respects.
    ///
    /// **The account is settled.** The sweep set L from the external bytes
    /// held as it ended, and `GcController::collect` armed the threshold
    /// from that L. The backend's work can give external bytes back after
    /// that: the VM's code release drops each namespace whose last holder
    /// was a dead unit's link table (#836), so the sweep's L counted every
    /// such namespace live, and a loop that makes them saw each collection
    /// come about 1.76 times further off than the one before. So L becomes
    /// what marking found live plus the external bytes held now
    /// (`Heap::settle_live_bytes`), the collector's L follows, and the
    /// threshold is armed again through [`GcController::current_threshold`],
    /// so each mode keeps its rule. Where the external bytes are as the
    /// sweep read them, on the tree-walker and at most of the VM's
    /// collections, nothing is written. O(1), and nowhere near allocation
    /// or dispatch.
    ///
    /// Installing a lower threshold raises the pending flag if the bytes
    /// charged since the sweep already reach it
    /// ([`Heap::set_gc_threshold`]); nothing lowers the flag, so a threshold
    /// the settle raised leaves a post made under the lower one standing,
    /// and its collection comes early. Neither arises today: the drain
    /// allocates nothing (F4), and code release only gives back.
    ///
    /// The settle reaches the external bytes alone. What marking found
    /// live in the heap stands, and nothing the code release lets go of
    /// is in it: a unit's constants are its descriptors', traced only while
    /// one is marked (#943), and the release lets go of the units whose
    /// descriptors the sweep found dead.
    ///
    /// **The record is completed** with the backend's time (#648), and its
    /// `live` and `external` say the settled figures, so `PATINA_GC_LOG` and
    /// `(gc-stats)` agree.
    ///
    /// **An idle collection's sweep is run to its end** (5e.6, #1057), after
    /// its record, and its empty blocks given back ([`Heap::finish_idle`]):
    /// a program that waits reaches no poll to do it at.
    ///
    /// It borrows the heap itself, for the settle and the record alone, so a
    /// backend calls it with no borrow held and after its drops: a holder's
    /// `Drop` gives back through the shared account with no heap borrow, and
    /// must have run before the account is read. This is the only way to
    /// complete a record from outside the crate, so no backend finishes a
    /// collection without settling it. One a backend never finishes keeps
    /// the sweep's L and threshold until the next collection, whose record
    /// closes its own.
    pub fn finish_collection(gc: &RefCell<Self>, heap: &SharedHeap, after: std::time::Duration) {
        gc.borrow_mut().finish(&heap.borrow(), after);
    }

    /// [`GcController::finish_collection`], with the controller and the
    /// heap in hand.
    fn finish(&mut self, heap: &Heap, after: std::time::Duration) {
        if heap.settle_live_bytes() {
            self.collector.settle(heap.live_bytes(), heap.code_bytes());
            heap.set_gc_threshold(heap.within_limit(self.current_threshold()));
        }
        heap.finish_record(after);
        heap.check_limit();
        match self.owed.take() {
            Some(Owed::Paced) => heap.note_paced(),
            Some(Owed::Idle { footprint }) => {
                heap.finish_idle(footprint, self.collector.target());
            }
            None => {}
        }
    }

    /// Why the pending flag brought a collection: the count that crossed
    /// its threshold, or a post (`Heap::defer_collection`) if none did.
    fn reason(&self, heap: &Heap) -> CollectReason {
        let threshold = heap.gc_threshold.get();
        if threshold.polls == 0 {
            CollectReason::Zeal
        } else if (threshold.polls != usize::MAX && heap.mutator().ticks() == 0)
            || heap.nursery_full(threshold)
        {
            CollectReason::Stress
        } else if heap.account.shared.since_gc.get() >= threshold.bytes {
            CollectReason::Bytes
        } else if heap.account.shared.descriptors.get() >= threshold.descriptors {
            CollectReason::Descriptors
        } else if heap.near_limit() {
            CollectReason::Limit
        } else {
            CollectReason::Posted
        }
    }

    /// Run a backend safe point.
    ///
    /// This owns the *rules* every backend must not restate: `(gc)` is honored
    /// even when automatic collection is off; only the driver collects, and
    /// only at depth 0, with no [`NoGcScope`] open; the heap is taken
    /// whole once, for the whole collection. Backends supply only what is genuinely theirs —
    /// their root set.
    ///
    /// `with_roots` receives a `collect` callback and decides whether to call
    /// it. That inversion lets a backend lend roots that borrow from its own
    /// frame (a transient step provider) and lets it *abort* — returning
    /// without calling `collect` — when a root is unavailable, which must
    /// never degrade into tracing a partial root set. A registered provider
    /// that is not ready (`RootProvider::ready`: the library registry, while
    /// a load holds it mutably) makes the collection wait the same way. The
    /// pending flag stays raised across either, so the next safe point
    /// retries.
    ///
    /// The fast path is one load of the poll word, through the driver's
    /// carrier, and one branch — no borrow of the heap, no mode dispatch. The
    /// collection *decision* was already made where it becomes true, in
    /// `Heap::charge_refills` / `Heap::request_gc`, which post it to the carrier
    /// (design §6.1, #699), or, under stress, by the backend's poll itself,
    /// which counts before it comes here ([`GcController::post_counted`]).
    ///
    /// Returns whether a collection ran, for a backend with work to do after
    /// one (the VM's code release, #338). It cannot tell from the carrier:
    /// under [`GcMode::Zeal`] a collection is posted again before the
    /// collection returns.
    #[inline]
    pub fn safe_point(
        gc: &RefCell<Self>,
        driver: &mut GcDriver,
        with_roots: impl FnOnce(&mut dyn FnMut(&[&dyn RootProvider<CoreModel>])),
    ) -> bool {
        if !driver.mutator.poll_due() {
            return false;
        }
        Self::safe_point_cold(gc, driver, with_roots)
    }

    /// The rare branch, out of line so only the fast path inlines into the
    /// caller's dispatch loop.
    #[inline(never)]
    fn safe_point_cold(
        gc: &RefCell<Self>,
        driver: &mut GcDriver,
        with_roots: impl FnOnce(&mut dyn FnMut(&[&dyn RootProvider<CoreModel>])),
    ) -> bool {
        // Something else may be what is posted: a slice of the last
        // collection's sweep (5e.5, #1057), or, in a plain build under
        // stress, nothing, the poll word held at zero to count the polls.
        if !driver.mutator.gc_posted() {
            return false;
        }
        // `PATINA_GC=null` drops what was posted: nothing collects.
        if matches!(gc.borrow().mode, GcMode::Null) {
            driver.mutator.collected();
            return false;
        }
        // Beneath a `NoGcScope` — a holder's extent, a nested entry — the
        // collection stays posted for the next poll at depth 0 (#702).
        if driver.mutator.no_gc_depth() != 0 {
            return false;
        }
        // A test's switch, absent from a build without `test-support`
        // (`Heap::set_skip_safe_points`, #639).
        #[cfg(feature = "test-support")]
        if driver.heap.borrow().skips_safe_points() {
            return false;
        }
        let mut collected = false;
        with_roots(&mut |roots| {
            let mut h = driver.heap_whole();
            // A registered provider that cannot report its roots now, and
            // the collection waits, as when the backend's own are unavailable.
            if !h.root_set().ready() {
                return;
            }
            gc.borrow_mut().collect(&mut h, roots, None);
            collected = true;
        });
        // With the heap's borrow released, before the machine resumes: the
        // collection's finalizers (#785).
        if collected {
            super::finalize::finalize_after_collection(&driver.heap);
        }
        collected
    }

    /// One slice of the last collection's sweep of the blocks, where a poll
    /// found it posted (5e.5, #1057; `docs/GC_DESIGN.md` §4.5): the blocks
    /// classified, then caught up with the mark epochs, which the pause did
    /// while it stopped the program (#616). A backend's poll calls it where
    /// it did not collect, whatever scope is open and whoever holds the
    /// driver: it moves and frees nothing a program can reach.
    #[cold]
    #[inline(never)]
    pub fn sweep_slice(heap: &SharedHeap) {
        heap.borrow().sweep_slice();
    }

    /// Post the collection that a counted poll made due (`PATINA_GC_STRESS`;
    /// 5e.4, #1057): a backend's poll calls it where
    /// [`Carrier::count_poll`], or [`Carrier::count_held_poll`] on its slow
    /// path, says that this is the poll.
    #[cold]
    #[inline(never)]
    pub fn post_counted(heap: &SharedHeap) {
        heap.borrow().request_gc();
    }

    /// Count a poll made outside every loop, off any hot path: where a
    /// library's load ends at the top level (point B, #677), whose caller
    /// then asks whether a collection is posted.
    pub fn count_poll_outside(heap: &SharedHeap) {
        let due = heap.borrow().mutator().tick();
        if due {
            Self::post_counted(heap);
        }
    }

    /// Run the collection a primitive asked for at its call
    /// (`patina_primitives::Step::Collect`, #639): `(gc)`'s, and the
    /// collect-and-retry of an open that ran out of descriptors (#607). The
    /// machine calls it at a poll of its own, with the caller suspended at
    /// the call's return pc and every live value where `with_roots` finds
    /// it: the VM in `resume_stub`'s frame (`CollectAtCall`), the tree-walker
    /// at the top of its trampoline (`StepResult::CollectAtCall`). The
    /// loaders call it too, outside any run, with a driver they take, when a
    /// library read ran out of descriptors (`collect_for_loader`, #783).
    /// And an idle collection (5e.6, #1057), at the call of a read that is
    /// about to wait, or outside any run before the REPL's prompt: it runs
    /// only if it is due, and is never posted ([`AtCall::Idle`]). Nor is one
    /// for the room a large request needs ([`AtCall::Room`]; 5e.8).
    /// Returns whether a collection ran.
    ///
    /// It collects where a safe point may: with the driver, which only the
    /// outermost loop has, and at depth 0, with no [`NoGcScope`] open — no
    /// holder's extent, no nested entry. And with no [`AssertNoGc`] scope
    /// open, which it asserts in a check build, as every poll site does. It
    /// collects in every mode, `PATINA_GC=0` included, as `(gc)` always has,
    /// but [`GcMode::Null`], where it answers false and posts nothing.
    ///
    /// Beneath a `NoGcScope` it posts the collection for the next safe point
    /// that may collect, as `(gc)` did everywhere before #639, and counts it
    /// ([`Heap::defer_collection`], `(gc-stats)`'s `deferred-collections`);
    /// a loop with no driver does the same through
    /// [`GcController::post_at_call`]. So does a collection whose roots are
    /// not all at hand, as at a safe point: a registered provider that is
    /// not ready, as the library registry is not while a load holds it
    /// mutably, or a `with_roots` that returns without calling `collect`.
    pub fn collect_at_call(
        gc: &RefCell<Self>,
        driver: &mut GcDriver,
        at: AtCall,
        with_roots: impl FnOnce(&mut dyn FnMut(&[&dyn RootProvider<CoreModel>])),
    ) -> bool {
        AssertNoGcCount::of(&driver.heap).assert_none_open();
        let reason = match at {
            // The one kind there is: a full collection.
            AtCall::Asked(CollectKind::Major) => CollectReason::Call,
            AtCall::Idle if driver.heap.borrow().idle_due() => CollectReason::Idle,
            AtCall::Idle => return false,
            AtCall::Room => CollectReason::Limit,
        };
        // `PATINA_GC=null`: declined, and posted for nothing.
        if matches!(gc.borrow().mode, GcMode::Null) {
            return false;
        }
        let mut collected = false;
        if driver.mutator.no_gc_depth() == 0 {
            with_roots(&mut |roots| {
                let mut h = driver.heap_whole();
                if !h.root_set().ready() {
                    return;
                }
                gc.borrow_mut().collect(&mut h, roots, Some(reason));
                collected = true;
            });
        }
        if collected {
            // Before the call that asked for the collection runs again: an
            // open retried finds the dead ports' descriptors closed (#785).
            super::finalize::finalize_after_collection(&driver.heap);
        } else if matches!(at, AtCall::Asked(_)) {
            driver.heap.borrow().defer_collection();
        }
        collected
    }

    /// A collection asked for at a call in a loop with no driver: a nested
    /// entry's, which cannot collect. Posted for the outermost loop's next
    /// safe point, and counted, as [`GcController::collect_at_call`] posts
    /// one beneath a [`NoGcScope`]; checked for an open [`AssertNoGc`]
    /// scope, as every poll site is. An idle collection is not posted, nor
    /// one for room.
    pub fn post_at_call(heap: &SharedHeap, at: AtCall) {
        AssertNoGcCount::of(heap).assert_none_open();
        match at {
            AtCall::Asked(CollectKind::Major) => heap.borrow().defer_collection(),
            AtCall::Idle | AtCall::Room => {}
        }
    }
}

/// `PATINA_GC_COUNT_DIR`: a record of how many collections the process ran,
/// for a stress lane to assert that its run collected (#626).
///
/// A lane that passes with no collections has tested nothing, and four have
/// (#5, #164, #200, #201): the variable that sets the mode did not reach the
/// process, or the program allocated too little to cross the interval. Each
/// is invisible in the program's output. A test binary has no hook at its
/// exit and the CLI leaves through `process::exit`, so the record is
/// rewritten at every collection rather than written once at the end.
///
/// When the variable names a directory, the first collector the process
/// makes creates `gc-count.<pid>` there, holding one line,
/// `pid=<pid> exe=<executable> env=<mode> backends=<kinds> collections=<n>`,
/// `n` zero-padded to 20 digits. The record is written at once with a count
/// of zero, so a process that never collects leaves a zero rather than no
/// file, and a directory with no record means the variable never reached a
/// process. `env` is the mode the environment selects ([`GcMode`]'s
/// `Display`): a backend made with an explicit mode still counts, so a lane
/// pins a minimum well above what those reach. `backends` is the kinds of
/// backend the process has made, sorted and comma-separated (`vm`,
/// `tree-walker`), or `none`, so that a lane can check that it ran the
/// backend it meant to: the tree-walker's Larceny job would otherwise pass on
/// the VM, whose tallies are nearly all the same.
///
/// The count is of the whole process, every backend in it: a test binary
/// running tests on parallel threads writes one record. The cost when the
/// variable is set is a seek and a write per collection, small beside the
/// collection; unset, a `OnceLock` read.
mod count_log {
    use super::GcMode;
    use std::collections::BTreeSet;
    use std::io::{Seek, SeekFrom, Write};
    use std::sync::{Mutex, MutexGuard, OnceLock};

    struct Log {
        file: std::fs::File,
        /// The record up to the backends, fixed for the process.
        prefix: String,
        backends: BTreeSet<&'static str>,
        collections: u64,
    }

    impl Log {
        fn write(&mut self) {
            let backends = if self.backends.is_empty() {
                "none".to_string()
            } else {
                self.backends.iter().copied().collect::<Vec<_>>().join(",")
            };
            let record = format!(
                "{}backends={backends} collections={:020}\n",
                self.prefix, self.collections
            );
            // A diagnostic: a failed write leaves an older record, which only
            // a lane reads, and it reads it as fewer collections. The length
            // is set after the write, since naming the first backend makes
            // the record shorter than the `none` before it.
            let _ = self
                .file
                .seek(SeekFrom::Start(0))
                .and_then(|_| self.file.write_all(record.as_bytes()))
                .and_then(|_| self.file.set_len(record.len() as u64));
        }
    }

    fn log() -> Option<&'static Mutex<Log>> {
        static LOG: OnceLock<Option<Mutex<Log>>> = OnceLock::new();
        LOG.get_or_init(open).as_ref()
    }

    fn open() -> Option<Mutex<Log>> {
        // An empty value is what a shell script makes of an unset variable;
        // the same guard `GcMode::from_env` uses.
        let dir = std::env::var("PATINA_GC_COUNT_DIR")
            .ok()
            .filter(|v| !v.is_empty() && v != "0")?;
        let pid = std::process::id();
        // A new file, never an old one: a pid reused within one directory
        // gets a suffix rather than adding to another process's count.
        let mut suffix = String::new();
        let mut attempt = 0;
        let file = loop {
            let path = std::path::Path::new(&dir).join(format!("gc-count.{pid}{suffix}"));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(file) => break file,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 100 => {
                    attempt += 1;
                    suffix = format!(".{attempt}");
                }
                Err(e) => {
                    // Loud: a lane reads a missing record as a process that
                    // was never watched, and says so, but not why.
                    eprintln!("patina: PATINA_GC_COUNT_DIR={dir}: {}: {e}", path.display());
                    return None;
                }
            }
        };
        let exe = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_else(|| "unknown".to_string());
        let mut log = Log {
            file,
            prefix: format!("pid={pid} exe={exe} env={} ", GcMode::from_env()),
            backends: BTreeSet::new(),
            collections: 0,
        };
        log.write();
        Some(Mutex::new(log))
    }

    /// The record, if the variable asks for one. Never poison-panics: a
    /// record has no invariant a panic elsewhere can have broken.
    fn locked() -> Option<MutexGuard<'static, Log>> {
        log().map(|log| log.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Create the record, with no collections, if the variable asks for one.
    pub(super) fn open_if_asked() {
        log();
    }

    /// Count a collection, if the variable asks for a record.
    pub(super) fn note_collection() {
        if let Some(mut log) = locked() {
            log.collections += 1;
            log.write();
        }
    }

    /// Name a backend the process made, if the variable asks for a record.
    pub(super) fn note_backend(backend: &'static str) {
        if let Some(mut log) = locked()
            && log.backends.insert(backend)
        {
            log.write();
        }
    }
}

// ============================================================================
// Marking
// ============================================================================

/// The roots the heap holds itself, which every marking of it traces
/// whichever backend collects: a host's handles (`heap/handles.rs`, #605),
/// since a handle whose value was freed would read its granules' next tenant,
/// visited, not only marked, since a handle's value can be anything; their
/// environments go to the walk state. And the default
/// prompt tag, a root while the heap lives (#957), visited, not only
/// marked: its name is a symbol no table holds, which only the tag's trace
/// keeps (4g.2). The syntax markers are no roots, being immortal (5c.10,
/// #1055), and nor are the interned symbols: their table is weak (5c.6).
pub(crate) fn trace_heap_roots<V: patina_gc::SlotVisitor<CoreModel> + ?Sized>(
    heap: &Heap,
    visitor: &mut V,
) {
    heap.handles.as_ref().trace(visitor);
    if let Some(tag) = heap.default_prompt_tag.get() {
        visitor.pinned(tag.to_word());
    }
}

/// What core's object trace reports to the walk that runs it, beside what a
/// [`patina_gc::SlotVisitor`] is shown (a payload's id, a walked structure):
/// a value an object holds, the bytes it holds outside itself, the ids of
/// the scope sets and document entries it names, a VM unit's link table,
/// and an ephemeron with its pair. The verifier implements it
/// (`heap/verify.rs`), and the tests' reference marker; a major traces an
/// object from its layout instead. [`trace_children`] and [`trace_host`]
/// are generic over it.
pub(crate) trait ObjectEdges: patina_gc::SlotVisitor<CoreModel> {
    /// A value the object holds: marked, and traced in turn.
    fn value(&mut self, tv: TaggedValue);

    /// Bytes the object holds outside itself, counted live with it (the
    /// byte account, `heap/account.rs`).
    fn payload(&mut self, bytes: usize);

    /// The index of a scope set the object names, which the sweep keeps
    /// (#788, #789).
    fn scope_set(&mut self, index: usize);

    /// The index of a set of scopes that a syntax object names (#1640).
    fn syntax_set(&mut self, index: usize);

    /// The index of a document entry the object names, which the sweep
    /// keeps (#791).
    fn source(&mut self, index: usize);

    /// A VM unit's link table a code descriptor holds (#836, #943).
    fn link_table(&mut self, links: &Rc<crate::link_table::LinkTable>);

    /// An ephemeron, with its pair, `None` once broken (SRFI 124): its key
    /// and datum are not edges, and the marking decides what to trace.
    fn ephemeron_pair(&mut self, tv: TaggedValue, pair: Option<(TaggedValue, TaggedValue)>);

    /// The object being traced, recorded for a check build's owner check
    /// of the payloads it reports ([`trace_host`]).
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn set_tracing(&mut self, tv: TaggedValue);

    /// The object [`Self::set_tracing`] recorded.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn tracing(&self) -> TaggedValue;
}

/// The payload edge (§14's `host(id)`, #987-#992, #1026): what a heap
/// object holds in Rust, its `Rc`s cloned out of the host payload table
/// under one short access and traced with the table closed, here,
/// inside `drain` and the mark phase's one fixpoint (`PRD/GC_PRD.md`
/// §9.5): so a payload that only an ephemeron's datum reaches, or that
/// alone reaches an ephemeron's key, is traced before the round that
/// resolves the key. Every kind is named: a new one does not compile here
/// until it says how it is traced.
///
/// The read matches whatever kind the entry holds (`clone_out`), with no
/// typed accessor's wrong-kind panic; a check build instead holds the
/// entry's recorded owner to the object being traced, which an entry
/// another object's id named would fail.
pub(crate) fn trace_host<E: ObjectEdges + ?Sized>(edges: &mut E, heap: &Heap, id: HostId) {
    let payloads = heap.handles.payloads();
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    payloads.check_owner(id, edges.tracing());
    trace_payload(edges, payloads.clone_out(id));
}

/// Report what `payload` holds, cloned out of its entry, to `edges`: any
/// visitor, since nothing in a payload needs more of the marking than a
/// root provider does. [`trace_host`]'s, for the walks that trace by
/// `trace_children`, and `CorePayloads::trace`'s, for a major, which hands
/// it the payloads of the owners in the blocks (5c.5, #1055).
pub(crate) fn trace_payload<V: patina_gc::SlotVisitor<CoreModel> + ?Sized>(
    edges: &mut V,
    payload: HostPayload,
) {
    match payload {
        // A capture's continuation (#987, #988), queued.
        HostPayload::Continuation(k) => edges.walks().push_continuation(k),
        // A closure's shape and frame (#990): the shape's derived trace
        // walks its body's literals once however many closures share it
        // (#989), and the frame is queued.
        HostPayload::Closure { shape, env } => {
            shape.trace(edges);
            edges.walks().push_env(env);
        }
        // A specifier's environment (#992), queued.
        HostPayload::Environment(env) => edges.walks().push_env(env),
        // A macro's body and its carried relinks' records (#1026, #837),
        // by its derived trace.
        HostPayload::Macro(payload) => payload.trace(edges),
        // A symbol's name (5c.6, #1055): bytes.
        HostPayload::Name(_) => {}
    }
}

/// Trace the children of `tv`, an object of the heap that `edges` reached:
/// a pair's car and cdr, a vector's elements, a VM closure's descriptor and
/// free variables, and any other's by its arm
/// ([`Heap::trace_block_object`]). An immediate and a string have none.
pub(crate) fn trace_children<E: ObjectEdges + ?Sized>(edges: &mut E, heap: &Heap, tv: TaggedValue) {
    if tv.is_pair() {
        let (car, cdr) = heap.get_pair(tv);
        edges.value(car);
        edges.value(cdr);
    } else if tv.is_vector() {
        for element in heap.vector_elements(tv).iter() {
            edges.value(element);
        }
    } else if tv.is_closure() {
        // Its descriptor, whose trace keeps its code loaded (#943), and its
        // free variables, as many as the descriptor counts. The namespace
        // its code reads is its unit's link table's, which the descriptor
        // holds: the closure holds no environment of its own (#836).
        heap.trace_vm_closure(edges, tv);
    } else if tv.is_object() {
        heap.trace_block_object(edges, tv);
    }
}

// ============================================================================
// Sweep
// ============================================================================

impl Heap {
    /// What the heap settles by a marking's judgment. The objects' memory is
    /// not this method's: the collector's major swept its own spaces. What
    /// this frees is what the heap keeps about objects outside them: a dead
    /// port's `PortTable` entry, except a file port's, which the drain after
    /// the collection takes (`heap/finalize.rs`, #785); every namespace's
    /// placeholder and weak read-through record that nothing marked
    /// (`PlaceholderList`, #836); a dead code descriptor's entry (#942); the
    /// interned symbols that died (5c.6); and every scope set and document
    /// entry that no marked identifier carries (`heap/scope_sets.rs`, #788;
    /// `heap/documents.rs`, #791).
    ///
    /// The whole of it is for a marking no epilogue followed: a teardown's
    /// empty one, and the tests' reference marker's. After a major the
    /// epilogue has run the first part, and [`Self::sweep_after_epilogue`]
    /// runs the rest.
    ///
    /// Resets the allocation counters and the collection-pending flag: its
    /// completion is the "collection happened" boundary. Settles the byte
    /// account (`heap/account.rs`): L becomes the bytes marking found live,
    /// plus the external bytes held now, and the bytes of what died are
    /// added to the bytes reclaimed. The
    /// collection's finish settles L once more, from the external bytes
    /// held after the backend's own work (`Heap::settle_live_bytes`).
    ///
    /// The frame account (#991) is not the sweep's since 5a.3 (Q1 (A) on
    /// #1053): the driver settles it after the sweep, from the frame bytes
    /// marking counted ([`MarkBits::frame_bytes`]), through
    /// [`Heap::settle_frames`], before it drops its copy of the registered
    /// providers.
    ///
    /// Answers the objects that died, of every kind, and the external bytes
    /// it read to set L:
    /// the collection's record takes that figure, not a second reading, so
    /// that the record's `live` less its `external` is what marking found
    /// live whatever gives bytes back once the sweep has read them.
    ///
    /// Crate-private with the rest of the collector (#624).
    pub(crate) fn sweep(&mut self, marks: &mut MarkBits) -> (usize, usize) {
        self.prune_marked_tables(marks);
        let dead_symbols = self.dead_interned(|symbol| self.survives(marks, symbol));
        self.intern_table.get_mut().remove(&dead_symbols);
        self.sweep_after_epilogue(marks)
    }

    /// Whether the object `tv` names survived the marking `marks` came from,
    /// as its judge answers: after a major, the heap's collector
    /// ([`MarkRegion::is_marked`](patina_gc::MarkRegion::is_marked), 5b.5,
    /// #1054). True for an immediate.
    #[inline]
    pub(super) fn survives(&self, marks: &MarkBits, tv: TaggedValue) -> bool {
        if tv.is_immediate() {
            return true;
        }
        match &marks.judge {
            // The collector refuses an object the major found dead where
            // nothing is left to say it was there: a pair or any other
            // whose block emptied and went to the free list, a VM closure
            // once its descriptor, which counts its words, died with it,
            // and any once a check build's sweep has poisoned it. Dead each
            // way: a live object is never refused.
            Judge::Region => self
                .region
                .as_ref()
                .expect("the heap's collector, back after its major")
                .is_marked(tv.to_word())
                .unwrap_or(false),
            #[cfg(test)]
            Judge::Reference(set) => set.contains(&Address::of_word(tv.to_word()).get()),
            Judge::Dead => false,
        }
    }

    /// The start of each object of `kind`, whose headers end in `code`, that
    /// the marking `marks` came from kept.
    fn each_survivor(
        &self,
        marks: &MarkBits,
        kind: patina_gc::layout::KindId,
        #[cfg_attr(not(test), expect(unused_variables, reason = "the reference marker's"))]
        code: u64,
        each: &mut dyn FnMut(patina_gc::Address),
    ) {
        match &marks.judge {
            Judge::Region => self
                .region
                .as_ref()
                .expect("the heap's collector, back after its major")
                .each_marked(kind, each),
            #[cfg(test)]
            Judge::Reference(set) => {
                for &start in set {
                    let start = patina_gc::Address::new(start);
                    let header = self.regions().word_slot(start).load().raw();
                    if header & super::block_objects::HEADER_CODE == code {
                        each(start);
                    }
                }
            }
            Judge::Dead => {}
        }
    }

    /// The passes of [`Self::sweep`] that a major runs in its epilogue
    /// instead, in contract order (`CoreSteps` in `heap/major.rs`, §9.9's
    /// steps 6 and 8): the
    /// dead plain ports, the dead placeholders and the dead code
    /// descriptors' entries, each judged by its object's mark.
    fn prune_marked_tables(&self, marks: &MarkBits) {
        // The dead objects' ports, taken out of the table by their objects'
        // marks (#818), and dropped after the table's
        // access (`HeapTable`'s rule), before the account is settled. None
        // is a file's: those are the `FinalRegistry`'s, which classification
        // queued and took the charges of, and which the drain drops after
        // the collection, so L counts no dead port (#785).
        let dead_ports = self
            .handles
            .ports()
            .take_dead_plain(|object| self.survives(marks, object));
        drop(dead_ports);
        // The namespaces' weak entries (§9.9 step 6, as built; #836): every
        // placeholder, and every host read-through record over one, that no
        // traced link table marked, taken out of its namespace's store.
        // Their counts
        // and charges are given back borrow-free through each store's
        // account, before the account is settled, and their names dropped
        // after the list's access (`HeapTable`'s rule). One access over an
        // empty list until something links.
        let dead_placeholders = self
            .handles
            .placeholders()
            .take_dead(|record| self.survives(marks, record));
        drop(dead_placeholders);
        // The dead VM code descriptors' entries in the code store (#942),
        // taken out by their owners' marks: a descriptor's body address
        // holds while its entry does. Their bodies wait on the store's
        // pending list, which the VM drains after the collection, so that no
        // body drops in the sweep. A descriptor whose body the VM released already owns no
        // entry, and this takes nothing for it.
        let dead = self
            .handles
            .code()
            .take_dead(|object| self.survives(marks, object));
        // Not after a collection that panicked, which dropped the region
        // and unmapped the reservation; teardown then frees what is left.
        if self.region.is_some() {
            Self::forget_dead_descriptors(self.reservation_base, &dead);
        }
    }

    /// The pass over the namespaces that hold definitions weakly (5c.9,
    /// #1055): each drops what `marks` does not keep
    /// (`Environment::release_introduced`), borrow-free but for its own
    /// tables. Once for one marking: a second call finds no watch.
    fn release_introduced(&self, marks: &mut MarkBits) {
        let Some(mut watch) = marks.watch.take() else {
            return;
        };
        self.release_binders(marks, &watch);
        let mut released = Vec::new();
        for namespace in watch.take_homes() {
            namespace.release_introduced(
                &mut |record| self.survives(marks, record),
                &|scope| watch.is_carried(scope),
                &mut released,
            );
        }
        marks.released = released;
    }

    /// Drop each binder of a syntax object's name whose scope nothing live
    /// carries (#1640, `heap/binders.rs`), before the sweep of the sets, which
    /// has to leave those that the other binders' marks are. A check build
    /// asserts that the marking kept what each of them is bound to.
    fn release_binders(&self, marks: &mut MarkBits, watch: &super::walks::ScopeWatch) {
        self.syntax
            .with_mut(|super::SyntaxTables { sets, binders }| {
                let kept = &mut marks.syntax_sets;
                binders.release(
                    |scope| watch.is_carried(scope),
                    |binder_marks| {
                        for (set, _) in sets.newest_first(binder_marks) {
                            if !kept.set(set.index()) {
                                break;
                            }
                        }
                    },
                );
                if GC_CHECK {
                    for (scope, binding) in binders.iter() {
                        assert!(
                            self.survives(marks, binding) || self.is_immortal(binding),
                            "a binder at {scope} lives, and what it is bound to died (#1640)"
                        );
                    }
                }
            });
    }

    /// A check build's second opinion on [`Self::release_introduced`]: no
    /// set the sweep kept holds an introducing scope of a definition that
    /// went, or an identifier, a syntax object or a macro could still name
    /// it. It reads the tables the marking's bits kept, not the walk state that judged.
    fn check_released_scopes(&self, released: &[crate::scope::ScopeId]) {
        if released.is_empty() {
            return;
        }
        let mut carried = self.scope_sets.with(|table| table.scopes());
        (self.syntax).with(|tables| carried.extend(tables.sets.held()));
        for scope in released {
            assert!(
                !carried.contains(scope),
                "a definition introduced at scope {} was dropped, and a live identifier or macro \
                 carries the scope (5c.9, #1055)",
                scope.0
            );
        }
    }

    /// [`Self::sweep`] after a major whose epilogue ran
    /// [`Self::prune_marked_tables`]' passes (`run_major`): the rest, the
    /// provenance tables, the counts and the account.
    pub(crate) fn sweep_after_epilogue(&mut self, marks: &mut MarkBits) -> (usize, usize) {
        // A marking and its sweep are a pair (#991): the bits are of this
        // epoch, and no marking began after the one that made them.
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            assert_eq!(marks.frame_epoch, self.account.frame_epoch);
            assert_eq!(
                marks.marking,
                self.account.markings.get(),
                "a marking began between these mark bits and their sweep"
            );
        }
        // The definitions macros introduced at top level that no marking
        // reached, by a link or by a live holder of their scopes, taken out
        // of their namespaces' tables while the marks are complete (5c.9,
        // #1055; `PRD/GC_PRD.md` §11.6). After the major rather than in its
        // step 6, where the walk state that knows the namespaces and the
        // carried scopes is lent to it: nothing runs or allocates between,
        // and the collector's marks answer until the next major
        // ([`Heap::survives`]). Before the account is settled below. Done
        // already where a collection ran the census between
        // (`collect_accounted`).
        self.release_introduced(marks);
        let live = marks.live_bytes();
        // Provenance is not a root. The scope sets (#788): every set no
        // marked identifier carries is freed, and its id reused.
        self.scope_sets.get_mut().sweep(&marks.scope_sets);
        (self.syntax.get_mut().sets).sweep(&marks.syntax_sets);
        if GC_CHECK {
            self.check_released_scopes(&marks.released);
        }
        // Nor are the document tables (#791): every entry no marked
        // identifier carries is freed, a slot left with none dropped, and
        // the entries kept numbered again, which the live identifiers learn
        // below.
        let renumbering = self.documents.get_mut().sweep(&marks.sources);
        // What died is what was there less what the major kept: the blocks
        // keep no count of what a collection freed. Its bytes are charged at
        // each refill, and what was left of the last ones comes off here;
        // its objects are counted in a check build and the census's alone.
        self.settle_refills();
        let swept = if super::COUNTS_OBJECTS {
            (self.objects_kept + self.allocs_since_gc.get()).saturating_sub(marks.objects)
        } else {
            0
        };
        self.objects_kept = marks.objects;
        let bytes_freed =
            (self.bytes_kept + self.block_bytes_since_gc.get()).saturating_sub(marks.bytes);
        self.bytes_kept = marks.bytes;
        self.block_bytes_since_gc.set(0);
        // The document table compacted (#791): each live identifier takes
        // its entry's new id. A pass over the blocks' marks, only in a sweep
        // that freed an entry below a live one, which a collection that
        // read, expanded or evaluated nothing since the last does not.
        if let Some(renumbering) = renumbering {
            use super::{block_objects as code, layouts};
            self.renumber_sources(&renumbering, |each| {
                self.each_survivor(marks, layouts::Identifier::KIND, code::IDENTIFIER, each);
            });
            self.renumber_syntax_sources(&renumbering, |each| {
                self.each_survivor(marks, layouts::Syntax::KIND, code::SYNTAX, each);
            });
        }
        // A check build's part: every plain port's entry left in the table
        // has a live object, and every file port's whose object died was
        // queued; and every placeholder and weak
        // read-through record left in a store names live pairs, which the
        // pass above ensures by taking out every unmarked one (#836).
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            let ports = self.handles.ports();
            let finalized = ports.check_swept(|owner| self.survives(marks, owner));
            self.assert_finals_queued(&finalized);
            self.handles.placeholders().check_swept(self);
        }
        // The bytes of the code descriptors freed since the last sweep, by
        // step 8 or a release, whose granules the non-moving space's sweep
        // frees (5c.3, #1055): their store's figure.
        let freed_bytes = bytes_freed + self.handles.code().take_swept_bytes();
        let account = &mut self.account;
        account.reclaimed += freed_bytes as u64;
        // The frame account is not settled here: its driver settles it
        // after the collection, from the frame bytes this marking counted
        // (`Heap::settle_frames`; Q1 (A) on #1053), before it drops its
        // copy of the registered providers.
        account.through_last_gc = account
            .through_last_gc
            .saturating_add(account.shared.since_gc.get() as u64);
        account.shared.since_gc.set(0);
        // As `since_gc`. The sweep closes no file port: the
        // dead ones' charges came off at classification, before it, and the
        // drain after the collection closes them (#785). The ones this
        // collection found live count toward no later collection (#607).
        account.shared.start_cycle();
        // Read after the tables are swept: external bytes that their dead
        // entries gave back as they dropped are not live, nor a
        // namespace's charge that classification gave up because queued
        // host payload entries hold every `Rc` of it (ruling 6 (iv) on #782,
        // #992). Those given back after the sweep are still in this figure:
        // a namespace the dead hold but that count does not see (one a dead
        // capture also holds, one only queued closures hold, the parent of a
        // queued closure's frame, one a dead macro's body also holds, #1026;
        // `Heap::queue_dead_finals`), which the drain drops, and on the VM
        // one whose last holder is a dead unit's link table, which code
        // release drops (#836). The collection's finish
        // reads the external bytes again and settles L
        // (`GcController::finish_collection`).
        let external = account.shared.external.get();
        account.live.set(live.saturating_add(external));
        self.allocs_since_gc.set(0);
        self.mutator.collected();
        // The blocks' sweep is the polls' to do from here ([`Heap::sweep_slice`]).
        self.mutator.post_sweep();
        self.gc_collections += 1;
        // The marking that preceded this sweep re-stamped every frame it
        // counted for the next epoch (#991); this starts it, and mirrors it
        // for a frame's growth charge, which has no heap (4f.6b).
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        assert_eq!(
            self.account.shared.frame_epoch.get(),
            self.account.frame_epoch,
            "the frame epoch's mirror"
        );
        self.account.frame_epoch = next_epoch(self.account.frame_epoch);
        self.account
            .shared
            .frame_epoch
            .set(self.account.frame_epoch);
        self.gc_last_swept = swept;
        (swept, external)
    }

    /// Forget everything the heap holds, as a sweep that found nothing live
    /// would: what the owner of a heap, a VM backend or a tree-walker
    /// evaluator, does to it when it is dropped (#604).
    ///
    /// The heap's host payloads hold environments, and the environments hold
    /// the heap, so a heap whose interpreter was dropped stayed alive with
    /// all it held, and a file port still reachable from a global never
    /// dropped, so nothing wrote out what it had buffered. Here every
    /// payload is queued for the drain and every table emptied, so the
    /// environments let go of the heap. What they charged is given back with
    /// no heap borrow, as in any sweep. The interpreter's current ports go
    /// back to its standard ones first (#618), so a file port left current
    /// is let go of too, and written out with the rest.
    ///
    /// The objects are not freed: their words hold no `Rc`, so no cycle runs
    /// through them, and their granules go with the reservation when the
    /// heap drops (5b.5, #1054). The placeholder pass takes every record as
    /// dead ([`Judge::Dead`]), so a namespace that outlives the heap keeps
    /// none.
    ///
    /// What is left is a heap whose tables are empty, the interned symbols
    /// and core forms forgotten with them, since nothing marks them again.
    /// Values do not outlive their interpreter. The
    /// hosts' handles go with their table (#605): one kept past it holds a
    /// dead reference, which the heap refuses to read. The heap's
    /// `PortTable`, `FinalRegistry` and `HostPayloadTable` do not: the new
    /// handle table takes them over (#785, #987). Nor does its
    /// `PlaceholderList` (#836), so the pass over it, which finds nothing
    /// marked here, empties the placeholder store of every namespace that
    /// outlives the heap. A second teardown frees nothing.
    /// It is not a collection, and leaves the count of them as it was; the
    /// record of one no backend had finished is closed first.
    ///
    /// The half of [`super::teardown`] that holds the heap: every entry of
    /// the `FinalRegistry` is queued first, so that none names a slot this
    /// frees, and the file ports it names are written out and closed by the
    /// drain that follows, once the borrow is released (F5, #785). So the
    /// sweep drops every port but a file's, whose entry the drain takes.
    /// Crate-private, so that no owner skips the drain. Its marks are empty,
    /// so the frame account's settlement reclaims all of it (#991), and the
    /// epoch advances, so that a surviving frame's stamp reads as out of the
    /// account.
    pub(crate) fn teardown(&mut self) {
        self.queue_every_final();
        self.instance.reset_current_ports();
        self.intern_table.get_mut().clear();
        self.core_syntax_table.get_mut().clear();
        // No marking comes before the sweep below, to say which binders go.
        (self.syntax.get_mut().binders).release(|_| false, |_| {});
        self.default_prompt_tag.set(None);
        self.handles = self.handles.after_teardown();
        // A collection no backend finished is counted now, as the next
        // collection's record would count it: this sweep sets L with no
        // record of its own and leaves the count as it was, so a finish
        // after it would otherwise settle L from that record
        // (`Heap::settle_live_bytes`).
        self.close_unfinished_record();
        let collections = self.gc_collections;
        let mut marks = MarkBits::for_heap(self);
        self.sweep(&mut marks);
        // A teardown's: the recount checks nothing and rolls its ledger
        // over.
        self.settle_frames(marks.frame_bytes, true);
        self.gc_collections = collections;
    }

    /// Settle the frame account (#991) against `counted`, the frame bytes
    /// the marking before the sweep just run counted
    /// ([`MarkBits::frame_bytes`]): what the account held at the last
    /// collection and has charged since, captures and growth, against what
    /// this marking found. The excess is the frames only dead payloads
    /// reached, or no payload, which the account lets go as external bytes
    /// are given back, outside `reclaimed` (5c.11, #1055). A shortfall is unreachable in a
    /// correct run since 4f.6b charges a charged frame's growth at the
    /// define, and a check build asserts so, with the per-frame recount
    /// (`SharedCounts::check_frame_settlement`). Release keeps the branch
    /// for the one documented exemption, a stale stamp that aliases the
    /// epoch after a whole wrap (`Environment::count_at_mark`): it books the
    /// shortfall as allocated before this collection — in
    /// `through_last_gc`, not `since_gc`, since the next interval is set
    /// from L, which holds it already — so allocated = reclaimed + L + the
    /// external bytes given back, exactly.
    ///
    /// The driver's step, once after each sweep (Q1 (A) on #1053, the
    /// owner's ruling of 2026-12-10): `drive_collection` runs it after the
    /// collector returns and before it drops its copy of the registered
    /// providers, so a provider dropped with that copy is out of this
    /// settlement, as it was when the sweep settled; and the heap's
    /// teardown, after its sweep, with `teardown`, which a check build's
    /// recount takes to check nothing and roll its ledger over. Nothing
    /// runs between the sweep and this but the collector's own bookkeeping,
    /// which drops nothing and reads none of the account's frame words, so
    /// the account comes out as the sweep left it when it settled there.
    /// The sweep has started the next epoch, the one the marking stamped
    /// each counted frame for, which the recount books them in.
    pub(crate) fn settle_frames(&mut self, counted: usize, teardown: bool) {
        let account = &mut self.account;
        let grown = account.shared.frames_grown.replace(0);
        let before = account.frames_held + account.frames_charged.get() + grown;
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        account
            .shared
            .check_frame_settlement(before, counted, account.frame_epoch, teardown);
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        let _ = teardown;
        account.through_last_gc = account
            .through_last_gc
            .saturating_add(counted.saturating_sub(before) as u64);
        #[cfg(test)]
        {
            account.frames_released += before.saturating_sub(counted) as u64;
        }
        account.frames_held = counted;
        account.frames_charged.set(0);
    }
}

// ============================================================================
// Majors, paced
// ============================================================================

/// The floor of the adaptive interval, in bytes of allocation: GC_PRD §15's
/// 8 MiB, which keeps a small program's collections few while bounding its
/// garbage at a few times the size of its live data.
pub const DEFAULT_MIN_BYTES: usize = 8 << 20;

/// The majors of one heap's collector, paced: the adaptive trigger, and the
/// running counts of what they did. Collect on a `(gc)` request, or once the
/// bytes allocated since the last collection reach `max(8 MiB, 2·L)`, L being
/// the bytes the last one found live but for compiled code, half of which is
/// the least it waits for (GC_PRD §15; `heap/account.rs`;
/// [`MajorGc::target`]): the peak heap then stays near three times what is
/// live, and near four while the program only grows ([`Boost`]).
///
/// Crate-private, with every other way to run a collection (#624): one
/// outside [`GcController::safe_point`] and [`GcController::collect_at_call`]
/// skips the deferral rule, which is what makes a collection sound.
pub(crate) struct MajorGc {
    min_bytes: usize,
    live_bytes_after_last: usize,
    /// The part of it that is compiled code (`Heap::code_bytes`).
    code_bytes_after_last: usize,
    /// Whether the target is raised ([`Boost`]).
    boost: Boost,
    stats: GcStats,
}

/// The boost of a target that collections are not paying for (`PRD/GC_PRD.md`
/// §15 and §17.1; 5e.4, #1057). Two paced majors in a row that each free
/// under 1% of what the heap held raise the target by half, since the
/// program is growing and the next major would find as little; the first
/// major that frees over 10% ends it, and the target is 2·L again. The
/// target is raised once, not again at each further pair, so it stays under
/// 3·L whatever the program does.
///
/// Only a major the byte trigger brought counts toward the pair or breaks
/// it: a `(gc)` right after a collection frees nothing, and says nothing of
/// how the target paces. Any major may end the boost.
#[derive(Debug, Default)]
struct Boost {
    now: BoostState,
    /// The state before the last major, which its finish judges again from
    /// when it settles L (`MajorGc::settle`).
    before: BoostState,
    /// The bytes the heap held as the last major began, and whether the
    /// byte trigger brought it.
    held: usize,
    paced: bool,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct BoostState {
    /// The last paced major freed under 1%.
    poor: bool,
    on: bool,
}

impl Boost {
    /// Set the state from the last major's L, `live`.
    fn judge(&mut self, live: usize) {
        let freed = self.held.saturating_sub(live);
        self.now = self.before;
        if freed > self.held / 10 {
            self.now = BoostState::default();
        } else if self.paced {
            let poor = freed < self.held / 100;
            self.now.on |= poor && self.before.poor;
            self.now.poor = poor;
        }
    }
}

impl MajorGc {
    pub fn new() -> Self {
        Self::with_min_bytes(DEFAULT_MIN_BYTES)
    }

    /// A custom byte floor. Note this is only a *floor*: the adaptive `2·L`
    /// term still applies, so a small value does not by itself produce
    /// stress-test behavior — that is [`GcMode::Stress`], which counts
    /// allocations and bypasses the adaptive term entirely.
    pub fn with_min_bytes(min_bytes: usize) -> Self {
        Self {
            min_bytes,
            live_bytes_after_last: 0,
            code_bytes_after_last: 0,
            boost: Boost::default(),
            stats: GcStats::default(),
        }
    }

    /// The adaptive trigger: bytes of allocation since the last collection at
    /// which the next one fires, half as many again while the boost is on
    /// ([`Boost`]). Installed into the heap via
    /// `GcController::current_threshold` so a refill can raise the
    /// pending flag without consulting policy.
    pub fn auto_threshold(&self) -> usize {
        let target = self.target();
        if self.boost.now.on {
            target.saturating_add(target / 2)
        } else {
            target
        }
    }

    /// [`Self::auto_threshold`] without the boost: 2·L, L without compiled
    /// code. A VM body holds no heap value, so a major's cost does not follow
    /// it, and room for twice as much garbage as there is code would buy
    /// little: with it a load of 25 libraries peaked a quarter higher on the
    /// VM, and half as high again on the tree-walker (#1354).
    ///
    /// But no sooner than after half as much as there is code. Code counts
    /// toward the trigger, so a program that keeps what it compiles would
    /// have a major for every 8 MiB of it, and the tree-walker's majors do
    /// walk a lambda, for its literals: 65 of them, where 4 did, in keeping
    /// 1 GiB.
    fn target(&self) -> usize {
        let code = self.code_bytes_after_last;
        let rest = self.live_bytes_after_last.saturating_sub(code);
        self.min_bytes.max(rest.saturating_mul(2)).max(code / 2)
    }

    /// Judge what the collection just run freed of the `held` bytes there
    /// were: L as it stood, and what was charged since. `paced`: the byte
    /// trigger brought it.
    ///
    /// Out of line, as [`Self::settle`] is: inlined, the two moved code that
    /// no collection runs, and the tree-walker ran 0.09% more instructions
    /// (2026-12-24).
    #[inline(never)]
    fn judge_yield(&mut self, held: usize, paced: bool) {
        self.boost.before = self.boost.now;
        self.boost.held = held;
        self.boost.paced = paced;
        self.boost.judge(self.live_bytes_after_last);
    }

    /// Take the L the backend's finish settled, and judge the collection
    /// again by it.
    #[inline(never)]
    fn settle(&mut self, live: usize, code: usize) {
        self.live_bytes_after_last = live;
        self.code_bytes_after_last = code;
        self.boost.judge(live);
    }
}

impl MajorGc {
    /// Run a full collection from `providers`, every root of it: the ones
    /// the machine lends, then the copy of the registered ones its driver
    /// took (`drive_collection`). The caller must be at a safe point: every
    /// live value reachable from `providers`, and no outstanding heap
    /// borrow other than the one behind `heap`.
    ///
    /// Answers the collection's stats, the external bytes its sweep read as
    /// it set L (`Heap::sweep`), for the collection's record, and the frame
    /// bytes its marking counted, which the driver settles the frame
    /// account from (`Heap::settle_frames`, Q1 (A) on #1053). Read there and
    /// handed up, not read again by the caller: the driver's copy of the
    /// registered providers drops after the settlement, and one of them can
    /// be a holder's last owner.
    fn collect_accounted(
        &mut self,
        heap: &mut Heap,
        providers: &[&dyn RootProvider<CoreModel>],
    ) -> Collected {
        // A major of `MarkRegion<CoreModel>`, its epilogue in contract
        // order, core's classification and table passes in it.
        let begun = Instant::now();
        let mut region = heap.take_region();
        let mut marks = super::major::run_major(&mut region, heap, providers);
        let major = region.stats();
        let complete = region.last_mark().is_complete();
        heap.gc_last_ephemeron_checks = region.last_mark().counts.ephemerons_scanned;
        heap.put_region(region);
        let mut phases = major.last_phases;
        // What `run_major` did around the major (the registry's
        // loan, the port charges, the breaks) is the sweep's, as core's
        // classification was.
        let around = begun.elapsed().saturating_sub(phases.total());

        // The sweep's first pass, run before the census, whose walk of a
        // namespace reports what its tables hold as ordinary edges and must
        // find no definition there that the major let go (5c.9, #1055).
        let sweep = Instant::now();
        heap.release_introduced(&mut marks);
        let released = sweep.elapsed();
        // Between marking and sweeping, outside the pause's phases: the
        // census's own time is its log's `scan_us`.
        #[cfg(feature = "gc-census")]
        heap.census_collection(&marks);
        let sweep = Instant::now();
        let (swept, external) = heap.sweep_after_epilogue(&mut marks);
        phases.sweep += around + released + sweep.elapsed();

        self.live_bytes_after_last = heap.live_bytes();
        self.code_bytes_after_last = heap.code_bytes();
        self.stats.collections += 1;
        self.stats.last_marked = marks.objects;
        self.stats.last_swept = swept;
        self.stats.last_pause_micros = phases.total().as_micros();
        self.stats.last_phases = phases;
        self.stats.last_work = major.last_work;
        // The major's judgment (§14's completeness obligation): every
        // collection marks the whole heap, so a major that reads incomplete
        // is a defect the lanes see.
        self.stats.complete = complete;
        Collected {
            stats: self.stats,
            external,
            frame_bytes: marks.frame_bytes,
        }
    }

    /// One collection as the driver runs it (`drive_collection`), its stats
    /// alone: for the tests that drive a collection with no controller, and
    /// so with no record to keep the sweep's reading.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn collect(
        &mut self,
        heap: &mut Heap,
        roots: &[&dyn RootProvider<CoreModel>],
    ) -> GcStats {
        drive_collection(self, heap, roots, GcVerify::OFF).0
    }
}

/// Run one full collection of `heap` from `roots` alone, outside every safe
/// point and every deferral rule.
///
/// **Not an API.** It exists for unit tests in other crates that drive the
/// collector against hand-built state and assert on what it freed —
/// `patina-vm`'s continuation object tests, and the sentinel tests of
/// each crate's root providers (#623). A backend or a host collects through
/// [`GcController::safe_point`], which is what keeps a collection from
/// running while a Rust frame holds values no root provider sees.
///
/// Compiled only with the `test-support` feature, which patina-vm,
/// patina-tree-walker and patina-runtime enable for their tests alone (a
/// dev-dependency feature, which resolver 2 keeps out of every normal
/// build): a build that ships has no way to collect outside `safe_point`.
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub fn collect_for_tests(
    heap: &super::HeapCell,
    roots: &[&dyn RootProvider<CoreModel>],
) -> GcStats {
    // SAFETY: no context lives, which a check build asserts, and a test
    // that hands over the cell holds no other reach into it.
    let mut heap = unsafe { heap.exclusive() };
    MajorGc::new().collect(&mut heap, roots)
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::binding_record::{BindingCell, Record};
    use crate::cont_value::ContEnv;
    use crate::continuation::CpsContinuation;
    use crate::cps_expr::{CpsExpr, CpsExprKind, CpsParam, LambdaShape};
    use crate::environment::Environment;
    use crate::heap::HANDLE_BYTES;
    use crate::heap::idle::Backoff;
    use crate::heap::vector_bytes;
    use crate::heap::walks;
    use crate::placeholder_store::{PlaceholderHandle, PlaceholderStore, StoreKind};
    use crate::procedure::Procedure;
    use std::cell::RefCell;
    use std::mem::size_of;

    /// The record no backend has finished yet, copied out.
    fn unfinished(heap: &Heap) -> Option<crate::heap::telemetry::CollectionRecord> {
        heap.telemetry
            .with(|telemetry| telemetry.unfinished.clone())
    }

    /// `PATINA_GC=null` arms no threshold, so its polls stay on the fast
    /// path: the safe point's drop of a posted collection is what makes it
    /// collect nothing, and the patina-repl `null_never_collects_not_even_at_gc`
    /// test holds that, but a threshold armed under it would only be paid
    /// for, at every poll past it, which no count shows.
    #[test]
    fn null_arms_no_threshold() {
        let controller = GcController::new(GcMode::Null);
        assert_eq!(controller.current_threshold(), GcThreshold::NEVER);
        assert_eq!(GcMode::Null.to_string(), "PATINA_GC=null");
    }

    /// Synthetic root provider for tests.
    #[derive(Default)]
    struct TestRoots {
        values: Vec<TaggedValue>,
        envs: Vec<Rc<Environment>>,
    }

    // SAFETY: test-only. It reports every value it holds, pinned, and each
    // environment through core's walk, and keeps nothing of the visitor.
    unsafe impl RootProvider<CoreModel> for TestRoots {
        fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
            for &value in &self.values {
                visitor.pinned(value.to_word());
            }
            for env in &self.envs {
                walks::env(visitor, env);
            }
        }
    }

    /// A descriptor of no constants whose closures hold `nfree` free
    /// variables (5c.4, #1055).
    fn h_code(heap: &mut Heap, nfree: u16) -> TaggedValue {
        heap.alloc_vm_code(
            Box::new(()),
            0,
            Box::new([]),
            1,
            crate::link_table::LinkTable::empty(),
            nfree,
        )
    }

    fn collect(heap: &mut Heap, roots: &TestRoots) -> GcStats {
        MajorGc::new().collect(heap, &[roots])
    }

    #[test]
    fn unreachable_pair_swept_reachable_survives() {
        let mut heap = Heap::new();
        let live = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::fixnum(2));
        let dead = heap.alloc_pair(TaggedValue::fixnum(3), TaggedValue::fixnum(4));

        let roots = TestRoots {
            values: vec![live],
            ..Default::default()
        };
        let stats = collect(&mut heap, &roots);

        assert_eq!(stats.last_marked, 1);
        assert_eq!(stats.last_swept, 1);
        assert!(heap.was_swept(dead) && !heap.was_swept(live));
        assert_eq!(heap.car(live), TaggedValue::fixnum(1));
        assert_eq!(heap.cdr(live), TaggedValue::fixnum(2));
        // `live-objects` is the marking's count of every kind (5a.0.8b).
        assert_eq!(heap.gc_live_objects(), stats.last_marked);
        assert_eq!(heap.stats().gc_live_objects, 1);
        // A freed granule's reuse, which waits out a check build's
        // quarantine first, is #621's reuse controls' since 5b.5 (#1054):
        // `heap::check`'s `reused_pair`.
    }

    /// Every collection marks the whole heap, so its stats
    /// say it was complete (`PRD/GC_PRD.md` §14; 5a.3, #1053); none was
    /// before the first.
    #[test]
    fn a_collection_is_complete() {
        let mut heap = Heap::new();
        let mut collector = MajorGc::new();
        assert!(!collector.stats.complete);
        let roots = TestRoots::default();
        let stats = collector.collect(&mut heap, &[&roots]);
        assert!(stats.complete);
        assert_eq!(stats.collections, 1);
    }

    /// The marker takes an ephemeron reported through the contract
    /// (`SlotVisitor::ephemeron`) as two strong edges (decision 5 on
    /// #1053): a provider that reports one of no object keeps its key and
    /// its datum, where an ephemeron of the heap is broken once nothing else
    /// reaches its key. Retaining is the
    /// leak direction; a panic mid-marking would leave frames re-stamped.
    #[test]
    fn the_marker_keeps_a_reported_ephemerons_key_and_datum() {
        struct Reporting {
            key: Cell<TaggedValue>,
            datum: Cell<TaggedValue>,
        }
        // SAFETY: test-only. It reports the two values it holds, as an
        // ephemeron's key and datum, and keeps nothing of the visitor.
        unsafe impl RootProvider<CoreModel> for Reporting {
            fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
                // Slots over copies of the cells' words: no `Trace` of core
                // reports an ephemeron. So this checks what the marker
                // keeps, not where the slots live.
                let mut key = self.key.get().to_word();
                let mut datum = self.datum.get().to_word();
                visitor.ephemeron(
                    Address::new(0x10),
                    HeapSlot::from_mut(&mut key),
                    HeapSlot::from_mut(&mut datum),
                );
            }
        }
        let mut heap = Heap::new();
        let key = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let datum = heap.alloc_vector(vec![TaggedValue::fixnum(2)]);
        let dead = heap.alloc_pair(TaggedValue::fixnum(3), TaggedValue::NULL);
        let roots = Reporting {
            key: Cell::new(key),
            datum: Cell::new(datum),
        };
        MajorGc::new().collect(&mut heap, &[&roots]);
        assert_eq!(heap.car(key), TaggedValue::fixnum(1), "the key survives");
        assert_eq!(
            heap.vector_ref(datum, 0),
            TaggedValue::fixnum(2),
            "and the datum"
        );
        assert!(heap.was_swept(dead), "and the collection ran");
        assert!(!heap.was_swept(key));
        assert!(!heap.was_swept(datum));
    }

    /// An ephemeron whose key only it reaches is broken by the collection,
    /// through `&mut Heap` after the fixpoint (4g.1, #1019): its pair reads
    /// `None`, and the key and the datum are swept, so the broken pair holds
    /// no word of a freed slot. One whose key is rooted keeps both. The
    /// third pair's key is reached only through the second's datum, a pair
    /// traced only once the second is retained, so the third waits on its
    /// key until then, and the break must wait for the whole marking.
    #[test]
    fn a_dead_keys_ephemeron_is_broken_and_its_key_and_datum_swept() {
        let mut heap = Heap::new();
        let dead_key = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let dead_datum = heap.alloc_vector(vec![TaggedValue::fixnum(2)]);
        let broken = heap.alloc_ephemeron(dead_key, dead_datum);
        let live_key = heap.alloc_pair(TaggedValue::fixnum(3), TaggedValue::NULL);
        let chained_key = heap.alloc_pair(TaggedValue::fixnum(4), TaggedValue::NULL);
        let holder = heap.alloc_pair(chained_key, TaggedValue::NULL);
        let kept = heap.alloc_ephemeron(live_key, holder);
        let chained_datum = heap.alloc_vector(vec![TaggedValue::fixnum(5)]);
        let chained = heap.alloc_ephemeron(chained_key, chained_datum);

        let roots = TestRoots {
            values: vec![broken, chained, kept, live_key],
            ..Default::default()
        };
        collect(&mut heap, &roots);

        assert_eq!(heap.ephemeron_state(broken), Some(None), "broken");
        assert!(heap.was_swept(dead_key), "the dead key is swept");
        assert!(heap.was_swept(dead_datum), "the dead key's datum is swept");
        assert_eq!(heap.ephemeron_state(kept), Some(Some((live_key, holder))));
        assert_eq!(
            heap.ephemeron_state(chained),
            Some(Some((chained_key, chained_datum))),
            "retained once the datum before it marked its key"
        );
        assert_eq!(heap.vector_ref(chained_datum, 0), TaggedValue::fixnum(5));
    }

    /// The heap's default prompt tag is a root (#957): a collection with no
    /// roots keeps it, and the next use answers the same tag, which an abort
    /// to the first must find.
    #[test]
    fn the_default_prompt_tag_survives_a_collection_with_no_roots() {
        let mut heap = Heap::new();
        let tag = heap.default_prompt_tag();
        // A garbage tag beside it, which goes.
        let other = heap.alloc_prompt_tag("other");
        collect(&mut heap, &TestRoots::default());
        assert!(heap.is_prompt_tag(tag), "the default tag is kept");
        let (_, name) = heap.prompt_tag_parts(tag).expect("a prompt tag");
        assert_eq!(
            heap.get_symbol_name(name),
            Some("default"),
            "and its name, which no table holds"
        );
        assert!(
            heap.prompt_tag_text(tag)
                .is_some_and(|text| text.starts_with("#<prompt-tag:default/"))
        );
        assert_eq!(heap.default_prompt_tag(), tag, "and is the same tag");
        super::super::sentinels::assert_freed(&heap, other, "an unrooted tag");
    }

    /// A provider registered with the heap is traced by every collection,
    /// beside the roots the machine lends it, until its token drops (#682).
    #[test]
    fn a_registered_root_is_traced_until_its_token_drops() {
        struct Holding(TaggedValue);
        // SAFETY: test-only. It reports the value it holds, pinned, and keeps
        // nothing of the visitor.
        unsafe impl RootProvider<CoreModel> for Holding {
            fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
                visitor.pinned(self.0.to_word());
            }
        }
        let mut heap = Heap::new();
        let held = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let token = heap.root_set().register(Box::new(Holding(held)));

        let stats = collect(&mut heap, &TestRoots::default());
        assert_eq!(stats.last_marked, 1);
        assert!(!heap.was_swept(held));
        assert_eq!(heap.car(held), TaggedValue::fixnum(1));

        drop(token);
        let stats = collect(&mut heap, &TestRoots::default());
        assert_eq!(stats.last_swept, 1);
        assert!(heap.was_swept(held));
    }

    #[test]
    fn wind_records_keep_their_thunks_and_handlers_alive() {
        use crate::handler_chain::HandlerChain;
        use crate::{DynamicWindRecord, Trace};

        struct Winds(Vec<DynamicWindRecord>);
        // SAFETY: test-only. It reports through the records' derived trace,
        // which reports every value they hold, and keeps nothing of the
        // visitor.
        unsafe impl RootProvider<CoreModel> for Winds {
            fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
                self.0.trace(visitor);
            }
        }

        let mut heap = Heap::new();
        let mut winds = Winds(Vec::new());
        for _ in 0..2 {
            let before = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
            let after = heap.alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);
            let handlers = (3..5).fold(HandlerChain::EMPTY, |chain, n| {
                let handler = heap.alloc_pair(TaggedValue::fixnum(n), TaggedValue::NULL);
                chain.install(&heap, handler)
            });
            winds
                .0
                .push(DynamicWindRecord::new(before, after, handlers, 0));
        }
        let dead = heap.alloc_pair(TaggedValue::fixnum(5), TaggedValue::NULL);
        // Each record's thunks, two handlers and their links.
        let stats = MajorGc::new().collect(&mut heap, &[&winds]);
        assert_eq!(stats.last_marked, 12);
        assert_eq!(stats.last_swept, 1);
        assert!(heap.was_swept(dead));

        // Removing the records must release the same objects.
        winds.0.clear();
        let stats = MajorGc::new().collect(&mut heap, &[&winds]);
        assert_eq!(stats.last_swept, 12);
    }

    #[test]
    fn nested_structures_traced_transitively() {
        let mut heap = Heap::new();
        let s = heap.alloc_string("live".to_string());
        let inner = heap.alloc_pair(s, TaggedValue::NULL);
        let vec = heap.alloc_vector(vec![inner, TaggedValue::fixnum(7)]);
        let dead_string = heap.alloc_string("dead".to_string());

        let roots = TestRoots {
            values: vec![vec],
            ..Default::default()
        };
        let stats = collect(&mut heap, &roots);

        assert_eq!(stats.last_marked, 3, "the vector, the pair and the string");
        assert_eq!(stats.last_swept, 1);
        assert!(heap.was_swept(dead_string));
        assert_eq!(heap.get_string_as_utf8(s), "live");
    }

    #[test]
    fn unreachable_cycle_reclaimed_reachable_cycle_survives() {
        let mut heap = Heap::new();

        let dead = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        heap.set_cdr(dead, dead);

        let live = heap.alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);
        heap.set_cdr(live, live);

        let roots = TestRoots {
            values: vec![live],
            ..Default::default()
        };
        let stats = collect(&mut heap, &roots);

        assert_eq!(stats.last_swept, 1);
        assert!(heap.was_swept(dead));
        assert_eq!(heap.cdr(live), live);
    }

    /// A dead specifier's environment is a host payload (#992): the sweep
    /// frees the specifier's slot and leaves the payload's `Rc`, which the
    /// drain drops (D4), breaking the cycle the environment makes with the
    /// heap.
    #[test]
    fn a_dead_specifiers_environment_is_dropped_by_the_drain_breaking_the_cycle() {
        let shared = crate::heap::new_shared_heap();
        let env = Rc::new(Environment::with_heap(&shared));

        // heap → env edge (owning Rc inside the heap slot)…
        let spec = shared
            .borrow_mut()
            .alloc_environment_specifier(env.clone(), false);
        // …and env → heap edge (bare index in the binding map): a full cycle.
        env.define(&shared, "self".to_string(), spec);
        assert_eq!(Rc::strong_count(&env), 2);

        {
            let mut heap = shared.borrow_mut();
            let stats = collect(&mut heap, &TestRoots::default());
            // The specifier, and the binding's record and cell.
            assert_eq!(stats.last_swept, 3);
        }
        // The sweep freed the slot, and left the payload to the drain.
        assert_eq!(Rc::strong_count(&env), 2, "dropped in the sweep");
        shared.borrow_mut().finalize_queued();
        // The drain dropped its Rc<Environment>: the cycle is broken even
        // though environments are not GC-managed.
        assert_eq!(Rc::strong_count(&env), 1);
    }

    #[test]
    fn env_bindings_are_roots() {
        let shared = crate::heap::new_shared_heap();
        let env = Rc::new(Environment::with_heap(&shared));

        let live = shared
            .borrow_mut()
            .alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        env.define(&shared, "live".to_string(), live);
        let dead = shared
            .borrow_mut()
            .alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);

        let roots = TestRoots {
            envs: vec![env.clone()],
            ..Default::default()
        };
        let mut heap = shared.borrow_mut();
        let stats = collect(&mut heap, &roots);

        // The value, and the binding's record and cell (#834).
        assert_eq!(stats.last_marked, 3);
        assert_eq!(stats.last_swept, 1);
        assert!(heap.was_swept(dead));
        assert_eq!(heap.car(live), TaggedValue::fixnum(1));
    }

    #[test]
    fn parent_env_chain_is_traced() {
        let shared = crate::heap::new_shared_heap();
        let parent = Rc::new(Environment::with_heap(&shared));
        let live = shared
            .borrow_mut()
            .alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        parent.define(&shared, "live".to_string(), live);
        let child = Rc::new(Environment::child_frame(parent));

        let roots = TestRoots {
            envs: vec![child],
            ..Default::default()
        };
        let mut heap = shared.borrow_mut();
        collect(&mut heap, &roots);

        assert!(!heap.was_swept(live));
        assert_eq!(heap.car(live), TaggedValue::fixnum(1));
    }

    /// An interned symbol lives while something holds it, and no longer
    /// (5c.6, #1055): its table is weak.
    #[test]
    fn an_interned_symbol_lives_while_it_is_held() {
        let mut heap = Heap::new();
        let kept = heap.intern_symbol("kept-alive");
        let dropped = heap.intern_symbol("dropped");
        let roots = TestRoots {
            values: vec![kept],
            ..Default::default()
        };

        let stats = collect(&mut heap, &roots);

        assert_eq!(stats.last_swept, 1);
        assert_eq!(heap.stats().symbols, 1);
        assert_eq!(heap.get_symbol_name(kept), Some("kept-alive"));
        assert_eq!(heap.intern_symbol("kept-alive"), kept);
        super::super::sentinels::assert_freed(&heap, dropped, "the symbol nothing holds");
    }

    #[test]
    fn mutable_cell_and_values_are_traced() {
        let mut heap = Heap::new();
        let boxed = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let cell = heap.alloc_mutable_cell(boxed);
        let grouped = heap.alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);
        let values = heap.alloc_values(vec![grouped]);

        let roots = TestRoots {
            values: vec![cell, values],
            ..Default::default()
        };
        let stats = collect(&mut heap, &roots);

        assert_eq!(stats.last_swept, 0);
        assert_eq!(heap.car(boxed), TaggedValue::fixnum(1));
        assert_eq!(heap.car(grouped), TaggedValue::fixnum(2));
    }

    #[test]
    fn procedure_body_literals_are_traced() {
        let shared = crate::heap::new_shared_heap();
        let literal = shared
            .borrow_mut()
            .alloc_pair(TaggedValue::fixnum(42), TaggedValue::NULL);

        let env = Rc::new(Environment::with_heap(&shared));
        let shape = Rc::new(LambdaShape {
            params: vec![],
            variadic: None,
            cont_param: Rc::from("k"),
            body: CpsExpr::rc(CpsExprKind::Literal(literal)),
            binding_scopes: Rc::new(crate::ScopeSet::new()),
            charge: Default::default(),
        });
        let proc_tv = shared.borrow_mut().alloc_closure(shape, env);

        let roots = TestRoots {
            values: vec![proc_tv],
            ..Default::default()
        };
        let mut heap = shared.borrow_mut();
        let stats = collect(&mut heap, &roots);

        assert_eq!(stats.last_swept, 0);
        assert_eq!(heap.car(literal), TaggedValue::fixnum(42));
    }

    #[test]
    fn already_free_slots_are_not_double_freed() {
        let mut heap = Heap::new();
        let first = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let second = heap.alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);

        let stats = collect(&mut heap, &TestRoots::default());
        assert_eq!(stats.last_swept, 2);
        assert!(heap.was_swept(first) && heap.was_swept(second));

        let stats = collect(&mut heap, &TestRoots::default());
        assert_eq!(stats.last_swept, 0);
        assert!(heap.was_swept(first) && heap.was_swept(second));
    }

    #[test]
    fn committed_bytes_plateau_under_alloc_and_drop() {
        let mut heap = Heap::new();
        let mut collector = MajorGc::new();
        let roots = TestRoots::default();

        let mut first = None;
        for _ in 0..10 {
            for i in 0..100 {
                heap.alloc_pair(TaggedValue::fixnum(i), TaggedValue::NULL);
            }
            collector.collect(&mut heap, &[&roots]);
            first.get_or_insert(heap.committed_bytes());
        }
        // Every round's garbage is reclaimed, so the heap commits no more
        // after ten rounds than after one: a round's 1,600 B are well inside
        // one block (5b.4, #1054).
        assert_eq!(Some(heap.committed_bytes()), first);
    }

    /// A large object's run is in `committed_bytes`, by the size the test
    /// gives it and not by the formula read back: the blocks its pages came
    /// from, which stay the heap's when it dies (5e.1, #1057).
    #[test]
    fn committed_bytes_hold_a_large_objects_run() {
        const BLOCK: usize = patina_gc::space::blocks::BLOCK;
        let mut heap = Heap::new();
        let before = heap.committed_bytes();
        // Three blocks and a word: a fourth block, most of it cached pages.
        let large = heap.alloc_vector_fill(3 * BLOCK / 8, TaggedValue::NULL);
        assert_eq!(heap.committed_bytes(), before + 4 * BLOCK);
        let mut roots = TestRoots::default();
        roots.values.push(large);
        MajorGc::new().collect(&mut heap, &[&roots]);
        assert_eq!(heap.committed_bytes(), before + 4 * BLOCK);
        MajorGc::new().collect(&mut heap, &[&TestRoots::default()]);
        assert_eq!(heap.committed_bytes(), before + 4 * BLOCK);
    }

    /// The counter and the threshold, driven by empty vectors: the counter
    /// reads the bytes allocated, to the byte, though a refill charges its
    /// hole whole (5e.4, #1057).
    #[test]
    fn byte_counter_and_adaptive_threshold() {
        let mut heap = Heap::new();
        let mut collector = MajorGc::with_min_bytes(10 * vector_bytes(0));
        assert_eq!(collector.auto_threshold(), 10 * vector_bytes(0));

        for _ in 0..9 {
            heap.alloc_vector_fill(0, TaggedValue::NULL);
        }
        assert_eq!(heap.allocs_since_gc(), 9);
        assert_eq!(heap.bytes_since_gc(), 9 * vector_bytes(0));
        assert!(heap.bytes_since_gc() < collector.auto_threshold());

        heap.alloc_vector_fill(0, TaggedValue::NULL);
        assert!(heap.bytes_since_gc() >= collector.auto_threshold());

        collector.collect(&mut heap, &[&TestRoots::default()]);
        assert_eq!(heap.allocs_since_gc(), 0);
        assert_eq!(heap.bytes_since_gc(), 0);
        // Nothing survived (no roots), so the adaptive term stays at the
        // floor.
        assert_eq!(heap.live_bytes(), 0);
        assert_eq!(collector.auto_threshold(), 10 * vector_bytes(0));

        // A live vector of 100 elements: L is its header and its elements, and
        // the next interval is twice that.
        let kept = heap.alloc_vector_fill(100, TaggedValue::NULL);
        let roots = TestRoots {
            values: vec![kept],
            ..Default::default()
        };
        collector.collect(&mut heap, &[&roots]);
        let live = vector_bytes(100);
        assert_eq!(heap.live_bytes(), live);
        assert_eq!(collector.auto_threshold(), 2 * live);
    }

    /// #606: one object's payload is charged with its slot, so a large
    /// vector costs the trigger what it occupies, not what a pair does.
    #[test]
    fn allocation_charges_the_slot_and_the_payload() {
        /// The bytes `alloc` charged the trigger.
        fn charged(heap: &mut Heap, alloc: impl FnOnce(&mut Heap)) -> usize {
            let before = heap.bytes_since_gc();
            alloc(heap);
            heap.bytes_since_gc() - before
        }
        let shared = crate::heap::new_shared_heap();
        let env = Rc::new(Environment::with_heap(&shared));
        let heap = &mut *shared.borrow_mut();
        let value = size_of::<TaggedValue>();
        let vector = charged(heap, |h| {
            h.alloc_vector_fill(100_000, TaggedValue::fixnum(0));
        });
        assert_eq!(vector, (8 + 100_000 * value).next_multiple_of(16));
        let string = charged(heap, |h| {
            h.alloc_string_chars(vec!['x'; 1000]);
        });
        assert_eq!(string, (8 + 1000 * 4usize).next_multiple_of(16));
        let bytevector = charged(heap, |h| {
            h.alloc_bytevector(vec![0; 5000]);
        });
        assert_eq!(bytevector, (8 + 5000usize).next_multiple_of(16));
        // 2^200 has 201 bits: four 64-bit limbs.
        let bignum = charged(heap, |h| {
            h.alloc_bigint(num_bigint::BigInt::from(1) << 200);
        });
        // In the blocks since 5d.4 (#1056): a header and the limbs. A
        // ratnum is 32 B beside its parts, a fixnum here and a bignum.
        assert_eq!(bignum, 48);
        let ratnum = charged(heap, |h| {
            h.alloc_rational(num_rational::BigRational::new(
                1.into(),
                num_bigint::BigInt::from(1) << 200,
            ));
        });
        assert_eq!(ratnum, 32 + 48);
        // A flonum of the band has no box since 5f.5 (#1058).
        let word = charged(heap, |h| {
            h.alloc_real(1.5);
        });
        assert_eq!(word, 0);
        let real = charged(heap, |h| {
            h.alloc_real(1e300);
        });
        // In the blocks since 5c.10 (#1055), §6's 16 B, and a complex
        // number's 32 beside its two parts.
        assert_eq!(real, 16);
        let complex = charged(heap, |h| {
            h.alloc_complex(TaggedValue::fixnum(1), TaggedValue::fixnum(2));
        });
        assert_eq!(complex, 32);
        let values = charged(heap, |h| {
            h.alloc_values(vec![TaggedValue::NULL; 3]);
        });
        // In the blocks since 5d.5 (#1056): §6's 8 + 8n, and a record's too.
        assert_eq!(values, 32);
        let point = heap.alloc_record_type("point", &["x", "y"]);
        let record = charged(heap, |h| {
            h.alloc_record(point, &[TaggedValue::NULL; 2]);
        });
        assert_eq!(record, 32);
        // A VM closure, in the blocks since 5c.4 (#1055): §6's 8 + 8n, its
        // descriptor's word and its free variables, rounded up to a granule.
        let code = h_code(heap, 7);
        let closure = charged(heap, |h| {
            h.alloc_vm_closure(code, &[TaggedValue::NULL; 7]);
        });
        assert_eq!(closure, 64);
        let code = h_code(heap, 8);
        let closure = charged(heap, |h| {
            h.alloc_vm_closure(code, &[TaggedValue::NULL; 8]);
        });
        assert_eq!(closure, 80);
        // A VM continuation (#945), in the blocks since 5d.6 (#1056): §6's
        // 8 + 8n, its header and its words, rounded up to a granule.
        let mut words = vec![TaggedValue::NULL; 20_000];
        let continuation = charged(heap, |h| {
            let stack = crate::ValueSlot::from_mut_slice(&mut words);
            h.alloc_vm_continuation([], std::iter::empty(), stack, |_, _| {});
        });
        assert_eq!(continuation, 160_016);
        let continuation = charged(heap, |h| {
            h.alloc_vm_delimited_continuation([TaggedValue::NULL; 9], &[], |_, _| {});
        });
        assert_eq!(continuation, 80);
        // A tree-walker closure: its slot alone over a namespace, and over a
        // frame its slot and the frame, charged to the frame account at the
        // frame's first capture (#991). Its parameters, with their spilled
        // scope sets, are its lambda's shape, code every closure of it
        // shares, and not charged (#989): the charge below names no
        // parameter. Its slab entry is the host payload table's capacity, an
        // external charge, which `bytes_since_gc` counts too: the table
        // charged its first growth before these closures.
        let shape = lambda_shape(&["x", "y"], Some("rest"));
        heap.alloc_closure(Rc::clone(&shape), Rc::clone(&env));
        let lambda = charged(heap, |h| {
            h.alloc_closure(Rc::clone(&shape), Rc::clone(&env));
        });
        assert_eq!(lambda, HANDLE_BYTES);
        let frame = Rc::new(Environment::child_frame(Rc::clone(&env)));
        frame.bind("v", TaggedValue::NULL);
        let lambda = charged(heap, |h| {
            h.alloc_closure(shape, Rc::clone(&frame));
        });
        assert_eq!(lambda, HANDLE_BYTES + frame.frame_bytes());
        assert!(
            heap.handles.payloads().capacity_bytes() >= 2 * crate::heap::host_payloads::SLOT_BYTES
        );
        let primitive = charged(heap, |h| {
            h.alloc_procedure(Procedure::primitive(
                "car",
                crate::procedure::Arity::Exact(1),
                Rc::from("scheme.base/car"),
                None,
            ));
        });
        // In the immortal space since 5c.5 (#1055), 16 B: a header and its
        // index. And a parameter in the small-object space, 32.
        assert_eq!(primitive, 16);
        let parameter = charged(heap, |h| {
            h.alloc_parameter(TaggedValue::NULL, Some(TaggedValue::TRUE));
        });
        assert_eq!(parameter, 32);
        // A closure's payload is charged with its slot, as one allocation,
        // and its frame as none: thirteen objects, each continuation kind's
        // among them (#945), and three closures; and since 5c.4 a second VM
        // closure, and the two descriptors the VM closures are made of; and
        // since 5c.5 a parameter; and since 5c.10 a complex number; and
        // since 5d.4 a ratnum and its bignum part; and since 5d.5 a record,
        // and its type with its three symbols and its names' vector.
        assert_eq!(heap.allocs_since_gc(), 26);
    }

    /// The first pair of a heap charges its own bytes: what a refill takes
    /// ahead of its pairs is not counted before they are made (5b.5, #1054).
    #[test]
    fn a_pair_is_charged_its_granule() {
        let heap = Heap::new();
        let before = heap.bytes_since_gc();
        heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        assert_eq!(heap.bytes_since_gc() - before, crate::heap::PAIR_SLOT_BYTES);
    }

    /// A lambda's shape with parameters `params` and the rest parameter
    /// `variadic`, each under nine scopes, which spill, and a body of `()`.
    fn lambda_shape(params: &[&str], variadic: Option<&str>) -> Rc<LambdaShape> {
        let mut scopes = crate::ScopeSet::new();
        for id in 0..9 {
            scopes.add_scope(crate::ScopeId(2000 + id));
        }
        let param = |name: &str| CpsParam::with_scopes(name, scopes.clone());
        Rc::new(LambdaShape {
            params: params.iter().map(|name| param(name)).collect(),
            variadic: variadic.map(param),
            cont_param: Rc::from("k"),
            body: CpsExpr::rc(CpsExprKind::Literal(TaggedValue::NULL)),
            binding_scopes: Rc::new(crate::ScopeSet::new()),
            charge: Default::default(),
        })
    }

    /// A tree-walker closure of `shape` over `env`: the shape shared.
    fn closure_over(heap: &mut Heap, shape: &Rc<LambdaShape>, env: Rc<Environment>) -> TaggedValue {
        heap.alloc_closure(Rc::clone(shape), env)
    }

    /// Closures of one lambda share its shape, and each is charged the same
    /// bytes whatever its lambda's parameters: making one allocates nothing
    /// for them (#989), and the first charges the lambda's own code, once
    /// (#1354). The three close over one frame, a call's binding one
    /// parameter under its scopes, which the first is charged for and the
    /// others not (#991). The figures are pinned in numbers, not only in
    /// `size_of` expressions: a closure's handle is 16 B, and with that frame
    /// 516 B; its slab
    /// entry is charged apart by the host payload table's capacity.
    /// `Procedure` stays 72 B, set by its one `Primitive` variant.
    #[test]
    fn closures_of_one_lambda_share_its_shape_and_charge_no_parameters() {
        assert_eq!(size_of::<Procedure>(), 72);
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let env = Rc::new(one_parameter_frame(&global));
        let frame = env.frame_bytes();
        #[cfg(target_pointer_width = "64")]
        assert_eq!(HANDLE_BYTES + frame, 516);
        let heap = &mut *shared.borrow_mut();
        let shape = lambda_shape(&["a", "b", "c"], Some("rest"));
        let other = lambda_shape(&[], None);
        let before = Rc::strong_count(&shape);
        // The slab's first growth charged ahead, so that the charges below
        // are the closures' own.
        closure_over(heap, &other, Rc::clone(&global));
        let mut charges = Vec::new();
        let mut code = Vec::new();
        let mut closures = Vec::new();
        for shape in [&shape, &shape, &other] {
            let before = (heap.bytes_since_gc(), heap.code_bytes());
            closures.push(closure_over(heap, shape, Rc::clone(&env)));
            code.push(heap.code_bytes() - before.1);
            charges.push(heap.bytes_since_gc() - before.0 - (heap.code_bytes() - before.1));
        }
        assert!(code[0] > size_of::<LambdaShape>(), "{code:?}");
        assert_eq!(code[1..], [0, 0], "`other`'s was charged above");
        assert_eq!(Rc::strong_count(&shape), before + 2);
        let shape_of = |v: TaggedValue| heap.closure_parts(v).unwrap().0;
        assert!(Rc::ptr_eq(&shape_of(closures[0]), &shape_of(closures[1])));
        assert!(Rc::ptr_eq(&shape_of(closures[0]), &shape));
        assert!(!Rc::ptr_eq(&shape_of(closures[2]), &shape));
        assert_ne!(closures[0], closures[1], "a slot each");
        assert_eq!(
            charges,
            vec![HANDLE_BYTES + frame, HANDLE_BYTES, HANDLE_BYTES]
        );
    }

    /// A call's frame under `global`: one parameter bound under its scopes,
    /// as the tree-walker binds a call's.
    fn one_parameter_frame(global: &Rc<Environment>) -> Environment {
        let frame = Environment::child_frame(Rc::clone(global));
        frame.bind_scoped_definition(
            "x",
            crate::ScopeSet::singleton(crate::ScopeId(3)),
            TaggedValue::fixnum(1),
        );
        frame
    }

    /// A capture made in `env` with nothing pending: its own frame is the
    /// one level it holds.
    fn capture_in(env: &Rc<Environment>) -> Rc<CpsContinuation> {
        Rc::new(CpsContinuation {
            body: CpsExpr::rc(CpsExprKind::Literal(TaggedValue::NULL)),
            param: Some(Rc::from("v")),
            env: Rc::clone(env),
            boundary: None,
            trampoline: crate::Trampoline::new(crate::TrampolineKind::Form, None),
            crosses_callback: false,
            dynamic_winds: vec![],
            prompt_stack: vec![],
            exception_handlers: crate::handler_chain::HandlerChain::EMPTY,
            captured_cont_env: ContEnv::new(),
            resume: None,
        })
    }

    /// After a collection, what the account says is still allocated is L
    /// (#991): for a test that releases no external bytes but frames.
    fn assert_balances(heap: &Heap) {
        assert_eq!(
            heap.bytes_allocated() - heap.bytes_freed(),
            heap.live_bytes() as u64,
            "allocated = reclaimed + L"
        );
    }

    /// Ten closures over one frame: the first is charged for it and the nine
    /// others their slots alone; a collection holds it in L once (#637's
    /// remainder in core form, #991; the Scheme-level row is 4f.6b's).
    #[test]
    fn a_frame_ten_closures_share_is_charged_once() {
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(one_parameter_frame(&global));
        let fb = frame.frame_bytes();
        let heap = &mut *shared.borrow_mut();
        let shape = lambda_shape(&["a"], None);
        closure_over(heap, &shape, Rc::clone(&global));
        let mut charges = Vec::new();
        let mut roots = TestRoots::default();
        // Less the slab's growth, which the host payload table charges as
        // external bytes (#990).
        let charged = |heap: &Heap| heap.bytes_since_gc() - heap.host_payload_bytes();
        for _ in 0..10 {
            let before = charged(heap);
            roots
                .values
                .push(closure_over(heap, &shape, Rc::clone(&frame)));
            charges.push(charged(heap) - before);
        }
        let mut expected = vec![HANDLE_BYTES; 10];
        expected[0] += fb;
        assert_eq!(charges, expected);
        MajorGc::new().collect(heap, &[&roots]);
        assert_eq!(heap.frame_account(), (fb, 0));
        assert_balances(heap);
    }

    /// A closure over a frame that dies takes the frame out of L at the
    /// settlement (#991, ruling 6 (iv)): its payload is never traced, so the
    /// frame is not counted, and the settlement reclaims what it was charged.
    /// The live one's frame stays in L, and is not charged again.
    #[test]
    fn frames_only_dead_payloads_reached_leave_l_at_the_settlement() {
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let kept = Rc::new(one_parameter_frame(&global));
        let dropped = Rc::new(one_parameter_frame(&global));
        dropped.bind("y", TaggedValue::NULL);
        let (kept_bytes, dropped_bytes) = (kept.frame_bytes(), dropped.frame_bytes());
        let heap = &mut *shared.borrow_mut();
        let shape = lambda_shape(&["a"], None);
        let roots = TestRoots {
            values: vec![closure_over(heap, &shape, Rc::clone(&kept))],
            ..Default::default()
        };
        closure_over(heap, &shape, dropped);
        assert_eq!(heap.frame_account(), (0, kept_bytes + dropped_bytes));

        // The dead closure's handle is reclaimed; its frame leaves the
        // external bytes, and is in neither other total (5c.11, #1055).
        let (reclaimed, external) = (heap.bytes_reclaimed(), heap.external_bytes());
        let committed = heap.committed_bytes();
        MajorGc::new().collect(heap, &[&roots]);
        assert_eq!(heap.bytes_reclaimed() - reclaimed, HANDLE_BYTES as u64);
        assert_eq!(external - heap.external_bytes(), dropped_bytes);
        assert_eq!(heap.committed_bytes(), committed);
        assert_eq!(heap.frame_account(), (kept_bytes, 0));
        assert_balances(heap);

        let (live, allocated) = (heap.live_bytes(), heap.bytes_allocated());
        closure_over(heap, &shape, Rc::clone(&kept));
        assert_eq!(heap.frame_account(), (kept_bytes, 0), "charged once");
        let reclaimed = heap.bytes_reclaimed();
        MajorGc::new().collect(heap, &[&roots]);
        assert_eq!(heap.live_bytes(), live);
        assert_eq!(heap.frame_account(), (kept_bytes, 0), "held once");
        assert_eq!(heap.bytes_allocated(), allocated + HANDLE_BYTES as u64);
        assert_eq!(heap.bytes_reclaimed() - reclaimed, HANDLE_BYTES as u64);
        assert_balances(heap);
    }

    /// A teardown settles the frame account too, after its sweep (#991,
    /// `Heap::settle_frames`): the frames its dead closures held leave the
    /// account, and the external bytes with it.
    #[test]
    fn a_teardown_settles_the_frame_account() {
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(one_parameter_frame(&global));
        let frame_bytes = frame.frame_bytes();
        {
            let heap = &mut *shared.borrow_mut();
            let shape = lambda_shape(&["a"], None);
            closure_over(heap, &shape, frame);
            assert_eq!(heap.frame_account(), (0, frame_bytes));
        }
        let external = shared.borrow().external_bytes();
        crate::heap::teardown(&shared);
        let heap = shared.borrow();
        assert_eq!(heap.frame_account(), (0, 0), "settled by the teardown");
        assert!(
            external - heap.external_bytes() >= frame_bytes,
            "the frame's bytes are given back"
        );
    }

    /// A specifier a host makes over a raw frame (`Cx::alloc_environment_specifier`,
    /// #835) charges the frame as a closure's capture does (#1003): once in
    /// the epoch, whichever of a closure and a specifier holds it first, so
    /// that the other, a second specifier, or a specifier over the
    /// namespace charges only its slot. Marking counts the frame through
    /// whichever holder survives, so it stays in L and in `host-frame-bytes`
    /// while that holder lives, and leaves at the settlement once it dies.
    /// Both mutabilities, both orders and both survivors: hosts pass an
    /// immutable one (`environment` and `eval`'s specifiers too).
    #[test]
    fn a_raw_frame_specifiers_frame_is_charged_once_and_counted_at_mark() {
        for mutable in [false, true] {
            for specifier_first in [true, false] {
                for keep_specifier in [true, false] {
                    raw_frame_specifier_case(mutable, specifier_first, keep_specifier);
                }
            }
        }
    }

    fn raw_frame_specifier_case(mutable: bool, specifier_first: bool, keep_specifier: bool) {
        let case = format!(
            "mutable {mutable}, specifier first {specifier_first}, specifier kept {keep_specifier}"
        );
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(one_parameter_frame(&global));
        let fb = frame.frame_bytes();
        let heap = &mut *shared.borrow_mut();
        let shape = lambda_shape(&["a"], None);
        // The slab's first growth charged ahead, and the rest taken out:
        // the host payload table charges it as external bytes (#990).
        closure_over(heap, &shape, Rc::clone(&global));
        let charged = |heap: &Heap| heap.bytes_since_gc() - heap.host_payload_bytes();

        let mut charges = Vec::new();
        let mut made = |heap: &mut Heap, specifier: bool| {
            let before = charged(heap);
            let value = if specifier {
                heap.alloc_environment_specifier(Rc::clone(&frame), mutable)
            } else {
                closure_over(heap, &shape, Rc::clone(&frame))
            };
            charges.push(charged(heap) - before);
            value
        };
        let first = made(heap, specifier_first);
        let second = made(heap, !specifier_first);
        assert_eq!(charges, vec![HANDLE_BYTES + fb, HANDLE_BYTES], "{case}");
        assert_eq!(heap.frame_account(), (0, fb), "{case}");
        assert_eq!(heap.host_frame_bytes(), fb, "{case}");
        let (specifier, closure) = if specifier_first {
            (first, second)
        } else {
            (second, first)
        };
        let mut later = Vec::new();
        for env in [&frame, &global] {
            let before = charged(heap);
            heap.alloc_environment_specifier(Rc::clone(env), !mutable);
            later.push(charged(heap) - before);
        }
        assert_eq!(
            later,
            vec![HANDLE_BYTES; 2],
            "{case}: a handle each, no frame"
        );
        assert_eq!(heap.frame_account(), (0, fb), "{case}: charged once");

        let mut roots = TestRoots {
            values: vec![if keep_specifier { specifier } else { closure }],
            ..Default::default()
        };
        for _ in 0..2 {
            MajorGc::new().collect(heap, &[&roots]);
            assert_eq!(
                heap.frame_account(),
                (fb, 0),
                "{case}: counted through its holder"
            );
            assert_eq!(heap.host_frame_bytes(), fb, "{case}");
            assert_balances(heap);
        }
        roots.values.clear();
        MajorGc::new().collect(heap, &[&roots]);
        assert_eq!(heap.frame_account(), (0, 0), "{case}: out with its holder");
        assert_balances(heap);
    }

    /// A macro over `definition_env`, with a foreign expansion over each of
    /// `foreign`, and no rules.
    fn macro_over(
        heap: &mut Heap,
        definition_env: Option<Rc<Environment>>,
        foreign: &[Rc<Environment>],
    ) -> TaggedValue {
        let body = crate::compiled_macro::CompiledMacro {
            written_by: None,
            name: Rc::from("m"),
            rules: vec![],
            max_pvars: 0,
            definition_scopes: crate::scope::ScopeSet::new(),
            template_symbols: std::collections::HashSet::new(),
            inherited_identifiers: std::collections::HashMap::new(),
            definition_env,
            foreign_expansions: (foreign.iter())
                .enumerate()
                .map(|(i, env)| (crate::scope::ScopeId(i + 1), Rc::clone(env)))
                .collect(),
        };
        heap.alloc_macro(Rc::new(body), vec![])
    }

    /// A macro's frames are charged as a closure's are (ruling 6 on #782;
    /// Q4 (a), the owner's ruling of 2026-12-04; #1026): its definition
    /// frame once in the epoch, whichever of a macro and a closure holds it
    /// first, a foreign expansion's frame too, and a namespace not at all.
    /// Marking counts each through the macro while it lives, and the
    /// settlement lets them go once it dies.
    #[test]
    fn a_macros_frames_are_charged_once_and_counted_at_mark() {
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(one_parameter_frame(&global));
        let foreign = Rc::new(one_parameter_frame(&global));
        let (fb, ffb) = (frame.frame_bytes(), foreign.frame_bytes());
        let heap = &mut *shared.borrow_mut();
        let over_frame = macro_over(heap, Some(Rc::clone(&frame)), &[]);
        assert_eq!(heap.frame_account(), (0, fb), "the definition frame");
        // The test holds its shape, whose code stays charged throughout.
        let shape = lambda_shape(&["a"], None);
        closure_over(heap, &shape, Rc::clone(&frame));
        macro_over(heap, Some(Rc::clone(&frame)), &[]);
        macro_over(heap, Some(Rc::clone(&global)), &[Rc::clone(&global)]);
        assert_eq!(
            heap.frame_account(),
            (0, fb),
            "charged once; a namespace not at all"
        );
        let over_foreign = macro_over(heap, None, &[Rc::clone(&foreign)]);
        assert_eq!(
            heap.frame_account(),
            (0, fb + ffb),
            "a foreign expansion's frame"
        );
        assert_eq!(heap.host_frame_bytes(), fb + ffb);
        // `assert_balances`, less the external bytes given back since: the
        // macros' bodies at classification (#1026), and what dropping them
        // gives back. Nothing is allocated from here on. A release before
        // the sweep settles L moves both sides alike, so this holds with or
        // without the bodies' release: the first collection checks that
        // apart, and `a_macros_body_is_charged_as_external_bytes_until_\
        // classification` checks its amount.
        let bodies = heap.handles.payloads().macro_bytes();
        let external = heap.external_bytes();
        let balances = |heap: &Heap| {
            let released = external - heap.external_bytes();
            assert_eq!(
                heap.bytes_allocated() - heap.bytes_reclaimed(),
                (heap.live_bytes() + released) as u64,
                "allocated = reclaimed + L + the external bytes given back"
            );
        };

        let mut roots = TestRoots {
            values: vec![over_frame, over_foreign],
            ..Default::default()
        };
        for round in 0..2 {
            MajorGc::new().collect(heap, &[&roots]);
            if round == 0 {
                let kept = heap.handles.payloads().macro_bytes();
                assert!(kept < bodies, "the two dead macros' bodies given back");
                assert_eq!(
                    heap.external_bytes(),
                    external - (bodies - kept),
                    "at classification"
                );
            }
            heap.finalize_queued();
            assert_eq!(
                heap.frame_account(),
                (fb + ffb, 0),
                "counted through the macros"
            );
            balances(heap);
        }
        roots.values.pop();
        MajorGc::new().collect(heap, &[&roots]);
        heap.finalize_queued();
        assert_eq!(
            heap.frame_account(),
            (fb, 0),
            "the foreign frame out with its macro"
        );
        balances(heap);
        roots.values.clear();
        MajorGc::new().collect(heap, &[&roots]);
        heap.finalize_queued();
        assert_eq!(heap.frame_account(), (0, 0), "out with its holder");
        balances(heap);
    }

    /// The forced wrap (#991, D9) with a raw frame's specifier as the
    /// frame's one holder (#1003): marking at `EPOCH_MAX` re-stamps the
    /// frame for epoch 1 through the specifier's entry, the account still
    /// balances, and a closure made over it afterwards charges only its slot.
    #[test]
    fn the_frame_epoch_wraps_with_a_specifier_holding_the_frame() {
        use crate::environment::{EPOCH_MAX, STAMP_CHARGED, STAMP_SHIFT};
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(one_parameter_frame(&global));
        let fb = frame.frame_bytes();
        let heap = &mut *shared.borrow_mut();
        heap.set_frame_epoch_for_test(EPOCH_MAX);
        let roots = TestRoots {
            values: vec![heap.alloc_environment_specifier(Rc::clone(&frame), false)],
            ..Default::default()
        };
        assert_eq!(frame.stamp(), EPOCH_MAX << STAMP_SHIFT | STAMP_CHARGED);
        assert_eq!(heap.frame_account(), (0, fb));

        MajorGc::new().collect(heap, &[&roots]);
        assert_eq!(heap.frame_epoch(), 1);
        assert_eq!(frame.stamp(), 1 << STAMP_SHIFT | STAMP_CHARGED);
        assert_eq!(heap.frame_account(), (fb, 0));
        assert_balances(heap);
        closure_over(heap, &lambda_shape(&["a"], None), Rc::clone(&frame));
        assert_eq!(heap.frame_account(), (fb, 0), "charged this epoch");
        MajorGc::new().collect(heap, &[&roots]);
        assert_eq!(heap.frame_account(), (fb, 0));
        assert_balances(heap);
    }

    /// A raw frame's mutable specifier (`Cx::mutable_specifier`), the frame
    /// held only by its `Rc`, as a host holds one: the collection that
    /// sweeps the specifier, which no root reaches, has its frame forget it,
    /// so that the next call makes a live one and charges the frame again
    /// rather than answering the dead word (#1003's review).
    #[test]
    fn a_raw_frames_mutable_specifier_is_forgotten_when_it_dies() {
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(one_parameter_frame(&global));
        let first = frame.mutable_specifier(&shared);
        assert_eq!(frame.mutable_specifier(&shared), first, "one object");
        let fb = frame.frame_bytes();
        assert_eq!(shared.borrow().frame_account(), (0, fb));
        MajorGc::new().collect(&mut shared.borrow_mut(), &[&TestRoots::default()]);
        assert_eq!(shared.borrow().frame_account(), (0, 0));

        let second = frame.mutable_specifier(&shared);
        let heap = shared.borrow();
        let (env, mutable) = heap
            .get_environment_specifier(second)
            .expect("a live specifier");
        assert!(Rc::ptr_eq(&env, &frame) && mutable);
        assert_eq!(heap.frame_account(), (0, fb), "charged again");
        drop(heap);
        assert_eq!(frame.mutable_specifier(&shared), second);
        let roots = TestRoots {
            values: vec![second],
            ..Default::default()
        };
        {
            let heap = &mut *shared.borrow_mut();
            MajorGc::new().collect(heap, &[&roots]);
            assert_eq!(heap.frame_account(), (fb, 0));
            assert_balances(heap);
        }

        // It is forgotten by its word when it dies in its turn (5a.0.7b,
        // #1053), and the third is made and charged anew.
        MajorGc::new().collect(&mut shared.borrow_mut(), &[&TestRoots::default()]);
        assert_eq!(shared.borrow().frame_account(), (0, 0));
        let third = frame.mutable_specifier(&shared);
        let heap = shared.borrow();
        assert!(heap.get_environment_specifier(third).is_some());
        assert_eq!(heap.frame_account(), (0, fb), "charged again");
    }

    /// A level frame that outlives its capture through a closure (#991):
    /// the capture's links are dead with it, so marking, which reaches the
    /// frame through the closure and not as a live continuation's level,
    /// counts the frame alone, and the links leave L at the settlement, at
    /// this collection and every one after. The frame keeps no level flag,
    /// so a later capture in it takes the level afresh; and while that
    /// capture lives, its links are counted.
    #[test]
    fn a_level_outlived_by_a_closure_leaves_its_links_out_of_l() {
        use crate::cont_value::LEVEL_LINK_BYTES;
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(one_parameter_frame(&global));
        let fb = frame.frame_bytes();
        let heap = &mut *shared.borrow_mut();
        let shape = lambda_shape(&["a"], None);
        let mut roots = TestRoots {
            values: vec![closure_over(heap, &shape, Rc::clone(&frame))],
            ..Default::default()
        };
        heap.alloc_continuation(capture_in(&frame));
        assert_eq!(heap.frame_account(), (0, fb + LEVEL_LINK_BYTES));

        for _ in 0..2 {
            MajorGc::new().collect(heap, &[&roots]);
            assert_eq!(heap.frame_account(), (fb, 0), "the links are dead");
            assert_balances(heap);
        }

        // A capture in it now takes the level, and holds its links.
        let k = heap.alloc_continuation(capture_in(&frame));
        assert_eq!(heap.frame_account(), (fb, LEVEL_LINK_BYTES));
        roots.values.push(k);
        for _ in 0..2 {
            MajorGc::new().collect(heap, &[&roots]);
            assert_eq!(heap.frame_account(), (fb + LEVEL_LINK_BYTES, 0));
            assert_balances(heap);
        }
    }

    /// A capture's own frame, reached through the capture alone (#991,
    /// F1): the walk state queues the frame when the capture's trace
    /// reports it, and the drain walks it, re-stamping it for the next
    /// epoch, before it counts the level's links, which count only on a
    /// re-stamped frame. So the frame and its links stay in L, at this
    /// collection and the next.
    #[test]
    fn a_capture_alone_counts_its_levels_links() {
        use crate::cont_value::LEVEL_LINK_BYTES;
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(one_parameter_frame(&global));
        let fb = frame.frame_bytes();
        let heap = &mut *shared.borrow_mut();
        let roots = TestRoots {
            values: vec![heap.alloc_continuation(capture_in(&frame))],
            ..Default::default()
        };
        assert_eq!(heap.frame_account(), (0, fb + LEVEL_LINK_BYTES));
        for _ in 0..2 {
            MajorGc::new().collect(heap, &[&roots]);
            assert_eq!(heap.frame_account(), (fb + LEVEL_LINK_BYTES, 0));
            assert_balances(heap);
        }
    }

    /// A level in a capture's continuation environment, whose frame only
    /// the entry's local continuation reaches (#991, F1): the drain walks
    /// the frame the entry's trace queued before it counts the entry's
    /// links. The capture's own frame is a namespace, which is no level.
    #[test]
    fn a_cont_env_entrys_level_counts_its_links() {
        use crate::cont_value::{ContValue, LEVEL_LINK_BYTES};
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(Environment::for_temporaries(Rc::clone(&global)));
        let fb = frame.frame_bytes();
        let entry = ContValue::Local {
            param: Some(Rc::from("v")),
            body: CpsExpr::rc(CpsExprKind::ContRef(Rc::from("k"))),
            env: Rc::clone(&frame),
            cont_env: ContEnv::new(),
        };
        let k = Rc::new(CpsContinuation {
            body: CpsExpr::rc(CpsExprKind::Literal(TaggedValue::NULL)),
            param: Some(Rc::from("v")),
            env: Rc::clone(&global),
            boundary: None,
            trampoline: crate::Trampoline::new(crate::TrampolineKind::Form, None),
            crosses_callback: false,
            dynamic_winds: vec![],
            prompt_stack: vec![],
            exception_handlers: crate::handler_chain::HandlerChain::EMPTY,
            captured_cont_env: ContEnv::new().insert(Rc::from("k"), entry),
            resume: None,
        });
        let heap = &mut *shared.borrow_mut();
        let roots = TestRoots {
            values: vec![heap.alloc_continuation(k)],
            ..Default::default()
        };
        assert_eq!(heap.frame_account(), (0, fb + LEVEL_LINK_BYTES));
        for _ in 0..2 {
            MajorGc::new().collect(heap, &[&roots]);
            assert_eq!(heap.frame_account(), (fb + LEVEL_LINK_BYTES, 0));
            assert_balances(heap);
        }
    }

    /// A marking and its sweep are a pair (#991): a marking re-stamps the
    /// frames it counts for the epoch its sweep starts, so a check build
    /// refuses to sweep bits that another marking has begun after.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[test]
    #[should_panic(expected = "a marking began between these mark bits and their sweep")]
    fn a_check_build_refuses_a_sweep_after_another_marking() {
        use crate::heap::reference_marker::ReferenceMarker;

        let mut heap = Heap::new();
        let mut marks = ReferenceMarker::new(&heap).finish();
        drop(ReferenceMarker::new(&heap).finish());
        heap.sweep(&mut marks);
    }

    /// The forced wrap (#991, D9): at `EPOCH_MAX` a collection's marking
    /// re-stamps every frame it counts for epoch 1, and clears a stale
    /// stamp, so no reachable stamp is left to alias a later epoch; and the
    /// account still balances. Frame A is captured by a closure and by a
    /// continuation, a level; frame B by a closure, its stamp then made
    /// stale by hand.
    #[test]
    fn the_frame_epoch_wraps_and_marking_clears_every_stamp() {
        use crate::environment::{EPOCH_MAX, STAMP_CHARGED, STAMP_LEVEL, STAMP_SHIFT};
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let a = Rc::new(one_parameter_frame(&global));
        let b = Rc::new(one_parameter_frame(&global));
        let heap = &mut *shared.borrow_mut();
        heap.set_frame_epoch_for_test(EPOCH_MAX);
        let shape = lambda_shape(&["a"], None);
        let roots = TestRoots {
            values: vec![
                closure_over(heap, &shape, Rc::clone(&a)),
                closure_over(heap, &shape, Rc::clone(&b)),
                heap.alloc_continuation(capture_in(&a)),
            ],
            ..Default::default()
        };
        assert_eq!(
            a.stamp(),
            EPOCH_MAX << STAMP_SHIFT | STAMP_CHARGED | STAMP_LEVEL
        );
        b.set_stamp_for_test((EPOCH_MAX - 1) << STAMP_SHIFT | STAMP_CHARGED);

        MajorGc::new().collect(heap, &[&roots]);
        assert_eq!(heap.frame_epoch(), 1);
        assert_eq!(a.stamp(), 1 << STAMP_SHIFT | STAMP_CHARGED | STAMP_LEVEL);
        assert_eq!(b.stamp(), 0);
        assert_balances(heap);
        assert_eq!(a.charge_captured(heap.frame_epoch()), 0);
        assert_eq!(b.charge_captured(heap.frame_epoch()), b.frame_bytes());
    }

    /// The account and the interval after `f` against what `frame`'s
    /// `frame_bytes` grew by in it (#991, 4f.6b): the same, and no more.
    fn charged_as_it_grows(heap: &crate::HeapCell, frame: &Environment, f: impl FnOnce()) -> usize {
        let read = |heap: &crate::HeapCell| {
            let heap = heap.borrow();
            (heap.frame_account().1, heap.bytes_since_gc())
        };
        let (account, since) = read(heap);
        let before = frame.frame_bytes();
        f();
        let growth = frame.frame_bytes() - before;
        let (account_after, since_after) = read(heap);
        assert_eq!(account_after - account, growth, "the account's growth");
        assert_eq!(since_after - since, growth, "the interval's growth");
        growth
    }

    /// A frame a closure charged this epoch grows at a define, and is charged
    /// the growth there (#991, 4f.6b): the fourth slot spills the slots, the
    /// ninth builds the index, and each define in between is charged what
    /// it moved, so that the account holds the frame at what it holds.
    #[test]
    fn growth_into_a_frame_charged_this_epoch_is_charged_at_the_define() {
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(Environment::child_frame(Rc::clone(&global)));
        for name in ["a", "b", "c"] {
            frame.bind(name, TaggedValue::NULL);
        }
        let roots = TestRoots {
            values: vec![closure_over(
                &mut shared.borrow_mut(),
                &lambda_shape(&[], None),
                Rc::clone(&frame),
            )],
            ..Default::default()
        };
        let mut grown = Vec::new();
        for i in 3..12 {
            grown.push(charged_as_it_grows(&shared, &frame, || {
                frame.bind(format!("v{i}"), TaggedValue::NULL)
            }));
        }
        assert!(grown[0] > 0, "the fourth slot spills");
        assert!(grown[5] > 0, "the ninth builds the index");
        let heap = &mut *shared.borrow_mut();
        assert_eq!(heap.frame_account(), (0, frame.frame_bytes()));
        MajorGc::new().collect(heap, &[&roots]);
        assert_eq!(heap.frame_account(), (frame.frame_bytes(), 0));
        assert_balances(heap);
    }

    /// A frame no payload captured, and one whose stamp names an earlier
    /// epoch, are charged nothing as they grow (#991, 4f.6b): neither is in
    /// the account, and the next capture charges either whole.
    #[test]
    fn growth_into_an_uncaptured_or_stale_frame_charges_nothing() {
        use crate::environment::{STAMP_CHARGED, STAMP_SHIFT};
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        shared.borrow_mut().set_frame_epoch_for_test(5);
        let uncaptured = Environment::child_frame(Rc::clone(&global));
        let stale = Environment::child_frame(Rc::clone(&global));
        stale.set_stamp_for_test(4 << STAMP_SHIFT | STAMP_CHARGED);
        let read = || {
            let heap = shared.borrow();
            (heap.frame_account(), heap.bytes_since_gc())
        };
        let before = read();
        for frame in [&uncaptured, &stale] {
            let bytes = frame.frame_bytes();
            for i in 0..12 {
                frame.bind(format!("v{i}"), TaggedValue::NULL);
            }
            assert!(frame.frame_bytes() > bytes, "the frame grew");
        }
        assert_eq!(read(), before);
    }

    /// Scoped growth into a captured frame is charged exactly what it moves
    /// in `frame_bytes` (#991, 4f.6b): a vacant spelling bound under a scope
    /// set that has spilled, a second binding of one spelling, which spills
    /// its list, and bindings of one spelling past `FRAME_INDEX_ABOVE`,
    /// whose index makes the rare tables.
    #[test]
    fn scoped_growth_is_charged_exactly() {
        use crate::scope_index::FRAME_INDEX_ABOVE;
        let scopes_of = |ids: &[usize]| {
            let mut scopes = crate::ScopeSet::new();
            for &id in ids {
                scopes.add_scope(crate::ScopeId(id));
            }
            scopes
        };
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(Environment::child_frame(Rc::clone(&global)));
        let roots = TestRoots {
            values: vec![closure_over(
                &mut shared.borrow_mut(),
                &lambda_shape(&[], None),
                Rc::clone(&frame),
            )],
            ..Default::default()
        };
        let wide = scopes_of(&[1, 2, 3, 4, 5, 6, 7, 8, 9]);
        assert!(wide.heap_bytes() > 0, "the set has spilled");
        let vacant = charged_as_it_grows(&shared, &frame, || {
            frame.bind_scoped_definition("s", wide.clone(), TaggedValue::NULL)
        });
        assert!(vacant > wide.heap_bytes(), "the table and the set");
        let pushed = charged_as_it_grows(&shared, &frame, || {
            frame.bind_with_scopes("s", scopes_of(&[11, 12, 13, 14, 15]), TaggedValue::NULL)
        });
        assert!(pushed > 0, "the list spills");
        for k in 0..=FRAME_INDEX_ABOVE {
            charged_as_it_grows(&shared, &frame, || {
                frame.bind_with_scopes("t", scopes_of(&[100 + k]), TaggedValue::NULL)
            });
        }
        assert!(
            frame.has_rare_tables_for_test(),
            "the index made the rare tables"
        );
        let heap = &mut *shared.borrow_mut();
        assert_eq!(heap.frame_account(), (0, frame.frame_bytes()));
        MajorGc::new().collect(heap, &[&roots]);
        assert_eq!(heap.frame_account(), (frame.frame_bytes(), 0));
        assert_balances(heap);
    }

    /// Imports into a captured frame are charged as they grow it (#991,
    /// 4f.6b): the first makes the rare tables and the import vector, and
    /// later ones grow the vector past its capacity, beside their slots.
    #[test]
    fn a_frame_import_into_a_captured_frame_is_charged() {
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(Environment::child_frame(Rc::clone(&global)));
        let roots = TestRoots {
            values: vec![closure_over(
                &mut shared.borrow_mut(),
                &lambda_shape(&[], None),
                Rc::clone(&frame),
            )],
            ..Default::default()
        };
        let cell = BindingCell::new_own(&shared.borrow_mut(), TaggedValue::fixnum(7), 1);
        let mut grown = Vec::new();
        for i in 0..6 {
            grown.push(charged_as_it_grows(&shared, &frame, || {
                frame.import_cell(&shared, format!("i{i}"), cell)
            }));
        }
        assert!(
            grown[0] > size_of::<Option<BindingCell>>(),
            "the rare tables"
        );
        assert!(grown[1..].iter().any(|&g| g > 0), "the vector grows");
        let heap = &mut *shared.borrow_mut();
        MajorGc::new().collect(heap, &[&roots]);
        assert_eq!(heap.frame_account(), (frame.frame_bytes(), 0));
        assert_balances(heap);
    }

    /// A frame marking re-stamped is in the account, although the closure
    /// that captured it has since died, so its growth is charged (#991,
    /// 4f.6b), against the epoch mirrored at the sweep; and the collection
    /// after reclaims it whole, growth and all.
    #[test]
    fn growth_of_a_frame_marking_restamped_is_charged() {
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(one_parameter_frame(&global));
        {
            let heap = &mut *shared.borrow_mut();
            let roots = TestRoots {
                values: vec![closure_over(
                    heap,
                    &lambda_shape(&[], None),
                    Rc::clone(&frame),
                )],
                ..Default::default()
            };
            MajorGc::new().collect(heap, &[&roots]);
            assert_eq!(heap.frame_account(), (frame.frame_bytes(), 0));
        }
        // The closure is dead, unrooted; the frame is held by this test.
        let growth = charged_as_it_grows(&shared, &frame, || {
            for i in 0..4 {
                frame.bind(format!("v{i}"), TaggedValue::NULL);
            }
        });
        assert!(growth > 0);
        let heap = &mut *shared.borrow_mut();
        let held = frame.frame_bytes();
        assert_eq!(heap.frame_account(), (held - growth, growth));
        let external = heap.external_bytes();
        MajorGc::new().collect(heap, &[&TestRoots::default()]);
        assert_eq!(heap.frame_account(), (0, 0));
        assert!(external - heap.external_bytes() >= held);
        assert_balances(heap);
    }

    /// The frame epoch's mirror, which a frame's growth charge reads, follows
    /// the sweep, through the wrap too (#991, 4f.6b).
    #[test]
    fn the_epoch_mirror_follows_the_sweep_and_the_wrap() {
        use crate::environment::EPOCH_MAX;
        let mut heap = Heap::new();
        assert_eq!(heap.account.shared.frame_epoch.get(), 1);
        collect(&mut heap, &TestRoots::default());
        assert_eq!(heap.frame_epoch(), 2);
        assert_eq!(heap.account.shared.frame_epoch.get(), 2);
        heap.set_frame_epoch_for_test(EPOCH_MAX);
        assert_eq!(heap.account.shared.frame_epoch.get(), EPOCH_MAX);
        collect(&mut heap, &TestRoots::default());
        assert_eq!(heap.frame_epoch(), 1);
        assert_eq!(heap.account.shared.frame_epoch.get(), 1);
    }

    /// The positive controls of the frame account's recount (#991, 4f.6b;
    /// ruling 6): a check build refuses a frame grown without its charge, a
    /// settlement that would be negative, and a capture stamped and not
    /// booked. Each charge is dropped deliberately, through a test-only
    /// path; CI runs them in the release `gc-check` build, with two tests of
    /// agreement beside them, a raw frame's specifier charged and its
    /// mutable specifier (#1003).
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    mod frame_recount {
        use super::*;

        /// A heap with a frame under its global namespace that a rooted
        /// closure captured, charged and booked.
        fn captured() -> (
            crate::heap::SharedHeap,
            Rc<Environment>,
            Rc<Environment>,
            TestRoots,
        ) {
            let shared = crate::heap::new_shared_heap();
            let global = Rc::new(Environment::with_heap(&shared));
            let frame = Rc::new(one_parameter_frame(&global));
            let roots = TestRoots {
                values: vec![closure_over(
                    &mut shared.borrow_mut(),
                    &lambda_shape(&[], None),
                    Rc::clone(&frame),
                )],
                ..Default::default()
            };
            (shared, global, frame, roots)
        }

        /// The captured frame grows by four slots with nothing charged or
        /// recorded: the marking counts it at more than the ledger holds.
        #[test]
        #[should_panic(expected = "the frame account's recount: frame")]
        fn a_check_build_refuses_a_frame_grown_without_its_charge() {
            let (shared, _global, frame, roots) = captured();
            for name in ["g0", "g1", "g2", "g3"] {
                frame.bind_uncharged_for_test(name, TaggedValue::NULL);
            }
            MajorGc::new().collect(&mut shared.borrow_mut(), &[&roots]);
        }

        /// The captured frame grows by four slots recorded in the ledger and
        /// not charged, with nothing else in the account: the settlement
        /// would be negative.
        #[test]
        #[should_panic(expected = "a negative frame settlement")]
        fn a_check_build_refuses_a_negative_frame_settlement() {
            let (shared, _global, frame, roots) = captured();
            for name in ["g0", "g1", "g2", "g3"] {
                frame.bind_unbooked_for_test(name, TaggedValue::NULL);
            }
            MajorGc::new().collect(&mut shared.borrow_mut(), &[&roots]);
        }

        /// A second frame stamped by a bare capture's charge, which writes
        /// the ledger and books nothing, and then dropped: the dead frame is
        /// not counted and nets nothing, so (N) holds, and the account falls
        /// short of the ledger.
        #[test]
        #[should_panic(expected = "the frame account's recount: the account holds")]
        fn a_check_build_refuses_a_capture_stamped_and_not_booked() {
            let (shared, global, _frame, roots) = captured();
            let other = one_parameter_frame(&global);
            let epoch = shared.borrow().frame_epoch();
            assert_eq!(other.charge_captured(epoch), other.frame_bytes());
            drop(other);
            MajorGc::new().collect(&mut shared.borrow_mut(), &[&roots]);
        }

        /// The captured frame spills its slots with nothing charged or
        /// recorded, and then grows again through an ordinary define, which
        /// is charged: the growth's own check (G) measures the frame at more
        /// than the ledger holds, before any collection.
        #[test]
        #[should_panic(expected = "after growing")]
        fn a_check_build_refuses_a_charged_growth_after_one_dropped() {
            let (_shared, _global, frame, _roots) = captured();
            for name in ["g0", "g1", "g2", "g3"] {
                frame.bind_uncharged_for_test(name, TaggedValue::NULL);
            }
            frame.bind("g4", TaggedValue::NULL);
        }

        /// A frame charged by a capture, its stamp then cleared behind the
        /// account's back, and charged again in the same epoch: the ledger
        /// refuses the second booking.
        #[test]
        #[should_panic(expected = "charged twice in epoch")]
        fn a_check_build_refuses_a_frame_charged_twice_in_one_epoch() {
            let (shared, global, _frame, _roots) = captured();
            let other = one_parameter_frame(&global);
            let epoch = shared.borrow().frame_epoch();
            assert_eq!(other.charge_captured(epoch), other.frame_bytes());
            other.set_stamp_for_test(0);
            other.charge_captured(epoch);
        }

        /// The recount agrees with a frame a raw-frame specifier charged
        /// (#1003): the charge is booked frame by frame as the account is
        /// (R), the frame's growth after it is charged at the define, since
        /// the growth paths key on the stamp, and measured again (G), and
        /// marking's count through the specifier's entry matches what the
        /// ledger holds (F, M), at the collection after the charge and at
        /// the one after that, which carries it. Both mutabilities.
        #[test]
        fn a_check_builds_recount_agrees_with_a_raw_frame_specifiers_charge() {
            for mutable in [false, true] {
                let shared = crate::heap::new_shared_heap();
                let global = Rc::new(Environment::with_heap(&shared));
                let frame = Rc::new(Environment::child_frame(Rc::clone(&global)));
                let specifier =
                    (shared.borrow_mut()).alloc_environment_specifier(Rc::clone(&frame), mutable);
                let roots = TestRoots {
                    values: vec![specifier],
                    ..Default::default()
                };
                for round in 0..2 {
                    let mut grown = 0;
                    for i in 0..6 {
                        grown += charged_as_it_grows(&shared, &frame, || {
                            frame.bind(format!("r{round}v{i}"), TaggedValue::NULL)
                        });
                    }
                    assert!(grown > 0, "the slots spill");
                    let heap = &mut *shared.borrow_mut();
                    MajorGc::new().collect(heap, &[&roots]);
                    assert_eq!(heap.frame_account(), (frame.frame_bytes(), 0));
                    assert_balances(heap);
                }
            }
        }

        /// The recount agrees with a raw frame's mutable specifier
        /// (`Cx::mutable_specifier`, #1003's review), the one specifier path
        /// that grows the frame, its rare tables, in the call that charges
        /// it: on a frame no one has charged, the specifier's charge counts
        /// the tables; on one a closure charged this epoch, the tables are
        /// its growth (`charge_growth`) and the specifier charges no frame.
        /// Either way the account holds the frame at what it holds, at two
        /// collections.
        #[test]
        fn a_check_builds_recount_agrees_with_a_raw_frames_mutable_specifier() {
            for closure_first in [false, true] {
                let shared = crate::heap::new_shared_heap();
                let global = Rc::new(Environment::with_heap(&shared));
                let frame = Rc::new(Environment::child_frame(Rc::clone(&global)));
                frame.bind("a", TaggedValue::NULL);
                let mut values = Vec::new();
                if closure_first {
                    values.push(closure_over(
                        &mut shared.borrow_mut(),
                        &lambda_shape(&[], None),
                        Rc::clone(&frame),
                    ));
                }
                let before = frame.frame_bytes();
                let specifier = frame.mutable_specifier(&shared);
                assert!(frame.frame_bytes() > before, "the rare tables made");
                assert_eq!(shared.borrow().frame_account(), (0, frame.frame_bytes()));
                values.push(specifier);
                let roots = TestRoots {
                    values,
                    ..Default::default()
                };
                for _ in 0..2 {
                    let heap = &mut *shared.borrow_mut();
                    MajorGc::new().collect(heap, &[&roots]);
                    assert_eq!(heap.frame_account(), (frame.frame_bytes(), 0));
                    assert_balances(heap);
                }
            }
        }
    }

    /// Release keeps the settlement's shortfall branch for the frame
    /// account's one exemption, a stale stamp that aliases the epoch after a
    /// whole wrap (#991, 4f.6b; `Environment::count_at_mark`), which a check
    /// build's recount refuses, so this runs only without the checks. A
    /// rooted frame stamped for the current epoch with nothing charged
    /// stands in for it: a closure over it charges nothing, and the marking
    /// counts it. The sweep books the shortfall as allocated before this
    /// collection, in `through_last_gc`, so the next interval starts at 0
    /// and allocated = reclaimed + L.
    #[cfg(not(any(debug_assertions, feature = "gc-check")))]
    #[test]
    fn release_books_a_frame_settlement_shortfall_as_allocated() {
        use crate::environment::{STAMP_CHARGED, STAMP_SHIFT};
        let shared = crate::heap::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(one_parameter_frame(&global));
        let heap = &mut *shared.borrow_mut();
        frame.set_stamp_for_test(heap.frame_epoch() << STAMP_SHIFT | STAMP_CHARGED);
        let since = heap.bytes_since_gc();
        let roots = TestRoots {
            values: vec![closure_over(
                heap,
                &lambda_shape(&[], None),
                Rc::clone(&frame),
            )],
            ..Default::default()
        };
        let slot = heap.bytes_since_gc() - since;
        assert_eq!(heap.frame_account(), (0, 0), "the closure charged no frame");
        let allocated = heap.bytes_allocated();
        MajorGc::new().collect(heap, &[&roots]);
        assert_eq!(heap.frame_account(), (frame.frame_bytes(), 0));
        assert_eq!(
            heap.bytes_allocated(),
            allocated + frame.frame_bytes() as u64,
            "the shortfall booked as allocated, beside the closure's {slot} B"
        );
        assert_eq!(heap.bytes_since_gc(), 0);
        assert_balances(heap);
    }

    /// A closure under a 100,000-deep chain of frames (#991, D9; AGENTS.md,
    /// "A walk of code grows its stack"): the leaf's charge stamps every
    /// frame in a loop, and marking counts them in a loop, on a 2 MiB
    /// thread. A program's frame chain is bounded by its lexical depth
    /// (`walk::MAX_FORM_DEPTH`), so this depth is a host's; `Environment`
    /// has no deep `Drop`, so the test keeps every frame and drops them leaf
    /// first.
    #[test]
    fn a_closure_under_a_100000_deep_frame_chain_is_stamped_in_a_loop() {
        /// The chain, dropped leaf first once a collection has found the
        /// closure dead and the drain has dropped its payload, its `Rc` of
        /// the leaf; on a failed assertion too, so that a failure reports
        /// rather than overflowing the stack.
        struct LeafFirst {
            frames: Vec<Rc<Environment>>,
            heap: crate::heap::SharedHeap,
        }
        impl Drop for LeafFirst {
            fn drop(&mut self) {
                // SAFETY: the test holds no reach into its heap.
                if let Some(mut heap) = unsafe { self.heap.try_exclusive() } {
                    MajorGc::new().collect(&mut heap, &[&TestRoots::default()]);
                }
                crate::heap::finalize::finalize_after_collection(&self.heap);
                while let Some(frame) = self.frames.pop() {
                    drop(frame);
                }
            }
        }
        std::thread::Builder::new()
            .stack_size(2 << 20)
            .spawn(|| {
                let shared = crate::heap::new_shared_heap();
                let global = Rc::new(Environment::with_heap(&shared));
                let mut chain = LeafFirst {
                    frames: vec![Rc::new(Environment::child_frame(Rc::clone(&global)))],
                    heap: shared.clone(),
                };
                let frames = &mut chain.frames;
                for _ in 1..100_000 {
                    let parent = Rc::clone(frames.last().unwrap());
                    frames.push(Rc::new(Environment::child_frame(parent)));
                }
                let bytes: usize = frames.iter().map(|f| f.frame_bytes()).sum();
                #[cfg(target_pointer_width = "64")]
                assert_eq!(bytes, 100_000 * 192);
                let heap = &mut *shared.borrow_mut();
                let epoch = heap.frame_epoch();
                let closure = closure_over(
                    heap,
                    &lambda_shape(&[], None),
                    Rc::clone(frames.last().unwrap()),
                );
                assert_eq!(heap.frame_account(), (0, bytes));
                assert!(frames.iter().all(|f| f.charged_in(epoch)));
                let roots = TestRoots {
                    values: vec![closure],
                    ..Default::default()
                };
                MajorGc::new().collect(heap, &[&roots]);
                assert_eq!(heap.frame_account(), (bytes, 0));
                assert!(heap.live_bytes() >= bytes);
                assert_balances(heap);
                MajorGc::new().collect(heap, &[&TestRoots::default()]);
                assert_eq!(heap.frame_account(), (0, 0));
            })
            .unwrap()
            .join()
            .unwrap();
    }

    /// Every byte allocation charges is either reclaimed by a sweep or still
    /// occupied, and after a collection what is occupied is L: allocation,
    /// marking and sweep measure each payload the same way, a tree-walker
    /// closure's through `payload_bytes` since #990. The frames payloads
    /// captured are the frame account's (#991), settled after each sweep: the
    /// garbage's frames given back, and a kept frame's growth after its
    /// capture charged at the define (4f.6b), in the interval it grew in,
    /// so that the settlement books nothing as allocated. And
    /// `committed_bytes` agrees with a measurement.
    #[test]
    fn the_byte_account_balances() {
        fn occupied(heap: &Heap) -> u64 {
            // The code descriptors the non-moving space holds (5c.3).
            let objects = heap.handles.code().occupied_bytes()
                // Every other object, live or not yet found dead, the
                // immortal ones among them (5c.5).
                + heap.bytes_kept
                + heap.block_bytes_since_gc.get()
                // Charged with its hole, and not allocated yet (5e.4).
                - heap.region.as_ref().unwrap().room(heap.mutator());
            (objects + frames(heap)) as u64
        }
        // The frame account: what marking counted, which a check build's
        // recount measures again at every collection (`FrameLedger`),
        // and what captures and growth charged since.
        fn frames(heap: &Heap) -> usize {
            heap.account.frames_held
                + heap.account.frames_charged.get()
                + heap.account.shared.frames_grown()
        }
        // What `committed_bytes` should report, measured.
        fn committed(heap: &Heap) -> usize {
            heap.region
                .as_ref()
                .unwrap()
                .spaces()
                .pool()
                .committed_blocks() as usize
                * patina_gc::space::blocks::BLOCK
        }

        let shared = crate::heap::new_shared_heap();
        let env = Rc::new(Environment::with_heap(&shared));
        let mut heap = shared.borrow_mut();
        let mut roots = TestRoots::default();
        let mut kept_frame = None;
        let mut kept_captured_in = None;
        // Each kind twice: one kept, one garbage.
        for keep in [true, false] {
            let frame = Rc::new(one_parameter_frame(&env));
            let captured_in = Rc::new(one_parameter_frame(&frame));
            let mut scopes = crate::ScopeSet::new();
            for id in 0..5 {
                scopes.add_scope(crate::ScopeId(1000 + id));
            }
            let made = [
                heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL),
                heap.alloc_vector_fill(300, TaggedValue::NULL),
                heap.alloc_str("payload"),
                heap.alloc_bytevector(vec![7; 77]),
                heap.alloc_bigint(num_bigint::BigInt::from(3) << 300),
                heap.alloc_rational(num_rational::BigRational::new(
                    num_bigint::BigInt::from(1) << 100,
                    num_bigint::BigInt::from(3),
                )),
                {
                    let record_type = heap.alloc_record_type("point", &["x", "y"]);
                    heap.alloc_record(record_type, &[TaggedValue::NULL; 2])
                },
                heap.alloc_exception(
                    crate::error::ExceptionKind::Custom("kind".into()),
                    "message".into(),
                    vec![TaggedValue::NULL; 4],
                ),
                heap.alloc_identifier(Rc::from("x"), scopes),
                heap.alloc_values(vec![TaggedValue::NULL; 5]),
                {
                    let code = h_code(&mut heap, 6);
                    heap.alloc_vm_closure(code, &[TaggedValue::NULL; 6])
                },
                heap.alloc_vm_continuation(
                    [TaggedValue::NULL; 512],
                    std::iter::empty(),
                    &[],
                    |_, _| {},
                ),
                heap.alloc_vm_delimited_continuation([TaggedValue::NULL; 256], &[], |_, _| {}),
                heap.alloc_closure(lambda_shape(&["p", "q", "r"], Some("s")), Rc::clone(&env)),
                heap.alloc_closure(lambda_shape(&["p"], None), Rc::clone(&frame)),
                heap.alloc_continuation(capture_in(&captured_in)),
                heap.alloc_procedure(Procedure::primitive(
                    "car",
                    crate::procedure::Arity::Exact(1),
                    Rc::from("scheme.base/car"),
                    None,
                )),
            ];
            if keep {
                roots.values.extend(made);
                kept_frame = Some(frame);
                kept_captured_in = Some(captured_in);
            }
        }
        assert!(frames(&heap) > 0);
        heap.intern_symbol("a-symbol-the-table-roots");
        // The tree-walker closures' namespace, charged once however many
        // name it: in the bytes allocated and in L, and never reclaimed
        // while it lives. Beside it, the scope-set table's charge for the
        // identifiers' one set, spilled, which both identifiers share
        // (#788), the host payload table's for its slab, which holds the
        // closures' entries (#990), and the closures' code (#1354).
        let external = (heap.external_bytes() - frames(&heap)) as u64;
        let sets = heap.scope_sets.with(|table| table.charged()) as u64;
        let slab = heap.handles.payloads().capacity_bytes() as u64;
        assert!(sets > 0, "the table charges the identifiers' set");
        assert!(slab > 0, "the host payload table charges its slab");
        let code = heap.code_bytes() as u64;
        assert!(code > 0, "the closures' lambdas are charged");
        assert_eq!(
            Some((external - sets - slab - code) as usize),
            env.charged_bytes()
        );
        assert_eq!(heap.bytes_allocated(), occupied(&heap) + external);
        assert_eq!(heap.bytes_reclaimed(), 0);
        assert_eq!(heap.committed_bytes(), committed(&heap));

        MajorGc::new().collect(&mut heap, &[&roots]);
        assert!(heap.bytes_reclaimed() > 0);
        assert_eq!(
            heap.bytes_allocated() - heap.bytes_freed(),
            occupied(&heap) + external
        );
        assert_eq!(heap.live_bytes() as u64, occupied(&heap) + external);
        assert_eq!(heap.committed_bytes(), committed(&heap));
        // The frame account, against the frames built rather than read back
        // from it (the balance above holds whatever marking counts, since
        // release's settlement books an over-count as allocated): the kept closure's
        // frame, and the kept capture's own frame under it with its level's
        // links.
        let (kept_frame, kept_captured_in) = (kept_frame.unwrap(), kept_captured_in.unwrap());
        let held = |frame: &Environment, captured_in: &Environment| {
            frame.frame_bytes() + captured_in.frame_bytes() + crate::cont_value::LEVEL_LINK_BYTES
        };
        assert_eq!(
            heap.frame_account(),
            (held(&kept_frame, &kept_captured_in), 0)
        );

        // A kept frame grows after its capture: four slots spill. Marking
        // re-stamped it, so it is charged this epoch, and the define charges
        // the growth at once (4f.6b): in the interval, and in the account's
        // figure charged since the sweep.
        let before = kept_frame.frame_bytes();
        let (allocated, reclaimed) = (heap.bytes_allocated(), heap.bytes_reclaimed());
        let since = heap.bytes_since_gc();
        for name in ["g0", "g1", "g2", "g3"] {
            kept_frame.bind(name, TaggedValue::NULL);
        }
        let growth = kept_frame.frame_bytes() - before;
        assert!(growth > 0);
        assert_eq!(heap.bytes_since_gc(), since + growth);
        assert_eq!(heap.bytes_allocated(), allocated + growth as u64);
        assert_eq!(
            heap.frame_account(),
            (held(&kept_frame, &kept_captured_in) - growth, growth)
        );
        // `external-bytes` holds it at once, through `host-frame-bytes`, and
        // `committed-bytes` never.
        assert_eq!(heap.external_bytes(), external as usize + frames(&heap));
        assert_eq!(heap.committed_bytes(), committed(&heap));
        // The next marking counts the frame at its size, what the account
        // holds, so the settlement books nothing as allocated and reclaims
        // nothing of it.
        let allocated = heap.bytes_allocated();
        MajorGc::new().collect(&mut heap, &[&roots]);
        assert_eq!(heap.bytes_allocated(), allocated);
        assert_eq!(heap.bytes_reclaimed(), reclaimed);
        assert_eq!(heap.bytes_since_gc(), 0);
        assert_eq!(
            heap.frame_account(),
            (held(&kept_frame, &kept_captured_in), 0)
        );
        assert_eq!(
            heap.bytes_allocated() - heap.bytes_freed(),
            occupied(&heap) + external
        );
        assert_eq!(heap.live_bytes() as u64, occupied(&heap) + external);
        assert_eq!(heap.committed_bytes(), committed(&heap));

        // Dropping the roots frees the rest, and the account still balances.
        // The table gives its charge back as the sweep frees the set, which
        // is no reclamation: it leaves the external bytes, and L.
        let allocated = heap.bytes_allocated();
        MajorGc::new().collect(&mut heap, &[&TestRoots::default()]);
        assert_eq!(heap.bytes_allocated(), allocated);
        assert_eq!(heap.scope_sets.with(|table| table.charged()), 0);
        assert_eq!(frames(&heap), 0);
        assert_eq!(heap.external_bytes() as u64, external - sets);
        assert_eq!(
            heap.bytes_allocated() - heap.bytes_freed(),
            occupied(&heap) + external
        );
        assert_eq!(heap.live_bytes() as u64, occupied(&heap) + external - sets);
        assert_eq!(heap.committed_bytes(), committed(&heap));
    }

    /// #606's first program in miniature: large vectors, each garbage at
    /// once, raise the pending flag after 8 MiB of them, where an object
    /// count would have waited for 65,536 of them.
    #[test]
    fn the_adaptive_trigger_counts_bytes() {
        let heap = Heap::new();
        let mutator = Pin::clone(heap.mutator());
        let controller = GcController::new(GcMode::On);
        heap.set_gc_threshold(controller.current_threshold());

        // 8 MiB of pairs is half a million of them; a few thousand do not
        // cross it.
        for i in 0..5000 {
            heap.alloc_pair(TaggedValue::fixnum(i), TaggedValue::NULL);
        }
        assert!(!mutator.gc_posted());
        // Ten 100,000-element vectors are 8 MB of elements: the eleventh
        // crosses the floor.
        for _ in 0..10 {
            heap.alloc_vector_fill(100_000, TaggedValue::fixnum(0));
        }
        assert!(!mutator.gc_posted(), "{} bytes", heap.bytes_since_gc());
        heap.alloc_vector_fill(100_000, TaggedValue::fixnum(0));
        assert!(mutator.gc_posted(), "{} bytes", heap.bytes_since_gc());
    }

    /// Stress counts polls, whatever is allocated between them (5e.4,
    /// #1057): each `n`th safe point collects and no other does, in either
    /// build, whichever of its two paths counts. Zeal is an interval of 1.
    #[test]
    fn stress_counts_polls_not_allocations() {
        for (mode, every) in [
            (GcMode::Stress(3), 3),
            (GcMode::Stress(1), 1),
            (GcMode::Zeal, 1),
        ] {
            let heap = crate::new_shared_heap();
            let gc = RefCell::new(GcController::new(mode));
            (heap.borrow()).set_gc_threshold(gc.borrow().current_threshold());
            for _ in 0..100 {
                heap.borrow().alloc_vector_fill(2000, TaggedValue::NULL);
            }
            assert_eq!(
                heap.borrow().mutator().gc_posted(),
                every == 1 && matches!(mode, GcMode::Zeal)
            );
            let mut driver = GcDriver::acquire(&heap).expect("no driver is out");
            let collected: Vec<usize> = (1..=9)
                .filter(|_| {
                    // As a backend's poll does.
                    let mutator = Pin::clone(heap.borrow().mutator());
                    if mutator.count_poll() || (mutator.poll_due() && mutator.count_held_poll()) {
                        GcController::post_counted(&heap);
                    }
                    GcController::safe_point(&gc, &mut driver, |collect| {
                        collect(&[&TestRoots::default()])
                    })
                })
                .collect();
            let expected: Vec<usize> = (1..=9).filter(|poll| poll % every == 0).collect();
            assert_eq!(collected, expected, "{mode}");
            let reason = if matches!(mode, GcMode::Zeal) {
                "zeal"
            } else {
                "stress"
            };
            let heap = heap.borrow();
            let last = unfinished(&heap).expect("a record");
            assert_eq!(last.reason.as_str(), reason, "{mode}");
        }
    }

    /// K16's two high-water marks (#648): the bytes allocated inside one
    /// deferral window, and between a collection being posted and the
    /// collection, each named by the scope that opened the window.
    #[test]
    fn deferral_windows_and_waits_report_their_guard() {
        let shared = crate::new_shared_heap();
        let mut controller = GcController::new(GcMode::Off);
        // The driver defers nothing.
        let driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");
        assert_eq!(shared.borrow().deferral_high_water().bytes, 0);
        let line = line!() + 1;
        let holder = GcDeferGuard::holding(&shared);
        // A nested entry beneath the holder opens no window of its own.
        let nested = NoGcScope::enter(&shared);
        shared.borrow_mut().request_gc();
        let before = shared.borrow().bytes_allocated();
        for i in 0..1000 {
            shared
                .borrow_mut()
                .alloc_vector_fill(2, TaggedValue::fixnum(i));
        }
        let inside = shared.borrow().bytes_allocated() - before;
        assert!(inside >= 1000 * vector_bytes(2) as u64, "{inside}");
        drop(nested);
        drop(holder);
        let deferral = shared.borrow().deferral_high_water();
        assert!(deferral.bytes >= inside, "{deferral:?}");
        assert_eq!(deferral.site.map(|s| s.line()), Some(line));
        assert!(deferral.site.unwrap().file().ends_with("gc.rs"));

        // The collection posted inside the window waited for all of it.
        let roots = TestRoots::default();
        controller.collect(&mut shared.borrow_mut(), &[&roots], None);
        let wait = shared.borrow().wait_high_water();
        assert!(wait.bytes >= inside, "{wait:?}");
        assert_eq!(wait.site.map(|s| s.line()), Some(line));
        controller.finish(&shared.borrow_mut(), std::time::Duration::ZERO);
        assert!(shared.borrow().pause_total() >= shared.borrow().last_pause());
        // A collection at a call waited for nothing.
        controller.collect(
            &mut shared.borrow_mut(),
            &[&roots],
            Some(CollectReason::Call),
        );
        assert_eq!(shared.borrow().wait_high_water(), wait);
        drop(driver);
    }

    /// L counts the payloads of the VM continuations a collection proves
    /// live, so a program that keeps its captures raises its interval with
    /// them instead of collecting every 8 MiB of capture; a capture that
    /// dies is reclaimed with its object. The marker counts them, as it
    /// counts any object's payload (#945, D6 on #782).
    #[test]
    fn live_continuation_snapshots_count_in_l() {
        let mut heap = Heap::new();
        let mut controller = GcController::new(GcMode::On);
        let snapshot = 4 << 20;
        let mut words = vec![TaggedValue::NULL; snapshot / 8];
        let stack = crate::ValueSlot::from_mut_slice(&mut words);
        let mut roots = TestRoots::default();
        for _ in 0..3 {
            let ids = std::iter::empty();
            let kept = heap.alloc_vm_continuation([], ids, stack, |_, _| {});
            roots.values.push(kept);
        }
        let _dead = heap.alloc_vm_delimited_continuation([], stack, |_, _| {});

        controller.collect(&mut heap, &[&roots], None);
        assert!(heap.live_bytes() >= 3 * snapshot);
        assert!(heap.live_bytes() < 3 * snapshot + 4096);
        assert!(heap.bytes_reclaimed() >= snapshot as u64);
        // The interval is twice the snapshots kept, not the 8 MiB floor.
        let threshold = controller.current_threshold();
        assert_eq!(threshold.bytes, 2 * heap.live_bytes());
        assert!(threshold.bytes > 3 * DEFAULT_MIN_BYTES);
    }

    /// A large object is charged its own bytes, and paces the next
    /// collection by the pages it holds (5d.6, #1056): objects that take
    /// little more than half of their page each bring it on when their pages
    /// reach the threshold, not at about twice as many. What a collection
    /// installs starts again, and a mode that counts no bytes counts no
    /// page.
    #[test]
    fn large_objects_pace_a_collection_by_their_pages() {
        const PAGE: usize = patina_gc::space::los::LARGE_PAGE;
        let heap = Heap::new();
        let mutator = Pin::clone(heap.mutator());
        heap.set_gc_threshold(GcThreshold::bytes(64 * PAGE));
        let bytes = vector_bytes(1024);
        assert!(bytes > PAGE / 2 && bytes < PAGE / 2 + 64);
        for made in 1..=64 {
            assert!(!mutator.gc_posted(), "after {} pages", made - 1);
            heap.alloc_vector([TaggedValue::NULL; 1024]);
            assert_eq!(heap.bytes_allocated(), (made * bytes) as u64);
        }
        assert!(mutator.gc_posted());
        assert_eq!(heap.gc_threshold().bytes, 64 * bytes);

        let heap = Heap::new();
        heap.set_gc_threshold(GcThreshold::polls(3));
        heap.alloc_vector([TaggedValue::NULL; 1024]);
        assert_eq!(heap.gc_threshold(), GcThreshold::polls(3));
    }

    /// External bytes (GC_PRD §15): charged like an allocation, counted in L
    /// at each collection until they are released, and never counted as
    /// reclaimed. `committed-bytes` is the heap's alone: GC_PRD's footprint
    /// adds the external bytes to it, so it must not hold them already.
    #[test]
    fn external_bytes_count_toward_the_trigger_and_l() {
        let mut heap = Heap::new();
        let mutator = Pin::clone(heap.mutator());
        heap.set_gc_threshold(GcThreshold::bytes(1 << 20));
        heap.charge_external_bytes(1 << 20);
        assert!(mutator.gc_posted());
        assert_eq!(heap.external_bytes(), 1 << 20);
        assert_eq!(heap.bytes_allocated(), 1 << 20);

        let mut collector = MajorGc::new();
        collector.collect(&mut heap, &[&TestRoots::default()]);
        assert_eq!(heap.live_bytes(), 1 << 20);
        assert_eq!(heap.committed_bytes(), 0, "an empty heap's blocks");
        assert_eq!(heap.stats().external_bytes, 1 << 20);

        heap.release_external_bytes(1 << 20);
        collector.collect(&mut heap, &[&TestRoots::default()]);
        assert_eq!(heap.live_bytes(), 0);
        assert_eq!(heap.bytes_reclaimed(), 0);

        // A size an embedder got wrong saturates the count the trigger
        // compares rather than wrapping it past the threshold, and the
        // collection it brings on settles the account without overflowing.
        heap.charge_external_bytes(1);
        heap.charge_external_bytes(usize::MAX);
        assert_eq!(heap.bytes_since_gc(), usize::MAX);
        assert_eq!(heap.external_bytes(), usize::MAX);
        assert!(mutator.gc_posted());
        collector.collect(&mut heap, &[&TestRoots::default()]);
        assert_eq!(heap.bytes_allocated(), u64::MAX);
        assert_eq!(heap.live_bytes(), usize::MAX);
        heap.release_external_bytes(usize::MAX);
        assert_eq!(heap.external_bytes(), 0);
    }

    /// A holder of external bytes usually dies inside a sweep, which holds
    /// the heap whole while it drops the dead slots' `Rc` payloads, so it
    /// gives its bytes back through a handle that needs no heap borrow; the
    /// collection's L then leaves them out.
    #[test]
    fn external_bytes_released_during_a_collection_are_not_live() {
        /// Gives external bytes back from inside the collection, as a
        /// holder's `Drop` would while the sweep runs: from its trace, the
        /// one hook a provider has inside a collection since the weak
        /// tables' prune went (#945), and before L is read, as the sweep is.
        struct ReleasingRoots {
            handle: crate::heap::ExternalBytes,
            bytes: usize,
        }
        // SAFETY: test-only. It holds no value, so reports none, and keeps
        // nothing of the visitor.
        unsafe impl RootProvider<CoreModel> for ReleasingRoots {
            fn trace_roots(&self, _pass: RootPass, _visitor: &mut DynSlotVisitor<'_>) {
                self.handle.release(self.bytes);
            }
        }

        let shared: SharedHeap = crate::new_shared_heap();
        let handle = shared.borrow().external_bytes_handle();
        shared.borrow_mut().charge_external_bytes(3 << 20);
        {
            // What a `Drop` during a sweep sees: the heap taken whole.
            let _sweeping = shared.borrow_mut();
            handle.release(1 << 20);
        }
        assert_eq!(shared.borrow().external_bytes(), 2 << 20);

        let roots = ReleasingRoots {
            handle: handle.clone(),
            bytes: 1 << 20,
        };
        let mut controller = GcController::new(GcMode::On);
        // This provider's trace gives bytes back, once a trace: the
        // verifier's walks (`PATINA_GC_VERIFY`) trace each provider twice
        // more, and would give back what is not charged.
        controller.verify = GcVerify::OFF;
        controller.collect(&mut shared.borrow_mut(), &[&roots], None);
        assert_eq!(handle.held(), 1 << 20);
        assert_eq!(shared.borrow().live_bytes(), 1 << 20);
    }

    /// What a backend's work after a sweep gives back, as the VM's code
    /// release does when it drops the namespaces whose last holder was a
    /// dead unit's link table (#836): `DEAD` of the external bytes a
    /// collection's sweep counted, `KEPT` of them still held.
    const DEAD: usize = 19 << 20;
    const KEPT: usize = 1 << 20;

    /// A heap paired with a controller in `mode`, holding a vector its
    /// roots keep and `DEAD + KEPT` external bytes, just collected and not
    /// yet finished: the roots, the handle the bytes are given back through,
    /// and what marking found live in the heap.
    fn collected_and_unfinished(
        mode: GcMode,
    ) -> (
        SharedHeap,
        RefCell<GcController>,
        TestRoots,
        crate::heap::ExternalBytes,
        usize,
    ) {
        let shared = crate::new_shared_heap();
        let gc = RefCell::new(GcController::new(mode));
        let threshold = gc.borrow().current_threshold();
        shared.borrow_mut().set_gc_threshold(threshold);
        let mut roots = TestRoots::default();
        let kept = shared
            .borrow_mut()
            .alloc_vector_fill(1000, TaggedValue::fixnum(0));
        roots.values.push(kept);
        let handle = shared.borrow().external_bytes_handle();
        handle.charge(DEAD + KEPT);
        gc.borrow_mut()
            .collect(&mut shared.borrow_mut(), &[&roots], None);
        let marked = shared.borrow().live_bytes() - (DEAD + KEPT);
        assert!(marked >= 1000 * size_of::<TaggedValue>(), "{marked}");
        (shared, gc, roots, handle, marked)
    }

    /// The sweep's L counts the external bytes held as it ended, and the
    /// threshold is armed from it. Bytes the backend's work gives back
    /// after that are dead: the collection's finish takes them out of L,
    /// and out of the threshold, which would otherwise put the next
    /// collection off by twice their size. A count that the lower threshold
    /// leaves crossed posts the collection there.
    #[test]
    fn finishing_a_collection_settles_l_and_the_threshold() {
        let (shared, gc, _roots, handle, marked) = collected_and_unfinished(GcMode::On);
        let mutator = Pin::clone(shared.borrow().mutator());
        let swept = marked + DEAD + KEPT;
        assert_eq!(shared.borrow().gc_threshold().bytes, 2 * swept);

        // The backend's work gives back the dead's, with no heap borrow.
        handle.release(DEAD);
        // And 9.6 MB is charged before the finish: under the threshold
        // armed from the sweep's L, past the one the settled L arms.
        shared
            .borrow_mut()
            .alloc_vector_fill(1_200_000, TaggedValue::fixnum(0));
        assert_eq!(shared.borrow().live_bytes(), swept, "the sweep's, so far");
        assert!(!mutator.gc_posted());

        GcController::finish_collection(&gc, &shared, std::time::Duration::from_millis(5));
        let heap = shared.borrow();
        assert_eq!(heap.live_bytes(), marked + KEPT);
        assert_eq!(gc.borrow().collector.live_bytes_after_last, marked + KEPT);
        assert_eq!(heap.gc_threshold().bytes, DEFAULT_MIN_BYTES);
        assert_eq!(heap.gc_threshold(), gc.borrow().current_threshold());
        assert!(
            mutator.gc_posted(),
            "{} bytes since the sweep",
            heap.bytes_since_gc()
        );
        // The record was completed: the pause counts the backend's time.
        assert!(unfinished(&heap).is_none());
        assert!(heap.last_pause() >= std::time::Duration::from_millis(5));
    }

    /// The settle writes the record too, so the log and `(gc-stats)` read
    /// one L: its `live` and `external` are the settled figures, and what
    /// the collection allocated, freed and marked is as the sweep left it.
    #[test]
    fn settling_l_writes_the_unfinished_record() {
        let (shared, _gc, _roots, handle, marked) = collected_and_unfinished(GcMode::On);
        let heap = shared.borrow_mut();
        let before = unfinished(&heap).expect("a record");
        assert_eq!(
            (before.live, before.external),
            (marked + DEAD + KEPT, DEAD + KEPT)
        );

        handle.release(DEAD);
        assert!(heap.settle_live_bytes(), "L moved");
        let record = unfinished(&heap).expect("a record");
        assert_eq!((record.live, record.external), (marked + KEPT, KEPT));
        assert_eq!(
            (record.number, record.allocated, record.freed),
            (before.number, before.allocated, before.freed)
        );
        assert_eq!(record.live_objects, before.live_objects);
        assert_eq!(heap.live_bytes(), marked + KEPT);
        // Settled once: nothing has moved since.
        assert!(!heap.settle_live_bytes());
    }

    /// Each mode keeps its rule across the finish: the threshold installed
    /// after it is the mode's own, with stress still counting polls,
    /// zeal's still crossed and `PATINA_GC=0`'s and `null`'s never; L is settled in all
    /// of them, for `(gc-stats)`.
    #[test]
    fn finishing_a_collection_keeps_each_mode_s_threshold() {
        for mode in [
            GcMode::Off,
            GcMode::On,
            GcMode::Stress(3),
            GcMode::Zeal,
            GcMode::ZealMajor,
            GcMode::Null,
        ] {
            let (shared, gc, _roots, handle, marked) = collected_and_unfinished(mode);
            let posted = shared.borrow().mutator().gc_posted();
            handle.release(DEAD);
            GcController::finish_collection(&gc, &shared, std::time::Duration::ZERO);
            let heap = shared.borrow();
            assert_eq!(heap.live_bytes(), marked + KEPT, "{mode}");
            assert_eq!(
                heap.gc_threshold(),
                gc.borrow().current_threshold(),
                "{mode}"
            );
            let bytes = match mode {
                GcMode::On => DEFAULT_MIN_BYTES,
                GcMode::Off
                | GcMode::Stress(_)
                | GcMode::Zeal
                | GcMode::ZealMajor
                | GcMode::Null => usize::MAX,
                #[cfg(feature = "gc-census")]
                GcMode::Nursery(_) => usize::MAX,
            };
            assert_eq!(heap.gc_threshold().bytes, bytes, "{mode}");
            // Zeal's collection is posted again by the collection itself,
            // and the finish posts none of its own.
            assert_eq!(
                posted,
                matches!(mode, GcMode::Zeal | GcMode::ZealMajor),
                "{mode}"
            );
            assert_eq!(heap.mutator().gc_posted(), posted, "{mode}");
        }
    }

    /// Two paced majors in a row that free under 1% raise the target by
    /// half, once however many follow; the first that frees over 10%
    /// computes it from 2·L again (5e.4, #1057).
    #[test]
    fn two_majors_that_free_nothing_raise_the_target_until_one_frees() {
        const MIB: usize = 1 << 20;
        let mut gc = MajorGc::new();
        // A major that held `held` and found `live`.
        let mut major = |held: usize, live: usize, paced: bool| {
            gc.live_bytes_after_last = live;
            gc.judge_yield(held, paced);
            gc.auto_threshold()
        };
        // Under 1% freed: once, and the target is 2·L still.
        assert_eq!(major(1000 * MIB, 991 * MIB, true), 2 * 991 * MIB);
        // Twice running: half as much again.
        assert_eq!(major(3000 * MIB, 2990 * MIB, true), 3 * 2990 * MIB);
        // Not raised a second time.
        assert_eq!(major(4000 * MIB, 4000 * MIB, true), 3 * 4000 * MIB);
        // Between the two bounds, and at 10%: the boost stays.
        assert_eq!(major(4000 * MIB, 3800 * MIB, true), 3 * 3800 * MIB);
        assert_eq!(major(4000 * MIB, 3600 * MIB, true), 3 * 3600 * MIB);
        // Over 10%: 2·L.
        assert_eq!(major(4000 * MIB, 3599 * MIB, true), 2 * 3599 * MIB);
        // And the count starts again: one poor major is not a pair.
        assert_eq!(major(4000 * MIB, 4000 * MIB, true), 2 * 4000 * MIB);
        // One that frees 1% is not poor, and breaks the pair.
        assert_eq!(major(4000 * MIB, 3960 * MIB, true), 2 * 3960 * MIB);
        assert_eq!(major(4000 * MIB, 4000 * MIB, true), 2 * 4000 * MIB);
        // A `(gc)` that frees nothing neither makes the pair nor breaks it.
        assert_eq!(major(4000 * MIB, 4000 * MIB, false), 2 * 4000 * MIB);
        assert_eq!(major(4000 * MIB, 4000 * MIB, true), 3 * 4000 * MIB);
        // One that frees over 10% ends the boost. A small heap has the
        // floor, and its boost is the floor's.
        assert_eq!(major(4000 * MIB, MIB, false), DEFAULT_MIN_BYTES);
        assert_eq!(major(9 * MIB, 9 * MIB, true), 18 * MIB);
        assert_eq!(major(2 * MIB, 2 * MIB, true), 3 * DEFAULT_MIN_BYTES / 2);
    }

    /// The finish judges the collection by the L it settles: external bytes
    /// the backend's work gave back are freed too, so a major that looked
    /// poor at its sweep does not raise the target (5e.4, #1057).
    #[test]
    fn the_boost_is_judged_by_the_settled_live_bytes() {
        const MIB: usize = 1 << 20;
        let mut gc = MajorGc::new();
        for _ in 0..2 {
            gc.live_bytes_after_last = 100 * MIB;
            gc.judge_yield(100 * MIB, true);
        }
        assert_eq!(gc.auto_threshold(), 300 * MIB, "poor twice, as swept");
        gc.settle(100 * MIB, 0);
        assert_eq!(gc.auto_threshold(), 300 * MIB, "judged again, the same");
        gc.settle(95 * MIB, 0);
        assert_eq!(gc.auto_threshold(), 190 * MIB, "5% freed: no pair");
        gc.live_bytes_after_last = 95 * MIB;
        gc.judge_yield(95 * MIB, true);
        assert_eq!(gc.auto_threshold(), 190 * MIB, "the first of a new pair");
    }

    /// The controller tells the policy which majors the byte trigger
    /// brought, and what the heap held: a heap that only grows gets the
    /// raised target at its second paced major, and `(gc)` calls beside them
    /// change nothing (5e.4, #1057).
    #[test]
    fn a_heap_that_only_grows_gets_the_raised_target() {
        let mut heap = Heap::new();
        let mut gc = GcController {
            collector: MajorGc::with_min_bytes(64 * 1024),
            ..GcController::new(GcMode::On)
        };
        heap.set_gc_threshold(gc.current_threshold());
        let mut roots = TestRoots::default();
        for round in 1..=3 {
            while heap.bytes_since_gc() < heap.gc_threshold().bytes {
                let kept = heap.alloc_vector_fill(16, TaggedValue::NULL);
                roots.values.push(kept);
            }
            gc.collect(&mut heap, &[&roots], None);
            let factor = if round < 2 { 2 } else { 3 };
            assert_eq!(heap.gc_threshold().bytes, factor * heap.live_bytes());
            gc.collect(&mut heap, &[&roots], Some(CollectReason::Call));
            assert_eq!(heap.gc_threshold().bytes, factor * heap.live_bytes());
        }
        roots.values.truncate(1000);
        gc.collect(&mut heap, &[&roots], Some(CollectReason::Call));
        assert_eq!(heap.gc_threshold().bytes, 2 * heap.live_bytes());
    }

    /// An idle collection leaves the pacing's boost as it found it, one that
    /// frees most of the heap too (5e.6, #1057).
    #[test]
    fn an_idle_collection_neither_makes_nor_ends_the_boost() {
        const MIB: usize = 1 << 20;
        let mut heap = Heap::new();
        let mut gc = GcController {
            collector: MajorGc::with_min_bytes(64 * 1024),
            ..GcController::new(GcMode::On)
        };
        let mut roots = TestRoots {
            values: (0..100)
                .map(|_| heap.alloc_vector_fill(100, TaggedValue::NULL))
                .collect(),
            ..TestRoots::default()
        };
        let idle = |heap: &mut Heap, gc: &mut GcController, roots: &TestRoots| {
            gc.collect(heap, &[roots], Some(CollectReason::Idle));
            heap.gc_threshold().bytes / heap.live_bytes()
        };
        for _ in 0..3 {
            assert_eq!(idle(&mut heap, &mut gc, &roots), 2, "freed nothing");
        }
        gc.collector.boost.now.on = true;
        assert_eq!(idle(&mut heap, &mut gc, &roots), 3);
        roots.values.truncate(50);
        assert_eq!(idle(&mut heap, &mut gc, &roots), 3, "freed half");
        // What the finish settles is judged no other way.
        gc.collector.settle(MIB, 0);
        assert_eq!(gc.collector.auto_threshold(), 3 * MIB);
        gc.collect(&mut heap, &[&roots], Some(CollectReason::Call));
        gc.collector.settle(0, 0);
        assert!(!gc.collector.boost.now.on, "a `(gc)` that frees it ends it");
    }

    /// The target doubles what is live without the compiled code in it
    /// (#1354), which still counts in what a collection is judged to free,
    /// and is half the code at least.
    #[test]
    fn the_target_leaves_compiled_code_out() {
        const MIB: usize = 1 << 20;
        let mut gc = MajorGc::new();
        gc.settle(100 * MIB, 60 * MIB);
        assert_eq!(gc.auto_threshold(), 80 * MIB);
        gc.settle(11 * MIB, 10 * MIB);
        assert_eq!(gc.auto_threshold(), DEFAULT_MIN_BYTES, "the floor");
        gc.settle(61 * MIB, 60 * MIB);
        assert_eq!(gc.auto_threshold(), 30 * MIB, "half the code");
    }

    /// Run an idle collection as a machine does, if one is due.
    fn collect_idle(gc: &RefCell<GcController>, shared: &SharedHeap) -> bool {
        let mut driver = GcDriver::acquire(shared).expect("the carrier's driver is free");
        let ran = GcController::collect_at_call(gc, &mut driver, AtCall::Idle, |collect| {
            collect(&[&TestRoots::default()]);
        });
        if ran {
            GcController::finish_collection(gc, shared, std::time::Duration::ZERO);
        }
        ran
    }

    /// An idle collection gives back the blocks it alone found empty, at
    /// once, but for what the program may allocate before the next one, and
    /// leaves nothing for a poll to do (5e.6, #1057).
    #[test]
    fn an_idle_collection_gives_back_what_it_alone_found_empty() {
        const BLOCK: usize = patina_gc::space::blocks::BLOCK;
        const MIB: usize = 1 << 20;
        let shared = crate::heap::new_shared_heap();
        let gc = RefCell::new(GcController {
            collector: MajorGc::with_min_bytes(MIB),
            ..GcController::new(GcMode::On)
        });
        let before = {
            let heap = shared.borrow();
            // A trigger the growth raised, which the wait keeps no blocks for.
            gc.borrow_mut().collector.boost.now.on = true;
            heap.set_gc_threshold(gc.borrow().current_threshold());
            let before = heap.committed_bytes();
            for _ in 0..12 * MIB / BLOCK * 4 {
                heap.alloc_vector_fill(1000, TaggedValue::fixnum(0));
            }
            // What makes the heap one worth collecting.
            heap.alloc_bytevector_fill(70 * MIB, 0);
            before
        };
        // A check build frees what it freed two collections later.
        for _ in 0..if GC_CHECK { 3 } else { 1 } {
            shared.borrow().account.shared.idle.set(Backoff::START);
            assert!(collect_idle(&gc, &shared));
            assert!(!shared.borrow().mutator().sweep_posted());
        }
        let heap = shared.borrow();
        assert_eq!(heap.gc_threshold().bytes, 3 * MIB / 2, "still raised");
        let keep = heap.empty_bytes_kept(MIB).next_multiple_of(BLOCK);
        assert!(keep < 4 * MIB / 3, "{keep}");
        let now = heap.committed_bytes();
        assert!(
            (keep..=keep + before + BLOCK).contains(&now),
            "{now} bytes, and {keep} were to stay"
        );
        // It was worth it: one paced major, and the next may run.
        let external = heap.external_bytes_handle();
        external.charge(65 * MIB);
        assert!(!heap.idle_due());
        heap.note_paced();
        assert!(heap.idle_due());
        external.release(65 * MIB);
    }

    /// Where a collection is deferred, an idle one neither runs nor is
    /// posted, and a primitive is not told to ask for one; nor where the
    /// heap is small or never collects unasked (5e.6, #1057).
    #[test]
    fn an_idle_collection_is_never_deferred() {
        const MIB: usize = 1 << 20;
        let shared = crate::heap::new_shared_heap();
        let mutator = Pin::clone(shared.borrow().mutator());
        let gc = RefCell::new(GcController::new(GcMode::On));
        // Far enough off that the bytes charged below post nothing.
        shared
            .borrow()
            .set_gc_threshold(GcThreshold::bytes(1 << 30));
        let asked = || shared.borrow().idle_first(|| true);
        let counts = || {
            let h = shared.borrow();
            (h.gc_collections(), h.gc_deferred_collections())
        };
        let mut driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");
        shared.borrow().alloc_bytevector_fill(100, 0);
        assert!(shared.borrow().footprint() > 0 && !asked(), "a small heap");
        let external = shared.borrow().external_bytes_handle();
        external.charge(65 * MIB);
        assert!(!shared.borrow().idle_first(|| false), "the read has input");
        assert!(asked());
        assert!(!asked(), "the call made again");
        assert!(asked(), "the next one");
        assert!(!asked());

        let mut at_call = |roots: bool| {
            GcController::collect_at_call(&gc, &mut driver, AtCall::Idle, |collect| {
                if roots {
                    collect(&[&TestRoots::default()]);
                }
            })
        };
        assert!(!at_call(false), "a load holds the registry");
        let nested = NoGcScope::enter(&shared);
        assert!(!at_call(true) && !asked());
        drop(nested);
        assert_eq!(counts(), (0, 0));
        assert!(!mutator.gc_posted());
        assert!(at_call(true));
        assert_eq!(counts(), (1, 0));
        drop(driver);
        assert!(!asked(), "no machine holds the driver");
        GcController::post_at_call(&shared, AtCall::Idle);
        assert_eq!(counts(), (1, 0));
        assert!(!mutator.gc_posted());

        // A mode that never collects unasked has none, however large the
        // heap, and one that counts polls always, however small.
        for (mode, held, due) in [
            (GcMode::Off, 65 * MIB, false),
            (GcMode::Null, 65 * MIB, false),
            (GcMode::Stress(1000), 0, true),
            (GcMode::ZealMajor, 0, true),
        ] {
            let heap = Heap::new();
            heap.set_gc_threshold(GcController::new(mode).current_threshold());
            let external = heap.external_bytes_handle();
            external.charge(held);
            assert_eq!(heap.idle_due(), due, "{mode}");
            external.release(held);
        }
        external.release(65 * MIB);
    }

    /// The back-off as the collections drive it: an idle one that returns
    /// little puts the next two paced majors off, which count at their
    /// finish, and a `(gc)` counts for nothing (5e.6, #1057).
    #[test]
    fn paced_majors_bring_the_next_idle_collection_nearer() {
        const MIB: usize = 1 << 20;
        let shared = crate::heap::new_shared_heap();
        let gc = RefCell::new(GcController::new(GcMode::On));
        shared
            .borrow()
            .set_gc_threshold(gc.borrow().current_threshold());
        let external = shared.borrow().external_bytes_handle();
        external.charge(65 * MIB);
        let major = |reason: CollectReason| {
            gc.borrow_mut().collect(
                &mut shared.borrow_mut(),
                &[&TestRoots::default()],
                Some(reason),
            );
            GcController::finish_collection(&gc, &shared, std::time::Duration::ZERO);
        };
        assert!(collect_idle(&gc, &shared));
        for reason in [CollectReason::Call, CollectReason::Bytes] {
            major(reason);
            assert!(!collect_idle(&gc, &shared), "{reason:?}");
        }
        major(CollectReason::Bytes);
        external.release(65 * MIB);
        assert!(!collect_idle(&gc, &shared), "a small heap");
        external.charge(65 * MIB);
        assert!(collect_idle(&gc, &shared));
        // As little again: four.
        for _ in 0..3 {
            major(CollectReason::Bytes);
            assert!(!collect_idle(&gc, &shared));
        }
        major(CollectReason::Bytes);
        assert!(collect_idle(&gc, &shared));
        external.release(65 * MIB);
    }

    /// Each slice is time the program did not have, as each pause is (5e.5,
    /// #1057).
    #[test]
    fn a_heap_s_slices_are_in_its_utilisation() {
        let mut heap = Heap::new();
        let mut gc = GcController::new(GcMode::Off);
        gc.collect(
            &mut heap,
            &[&TestRoots::default()],
            Some(CollectReason::Call),
        );
        heap.finish_record(std::time::Duration::ZERO);
        let mut slices = 0;
        while heap.mutator().sweep_posted() {
            // The last interval is the slice's own, within the time it took.
            // The ring is not counted: it lets go of what is 100 ms old.
            let before = crate::heap::telemetry::epoch().elapsed();
            heap.sweep_slice();
            let after = crate::heap::telemetry::epoch().elapsed();
            let (start, end) = (heap.telemetry)
                .with(|telemetry| telemetry.mmu.last())
                .expect("the slice's interval");
            assert!(before <= start && start <= end && end <= after);
            slices += 1;
        }
        assert_ne!(slices, 0);
    }

    /// A dropped peak's blocks go back to the system in the slices after the
    /// second collection that finds them empty (5e.5, #1057), but for what the
    /// program may allocate before the next one and the free reserve: 5% of
    /// the heap it will then be, or 8 blocks. Where the threshold counts
    /// polls the reserve alone stays, and with the collector off everything.
    #[test]
    fn a_dropped_peak_leaves_the_next_interval_and_a_reserve() {
        const BLOCK: usize = patina_gc::space::blocks::BLOCK;
        const MIB: usize = 1 << 20;
        // The interval's floor, and what stays of 12 MiB.
        for (mode, floor, stays) in [
            (GcMode::On, MIB, MIB + 8 * BLOCK),
            (GcMode::On, 8 * MIB, 8 * MIB + 8 * MIB / 20),
            (GcMode::Stress(1000), MIB, 8 * BLOCK),
            (GcMode::Off, MIB, 12 * MIB),
        ] {
            let mut heap = Heap::new();
            let mut gc = GcController {
                collector: MajorGc::with_min_bytes(floor),
                ..GcController::new(mode)
            };
            heap.set_gc_threshold(gc.current_threshold());
            let before = heap.committed_bytes();
            for _ in 0..12 * MIB / BLOCK * 4 {
                heap.alloc_vector_fill(1000, TaggedValue::fixnum(0));
            }
            let mut collect = |heap: &mut Heap| {
                gc.collect(heap, &[&TestRoots::default()], Some(CollectReason::Call));
                while heap.mutator().sweep_posted() {
                    heap.sweep_slice();
                }
            };
            collect(&mut heap);
            assert!(heap.committed_bytes() >= 12 * MIB, "{mode}: found once");
            assert_eq!(heap.bytes_decommitted(), 0, "{mode}");
            // A check build frees what it freed two collections later.
            for _ in 0..if GC_CHECK { 3 } else { 1 } {
                collect(&mut heap);
            }
            let stays = stays.next_multiple_of(BLOCK);
            let now = heap.committed_bytes();
            assert!(
                (stays..=stays + before + BLOCK).contains(&now),
                "{mode}: {now} bytes, and {stays} were to stay"
            );
            let gone = heap.bytes_decommitted();
            assert_eq!(gone == 0, matches!(mode, GcMode::Off), "{mode}: {gone}");
        }
    }

    /// With the external bytes as the sweep read them, the finish writes
    /// nothing: the tree-walker's case when its drain gave nothing back
    /// (since #987 the drain drops dead captures' payloads after the sweep,
    /// and a namespace one held alone gives its charge back then). A threshold installed since the collection stands, which it
    /// would not had the finish armed one.
    #[test]
    fn finishing_a_collection_whose_external_bytes_stand_writes_nothing() {
        let (shared, gc, _roots, handle, marked) = collected_and_unfinished(GcMode::On);
        let installed = GcThreshold::bytes(12345);
        shared.borrow_mut().set_gc_threshold(installed);
        GcController::finish_collection(&gc, &shared, std::time::Duration::ZERO);
        let heap = shared.borrow();
        assert_eq!(heap.live_bytes(), marked + DEAD + KEPT);
        assert_eq!(heap.gc_threshold(), installed);
        assert_eq!(
            gc.borrow().collector.live_bytes_after_last,
            marked + DEAD + KEPT
        );
        assert_eq!(handle.held(), DEAD + KEPT);
        assert!(unfinished(&heap).is_none(), "the record is closed");
    }

    /// A backend that never finishes a collection is as before the finish
    /// settled anything: L and the threshold are the sweep's until the next
    /// collection, whose own sweep reads the external bytes afresh and
    /// whose record closes the one left open. A finish with no collection
    /// unfinished, a second one, settles nothing.
    #[test]
    fn a_collection_never_finished_keeps_the_sweep_s_l() {
        let (shared, gc, roots, handle, marked) = collected_and_unfinished(GcMode::On);
        handle.release(DEAD);
        let swept = marked + DEAD + KEPT;
        assert_eq!(shared.borrow().live_bytes(), swept);
        assert_eq!(shared.borrow().gc_threshold().bytes, 2 * swept);
        assert_eq!(shared.borrow().pause_total(), std::time::Duration::ZERO);

        gc.borrow_mut()
            .collect(&mut shared.borrow_mut(), &[&roots], None);
        assert_eq!(shared.borrow().live_bytes(), marked + KEPT);
        assert_eq!(shared.borrow().gc_threshold().bytes, DEFAULT_MIN_BYTES);
        // The first collection's pause was counted when the second's record
        // took its place.
        assert!(shared.borrow().pause_total() > std::time::Duration::ZERO);
        let number = |heap: &Heap| unfinished(heap).map(|r| r.number);
        assert_eq!(number(&shared.borrow()), Some(2));

        GcController::finish_collection(&gc, &shared, std::time::Duration::ZERO);
        handle.release(KEPT);
        GcController::finish_collection(&gc, &shared, std::time::Duration::ZERO);
        assert_eq!(shared.borrow().live_bytes(), marked + KEPT);
        assert_eq!(shared.borrow().gc_threshold().bytes, DEFAULT_MIN_BYTES);
    }

    /// The settle reads the unfinished record for what marking found live,
    /// so the record must be the last sweep's. A sweep that records nothing
    /// (`collect_for_tests`' raw collector, which a backend's unit tests
    /// drive) leaves an earlier collection's record unfinished and sets L
    /// itself: a finish that came then would add the earlier collection's
    /// marked bytes to the external bytes held now, 800 KB of a vector this
    /// sweep freed. The record's number is the count of collections as its
    /// sweep ended, and the settle writes nothing for any other.
    #[test]
    fn a_finish_does_not_settle_l_from_an_earlier_sweep_s_record() {
        let (shared, gc, _roots, handle, marked) = collected_and_unfinished(GcMode::On);
        // Nothing rooted, and no record: L is the external bytes alone.
        MajorGc::new().collect(&mut shared.borrow_mut(), &[]);
        assert_eq!(shared.borrow().live_bytes(), DEAD + KEPT);
        let threshold = shared.borrow().gc_threshold();
        let number = |heap: &Heap| unfinished(heap).map(|r| r.number);
        assert_eq!(number(&shared.borrow()), Some(1), "the first's, unfinished");
        assert_eq!(shared.borrow().gc_collections(), 2);

        handle.release(DEAD);
        assert!(!shared.borrow_mut().settle_live_bytes());
        GcController::finish_collection(&gc, &shared, std::time::Duration::ZERO);
        let heap = shared.borrow();
        assert_eq!(
            heap.live_bytes(),
            DEAD + KEPT,
            "the raw sweep's L, not the earlier record's {marked} marked bytes over it"
        );
        assert_eq!(heap.gc_threshold(), threshold);
        assert_eq!(
            gc.borrow().collector.live_bytes_after_last,
            marked + DEAD + KEPT,
            "the controller's own collection's"
        );
        assert!(unfinished(&heap).is_none(), "the record is closed");
    }

    /// A teardown sweeps without recording, and leaves the count of
    /// collections as it was, so an unfinished record's number would still
    /// be the count's. It closes the record instead, counting the
    /// collection's pause as the next collection's record would: a finish
    /// after a teardown finds no record, and settles nothing over the L the
    /// teardown left.
    #[test]
    fn a_teardown_closes_the_unfinished_record() {
        let (shared, gc, _roots, handle, _marked) = collected_and_unfinished(GcMode::On);
        assert_eq!(shared.borrow().pause_total(), std::time::Duration::ZERO);
        crate::heap::teardown(&shared);
        {
            let heap = shared.borrow();
            assert!(unfinished(&heap).is_none(), "closed by the teardown");
            assert!(
                heap.pause_total() > std::time::Duration::ZERO,
                "and counted"
            );
            assert_eq!(heap.gc_collections(), 1, "a teardown is not a collection");
            assert_eq!(heap.live_bytes(), DEAD + KEPT, "nothing in the heap");
        }
        handle.release(DEAD);
        assert!(!shared.borrow_mut().settle_live_bytes());
        GcController::finish_collection(&gc, &shared, std::time::Duration::ZERO);
        assert_eq!(shared.borrow().live_bytes(), DEAD + KEPT);
    }

    /// The record's `external` is the sweep's own reading, the one L was set
    /// from, so that the settle's `live - external` is what marking found
    /// whatever gave bytes back once the sweep had read them. A registered
    /// provider whose token drops while the collection runs lives on in the
    /// collection's copy of the list (`RootSet`'s doc), and is dropped with
    /// it, after the sweep: what it held outside the heap comes back
    /// between the sweep's reading and the collection's return. A record
    /// that read the external bytes again there took the lower figure for
    /// the sweep's, so the finish found nothing moved and left L counting
    /// the provider's bytes until the next collection.
    #[test]
    fn the_record_s_external_bytes_are_the_sweep_s_reading() {
        /// Unregisters itself as the collection traces it, and gives back
        /// `DEAD` external bytes when it drops.
        struct Leaving {
            token: Rc<RefCell<Option<RootToken>>>,
            held: crate::heap::ExternalBytes,
        }
        // SAFETY: test-only. It holds no value, so reports none, and keeps
        // nothing of the visitor.
        unsafe impl RootProvider<CoreModel> for Leaving {
            fn trace_roots(&self, _pass: RootPass, _visitor: &mut DynSlotVisitor<'_>) {
                drop(self.token.borrow_mut().take());
            }
        }
        impl Drop for Leaving {
            fn drop(&mut self) {
                self.held.release(DEAD);
            }
        }

        let shared = crate::new_shared_heap();
        let gc = RefCell::new(GcController::new(GcMode::On));
        let threshold = gc.borrow().current_threshold();
        shared.borrow_mut().set_gc_threshold(threshold);
        let mut roots = TestRoots::default();
        let kept = shared
            .borrow_mut()
            .alloc_vector_fill(1000, TaggedValue::fixnum(0));
        roots.values.push(kept);
        let handle = shared.borrow().external_bytes_handle();
        handle.charge(DEAD + KEPT);
        let token = Rc::new(RefCell::new(None));
        let registered = shared.borrow().root_set().register(Box::new(Leaving {
            token: Rc::clone(&token),
            held: handle.clone(),
        }));
        *token.borrow_mut() = Some(registered);

        gc.borrow_mut()
            .collect(&mut shared.borrow_mut(), &[&roots], None);
        assert_eq!(shared.borrow().root_set().registered(), 0);
        assert_eq!(handle.held(), KEPT, "given back as the collection returned");
        let swept = shared.borrow().live_bytes();
        let marked = swept - (DEAD + KEPT);
        assert!(marked >= 1000 * size_of::<TaggedValue>(), "{marked}");
        {
            let heap = shared.borrow();
            let record = unfinished(&heap).expect("a record");
            assert_eq!(
                (record.live, record.external),
                (swept, DEAD + KEPT),
                "the sweep's two figures"
            );
        }

        GcController::finish_collection(&gc, &shared, std::time::Duration::ZERO);
        let heap = shared.borrow();
        assert_eq!(heap.live_bytes(), marked + KEPT);
        assert_eq!(gc.borrow().collector.live_bytes_after_last, marked + KEPT);
        assert_eq!(heap.gc_threshold().bytes, DEFAULT_MIN_BYTES);
    }

    /// A charge through the handle needs no heap, and raises the pending
    /// flag when it crosses the byte threshold, as an allocation does: a
    /// namespace charges as its tables grow, wherever a definition lands.
    #[test]
    fn an_external_charge_through_the_handle_raises_the_pending_flag() {
        let shared: SharedHeap = crate::new_shared_heap();
        let handle = shared.borrow().external_bytes_handle();
        let mutator = Pin::clone(shared.borrow().mutator());
        shared
            .borrow_mut()
            .set_gc_threshold(GcThreshold::bytes(1 << 20));
        // What a definition under a heap borrow sees.
        let borrowed = shared.borrow_mut();
        handle.charge((1 << 20) - 1);
        assert!(!mutator.gc_posted());
        handle.charge(1);
        assert!(mutator.gc_posted());
        assert_eq!(handle.held(), 1 << 20);
        drop(borrowed);
        assert_eq!(shared.borrow().bytes_since_gc(), 1 << 20);
        handle.release(1 << 20);
    }

    /// Teardown lets go of every payload, which breaks the cycle a heap
    /// object's environment makes with the heap, forgets the interned
    /// symbols, counts no collection, and frees nothing a second time (#604).
    /// The objects' granules, which hold no `Rc`, go with the reservation
    /// when the heap drops (5b.5, #1054).
    #[test]
    fn teardown_forgets_every_object_and_frees_the_heap() {
        let shared: SharedHeap = crate::new_shared_heap();
        let env = Rc::new(Environment::with_heap(&shared));
        {
            let heap = shared.borrow_mut();
            let symbol = heap.intern_symbol("kept");
            let vector = heap.alloc_vector(vec![symbol; 4]);
            // The heap now holds the environment, which holds the heap.
            heap.alloc_environment_specifier(env, false);
            heap.alloc_pair(symbol, vector);
        }
        let heap = shared.downgrade();
        assert_eq!(shared.borrow().namespaces(), 1);

        crate::heap::teardown(&shared);
        let stats = shared.borrow().stats();
        assert_eq!(
            (stats.gc_live_objects, stats.symbols),
            (0, 0),
            "counted after teardown: {stats:?}"
        );
        assert_eq!(stats.gc_collections, 0);
        // The specifier's namespace dropped by teardown's drain (#834,
        // #992).
        assert_eq!(
            shared.borrow().namespaces(),
            0,
            "a namespace outlived teardown"
        );
        crate::heap::teardown(&shared);
        assert_eq!(shared.borrow().gc_last_swept(), 0);
        // A symbol is interned anew.
        let again = shared.borrow_mut().intern_symbol("kept");
        assert_eq!(shared.borrow().get_symbol_name(again), Some("kept"));

        drop(shared);
        assert!(
            heap.upgrade().is_none(),
            "the environment still holds the heap"
        );
    }

    /// A namespace only a dead specifier held gives its charge up at
    /// classification (ruling 6 (iv) on #782, #992), before the sweep, with
    /// the heap taken whole: the collection's L leaves its tables out,
    /// and the live namespace's tables stay in it. Its count, records and
    /// own cells leave the heap's running sums with it (#834). The namespace
    /// itself drops in the drain (D4), which gives nothing back again.
    #[test]
    fn a_dead_specifiers_namespace_gives_its_charge_up_at_classification() {
        let shared: SharedHeap = crate::new_shared_heap();
        let kept = Rc::new(Environment::with_heap(&shared));
        let dead = Rc::new(Environment::with_heap(&shared));
        for i in 0..100 {
            dead.define(&shared, format!("binding-{i}"), TaggedValue::fixnum(i));
        }
        let weak = Rc::downgrade(&dead);
        let kept_charge = kept.charged_bytes().unwrap();
        // So that the account's falling to `kept_charge` below shows a
        // release: the hundred bindings are charged on top of what an empty
        // namespace is.
        assert!(dead.charged_bytes().unwrap() > kept_charge);
        assert_eq!(
            shared.borrow().external_bytes(),
            kept_charge + dead.charged_bytes().unwrap()
        );
        let mut roots = TestRoots::default();
        {
            let heap = shared.borrow_mut();
            roots
                .values
                .push(heap.alloc_environment_specifier(Rc::clone(&kept), false));
            heap.alloc_environment_specifier(dead, false);
        }
        drop(kept);
        let counts = |heap: &Heap| (heap.namespaces(), heap.binding_records(), heap.cells());
        assert_eq!(counts(&shared.borrow()), (2, 100, 100));
        // Less the slab's own charge, which its two entries grew.
        let external = |heap: &Heap| heap.external_bytes() - heap.host_payload_bytes();

        let mut controller = GcController::new(GcMode::On);
        controller.collect(&mut shared.borrow_mut(), &[&roots], None);
        {
            let heap = shared.borrow();
            assert_eq!(external(&heap), kept_charge);
            let slab = heap.host_payload_bytes();
            assert!(heap.live_bytes() >= kept_charge + slab + HANDLE_BYTES);
            assert!(heap.live_bytes() < kept_charge + slab + 4 * HANDLE_BYTES);
            assert_eq!(
                counts(&heap),
                (1, 0, 0),
                "the dead namespace and its hundred records and cells left the sums"
            );
            assert_eq!(heap.host_payload_counts(), (2, 1), "queued, not dropped");
        }
        assert!(weak.upgrade().is_some(), "dropped in the sweep (D4)");

        shared.borrow_mut().finalize_queued();
        assert!(weak.upgrade().is_none(), "the drain dropped it");
        let heap = shared.borrow();
        assert_eq!(external(&heap), kept_charge, "given back twice");
        assert_eq!(counts(&heap), (1, 0, 0), "given back twice");
    }

    /// A namespace only a dead specifier held, holding a placeholder (#836),
    /// gives its `NamespaceCharge` up at classification (#992), and the
    /// pass takes the unmarked placeholder out of its store, but the store
    /// stays listed, emptied, until the drain drops the namespace (D4): its
    /// handle takes it off the list there, under F4, with no access open
    /// (S11). `check_swept` walks the emptied store inside the collection.
    #[test]
    fn a_dead_specifiers_namespace_leaves_its_store_listed_until_the_drain() {
        let shared: SharedHeap = crate::new_shared_heap();
        let kept = Rc::new(Environment::with_heap(&shared));
        let dead = Rc::new(Environment::with_heap(&shared));
        for i in 0..100 {
            dead.define(&shared, format!("binding-{i}"), TaggedValue::fixnum(i));
        }
        dead.link_record(&shared, "later").expect("a placeholder");
        let dead_id = dead.env_id();
        let weak = Rc::downgrade(&dead);
        let kept_charge = kept.charged_bytes().unwrap();
        let store_charge = dead.weak_entries().unwrap().charged();
        assert_eq!(
            shared.borrow().external_bytes(),
            kept_charge + dead.charged_bytes().unwrap() + store_charge
        );
        assert!(shared.borrow().handles.placeholders().holds(dead_id));
        let mut roots = TestRoots::default();
        {
            let heap = shared.borrow_mut();
            roots
                .values
                .push(heap.alloc_environment_specifier(Rc::clone(&kept), false));
            heap.alloc_environment_specifier(dead, false);
        }
        drop(kept);
        let counts = |heap: &Heap| (heap.namespaces(), heap.binding_records(), heap.cells());
        assert_eq!(counts(&shared.borrow()), (2, 101, 101));
        let external = |heap: &Heap| heap.external_bytes() - heap.host_payload_bytes();

        let mut controller = GcController::new(GcMode::On);
        controller.collect(&mut shared.borrow_mut(), &[&roots], None);
        {
            let heap = shared.borrow();
            assert!(heap.handles.placeholders().holds(dead_id), "still listed");
            assert_eq!(
                counts(&heap),
                (1, 0, 0),
                "its store emptied, its charge given up"
            );
            // What the emptied store still charges, its buffer's room.
            let residual = weak.upgrade().unwrap().weak_entries().unwrap().charged();
            assert!(residual <= store_charge);
            assert_eq!(external(&heap), kept_charge + residual);
        }
        assert!(weak.upgrade().is_some(), "dropped in the sweep (D4)");

        shared.borrow_mut().finalize_queued();
        assert!(weak.upgrade().is_none());
        let heap = shared.borrow();
        assert!(!heap.handles.placeholders().holds(dead_id), "off the list");
        assert_eq!(external(&heap), kept_charge);
        assert_eq!(counts(&heap), (1, 0, 0));
    }

    /// The twin of the test above with an entry the pass keeps (#992's
    /// acceptance, "`check_swept` passes with a dead namespace still
    /// queued"): a root marks the placeholder's record, so the store of the
    /// namespace whose charge classification gave up keeps the entry, and
    /// `check_swept` reads its pairs inside the collection while the
    /// namespace waits for the drain. The store keeps its counts and its
    /// charge until the drain drops it; the record, rooted, outlives it.
    #[test]
    fn a_dead_specifiers_namespace_keeps_a_marked_placeholder_until_the_drain() {
        let shared: SharedHeap = crate::new_shared_heap();
        let kept = Rc::new(Environment::with_heap(&shared));
        let dead = Rc::new(Environment::with_heap(&shared));
        for i in 0..100 {
            dead.define(&shared, format!("binding-{i}"), TaggedValue::fixnum(i));
        }
        let record = dead.link_record(&shared, "later").expect("a placeholder");
        let dead_id = dead.env_id();
        let weak = Rc::downgrade(&dead);
        let kept_charge = kept.charged_bytes().unwrap();
        let store_charge = dead.weak_entries().unwrap().charged();
        let mut roots = TestRoots::default();
        roots.values.push(record.word());
        {
            let heap = shared.borrow_mut();
            roots
                .values
                .push(heap.alloc_environment_specifier(Rc::clone(&kept), false));
            heap.alloc_environment_specifier(dead, false);
        }
        drop(kept);
        let counts = |heap: &Heap| (heap.namespaces(), heap.binding_records(), heap.cells());
        assert_eq!(counts(&shared.borrow()), (2, 101, 101));
        let external = |heap: &Heap| heap.external_bytes() - heap.host_payload_bytes();

        let mut controller = GcController::new(GcMode::On);
        controller.collect(&mut shared.borrow_mut(), &[&roots], None);
        {
            let heap = shared.borrow();
            assert!(heap.handles.placeholders().holds(dead_id), "still listed");
            let ns = weak.upgrade().expect("dropped in the sweep (D4)");
            let store = ns.weak_entries().unwrap();
            assert_eq!(store.counted(), (1, 1), "the pass kept the marked entry");
            assert_eq!(store.charged(), store_charge);
            assert_eq!(ns.charged_bytes(), Some(0), "its charge given up");
            assert_eq!(
                counts(&heap),
                (1, 1, 1),
                "the namespace's records left the sums, the store's did not"
            );
            assert_eq!(external(&heap), kept_charge + store_charge);
        }

        shared.borrow_mut().finalize_queued();
        assert!(weak.upgrade().is_none(), "the drain dropped it");
        {
            let heap = shared.borrow();
            assert!(!heap.handles.placeholders().holds(dead_id), "off the list");
            assert_eq!(external(&heap), kept_charge);
            assert_eq!(counts(&heap), (1, 0, 0));
            assert!(
                heap.block_word_is_live(record.word()),
                "the rooted record lives"
            );
        }
        controller.collect(&mut shared.borrow_mut(), &[&roots], None);
        assert_eq!(counts(&shared.borrow()), (1, 0, 0));
    }

    /// The heap keeps one `PlaceholderList` for its life (#836): the handle
    /// table teardown starts takes it over, so teardown's sweep, which marks
    /// nothing, empties the store of a namespace that outlives the heap, its
    /// counts given back, before the pair sweep frees what it held (S15). A
    /// later link in the namespace makes a fresh placeholder.
    #[test]
    fn teardown_keeps_the_placeholder_list_and_empties_every_store() {
        let shared = crate::heap::new_shared_heap();
        let ns = Rc::new(Environment::with_heap(&shared));
        ns.link_record(&shared, "a").expect("a placeholder");
        ns.link_record(&shared, "b").expect("a placeholder");
        let list = Rc::clone(shared.borrow().handles.placeholders());
        assert_eq!(ns.weak_entries().unwrap().counted(), (2, 2));

        crate::heap::teardown(&shared);
        assert!(Rc::ptr_eq(shared.borrow().handles.placeholders(), &list));
        assert!(list.holds(ns.env_id()), "the namespace lives on");
        let store = ns.weak_entries().unwrap();
        assert_eq!(store.counted(), (0, 0), "its store emptied");
        assert_eq!(store.get("a"), None);
        let heap = shared.borrow();
        assert_eq!((heap.binding_records(), heap.cells()), (0, 0));
        drop(heap);

        let again = ns.link_record(&shared, "a").expect("a fresh placeholder");
        assert_eq!(store.get("a"), Some(again));
        assert!(again.is_placeholder(&shared.borrow()));
    }

    /// A store on the heap's own list (#836), counting through its account
    /// so that its drop as a control's panic unwinds gives back what it
    /// counted.
    fn listed_store(heap: &Heap, kind: StoreKind) -> PlaceholderHandle {
        PlaceholderHandle::new(
            heap.placeholder_list(),
            PlaceholderStore::new(7, heap.external_bytes_handle(), kind),
        )
    }

    /// `word` with its stamp moved one on: what a reference to a pair whose
    /// granule a major freed carries (5b.1 PR 3), in a check build.
    fn stale(word: TaggedValue) -> TaggedValue {
        // SAFETY: a forged word, which only a check that must refuse it
        // reads.
        unsafe {
            TaggedValue::from_word(Word::from_raw(word.raw() ^ (1 << patina_gc::STAMP_SHIFT)))
        }
    }

    /// The reference marker's bits with `kept` marked by hand, as a trace
    /// that missed what they hold would leave them.
    fn marked_by_hand(heap: &Heap, kept: &[TaggedValue]) -> MarkBits {
        MarkBits {
            judge: Judge::Reference(
                (kept.iter().map(|tv| Address::of_word(tv.to_word()).get())).collect(),
            ),
            ..MarkBits::for_heap(heap)
        }
    }

    /// The address of the word at byte `at` of `record`.
    fn word_of(record: Record, at: usize) -> patina_gc::Address {
        let start = patina_gc::Address::of_word(record.word().to_word()).get();
        patina_gc::Address::new(start + at)
    }

    /// `check_swept`'s control for a placeholder kept over a freed cell
    /// (#836): the trace marks a kept record's cell and parent, so only
    /// marks made by hand, as a trace that missed the cell would leave them,
    /// reach this. The pass keeps the marked record, whose cell is freed,
    /// and the check refuses the entry before anything reads the cell. The
    /// blocks free by the collector's major alone, so the record names its
    /// cell by the stale word a major's free leaves (5b.1 PR 3).
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "the sweep's pass left a dead placeholder: \"later\"'s entry")]
    fn a_check_build_refuses_a_kept_placeholder_over_a_freed_cell() {
        let mut heap = Heap::new();
        let handle = listed_store(&heap, StoreKind::Placeholders);
        let cell = BindingCell::new_own(&heap, TaggedValue::UNBOUND, 7);
        let record = Record::placeholder(&heap, cell);
        handle.store().insert(Rc::from("later"), record);
        let dead = stale(cell.word());
        heap.regions()
            .slot(word_of(record, std::mem::offset_of!(BindingRecord, cell)))
            .store(dead.to_word());
        let mut marks = marked_by_hand(&heap, &[record.word()]);
        heap.sweep(&mut marks);
    }

    /// The same for a weak read-through record kept over a freed parent
    /// (#836): marks made by hand keep the record and the cell it names,
    /// and the parent placeholder under it is freed, named by the stale
    /// word a major's free leaves (5b.5), which the check refuses.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "the sweep's pass left a dead placeholder: \"y\"'s entry")]
    fn a_check_build_refuses_a_kept_read_through_record_over_a_freed_parent() {
        let mut heap = Heap::new();
        let handle = listed_store(&heap, StoreKind::Children);
        let parent_cell = BindingCell::new_own(&heap, TaggedValue::UNBOUND, 6);
        let parent = Record::placeholder(&heap, parent_cell);
        let unbound = BindingCell::free(&heap, TaggedValue::UNBOUND);
        let child = Record::read_through(&heap, unbound, parent);
        handle.store().insert(Rc::from("y"), child);
        heap.regions()
            .slot(word_of(child, std::mem::offset_of!(BindingRecord, parent)))
            .store(stale(parent.word()).to_word());
        let mut marks = marked_by_hand(&heap, &[child.word(), unbound.word()]);
        heap.sweep(&mut marks);
    }

    /// A port in memory is charged what its text or bytes have room for,
    /// from its object on, as each write changes it, until it closes or
    /// its object is found dead (5e.7, #1057).
    #[test]
    fn a_port_in_memory_is_charged_its_buffer() {
        use crate::port::Port;

        let mut heap = Heap::new();
        let input = Port::new_input_string("x".repeat(100));
        assert_eq!(heap.external_bytes(), 0, "charged with its object");
        let input = heap.alloc_port(input);
        heap.alloc_port(Port::new_input_bytevector(vec![0; 1000]));
        assert_eq!(heap.external_bytes(), 1100);
        // A second object for one port is charged nothing more.
        let port = heap.get_port(input).unwrap();
        heap.alloc_port(Rc::clone(&port));
        assert_eq!(heap.external_bytes(), 1100);
        port.close();
        port.close();
        assert_eq!(heap.external_bytes(), 1000);

        let text = heap.alloc_port(Port::new_output_string());
        let bytes = heap.alloc_port(Port::new_output_bytevector());
        assert_eq!(heap.external_bytes(), 1000);
        let (text, bytes) = (heap.get_port(text).unwrap(), heap.get_port(bytes).unwrap());
        let since = heap.bytes_since_gc();
        for _ in 0..1000 {
            text.write_string("0123456789").unwrap();
            bytes.write_u8(1).unwrap();
            bytes.write_bytevector(&[0; 19]).unwrap();
        }
        // What is there, and no more than doubling leaves room for; counted
        // as allocation too, so that a text that grows brings a collection.
        let held = heap.external_bytes() - 1000;
        assert!((30_000..=60_000).contains(&held), "{held}");
        assert_eq!(heap.bytes_since_gc() - since, held);
        drop((text, bytes, port));

        GcController::new(GcMode::On).collect(&mut heap, &[], None);
        assert_eq!(heap.external_bytes(), 0, "what died gave it back");
    }

    /// An open file port is charged its buffer and its place in descriptor
    /// pressure when it gets its heap object, once, and gives both back when
    /// it closes, or when the collection that finds its object dead queues
    /// it for the drain (#785).
    /// The count reaching the threshold posts a collection, once while one is
    /// pending; the collection starts the count again, and closing a port it
    /// found live gives back its bytes but takes nothing off the ports opened
    /// since (#607).
    #[test]
    fn a_file_port_is_charged_until_it_closes() {
        use crate::heap::FILE_PORT_BYTES;
        use crate::port::Port;

        let fs = crate::vfs::MemoryFs::new();
        fs.add_text_file("/f", "hello");
        let mut heap = Heap::new();
        let mutator = Pin::clone(heap.mutator());
        heap.set_gc_threshold(GcThreshold::NEVER.with_descriptors(3));
        let open = |heap: &mut Heap| heap.alloc_port(Port::open_input_file("/f", &fs).unwrap());
        let held = |heap: &Heap| (heap.descriptors_since_gc(), heap.external_bytes());

        let kept = open(&mut heap);
        let closed = open(&mut heap);
        assert_eq!(held(&heap), (2, 2 * FILE_PORT_BYTES));
        heap.get_port(closed).unwrap().close();
        assert_eq!(held(&heap), (1, FILE_PORT_BYTES));
        // Closed already: nothing more to give back.
        heap.get_port(closed).unwrap().close();
        assert_eq!(held(&heap), (1, FILE_PORT_BYTES));

        // Neither a port that is not a file's nor a second heap object for
        // a file port is charged as one.
        let text = heap.alloc_port(Port::new_input_string("text".into()));
        heap.get_port(text).unwrap().close();
        let again = heap.get_port(kept).unwrap();
        let kept_again = heap.alloc_port(again);
        assert_eq!(held(&heap), (1, FILE_PORT_BYTES));

        open(&mut heap);
        assert!(!mutator.gc_posted());
        open(&mut heap);
        assert!(mutator.gc_posted(), "three open: a collection is posted");
        assert_eq!(heap.descriptor_collections(), 1);
        open(&mut heap);
        assert_eq!(heap.descriptor_collections(), 1, "one is pending already");
        assert_eq!(held(&heap), (4, 4 * FILE_PORT_BYTES));

        let roots = TestRoots {
            values: vec![kept, kept_again],
            ..TestRoots::default()
        };
        collect(&mut heap, &roots);
        assert!(!mutator.gc_posted());
        assert_eq!(
            held(&heap),
            (0, FILE_PORT_BYTES),
            "the dead ports gave back their charges, and the live one counts no more"
        );
        heap.finalize_queued();
        assert_eq!(
            held(&heap),
            (0, FILE_PORT_BYTES),
            "the drain gives back nothing more"
        );

        let opened_since = open(&mut heap);
        heap.get_port(kept).unwrap().close();
        assert_eq!(held(&heap), (1, FILE_PORT_BYTES));
        heap.get_port(opened_since).unwrap().close();
        assert_eq!(held(&heap), (0, 0));
    }

    /// A port object names its entry in the heap's `PortTable`, which holds
    /// the port beside any other owner (#785): a host's `Rc`, as here. The
    /// collection that finds the object dead takes the entry out, and the
    /// port loses that one owner; a live object keeps its entry.
    #[test]
    fn a_dead_port_object_s_entry_leaves_the_port_table() {
        use crate::port::Port;

        let mut heap = Heap::new();
        let host = Port::new_output_string();
        let dead = heap.alloc_port(Rc::clone(&host));
        let live_port = Port::new_input_string("text".into());
        let live = heap.alloc_port(Rc::clone(&live_port));
        assert!(Rc::ptr_eq(&heap.get_port(dead).unwrap(), &host));
        assert_eq!(heap.port_entries(), 2);
        assert_eq!(Rc::strong_count(&host), 2, "the host's and the entry's");

        let roots = TestRoots {
            values: vec![live],
            ..TestRoots::default()
        };
        collect(&mut heap, &roots);
        assert_eq!(heap.port_entries(), 1);
        assert_eq!(Rc::strong_count(&host), 1, "the entry let go of the port");
        assert!(Rc::ptr_eq(&heap.get_port(live).unwrap(), &live_port));
        assert!(!heap.is_port(TaggedValue::fixnum(1)));
    }

    /// A dead output port is written out after the collection that finds
    /// it, not inside it (#785): a `MemoryFs` writer commits as the drain
    /// drops the entry's `Rc`, its last.
    #[test]
    fn a_dead_output_port_is_written_out_by_the_drain() {
        use crate::port::Port;

        let fs = crate::vfs::MemoryFs::new();
        let mut heap = Heap::new();
        let port = Port::open_output_file("/out", &fs).unwrap();
        port.write_string("hello").unwrap();
        heap.alloc_port(port);
        assert_eq!(fs.get_text_file(std::path::Path::new("/out")), None);
        collect(&mut heap, &TestRoots::default());
        assert_eq!(fs.get_text_file(std::path::Path::new("/out")), None);
        assert_eq!((heap.port_entries(), heap.open_file_ports()), (1, 0));
        heap.finalize_queued();
        assert_eq!(
            fs.get_text_file(std::path::Path::new("/out")).as_deref(),
            Some("hello")
        );
        assert_eq!(heap.port_entries(), 0);
    }

    /// The heap keeps one `PortTable` and one `FinalRegistry` for its life:
    /// teardown's sweep empties the table of every port but a file's, and
    /// the handle table teardown starts takes both over (#785).
    #[test]
    fn teardown_keeps_the_port_table_and_empties_it() {
        use crate::port::Port;

        let mut heap = Heap::new();
        let table = Rc::clone(heap.handles.ports());
        let finals = Rc::clone(heap.handles.finals());
        let port = Port::new_output_string();
        heap.alloc_port(Rc::clone(&port));
        heap.teardown();
        assert!(Rc::ptr_eq(heap.handles.ports(), &table));
        assert!(Rc::ptr_eq(heap.handles.finals(), &finals));
        assert_eq!(heap.port_entries(), 0);
        assert_eq!(Rc::strong_count(&port), 1);
        let again = heap.alloc_port(Port::new_output_string());
        assert_eq!(heap.port_entries(), 1);
        assert!(heap.get_port(again).is_some());
    }

    /// Descriptor pressure is part of every mode that collects on its own,
    /// and not of `PATINA_GC=0`'s (#607).
    #[test]
    fn descriptor_pressure_follows_the_mode() {
        let threshold = crate::heap::descriptor_pressure_threshold();
        assert!((1..=128).contains(&threshold), "{threshold}");
        for mode in [GcMode::On, GcMode::Stress(16), GcMode::Zeal] {
            assert_eq!(
                GcController::new(mode).current_threshold().descriptors,
                threshold,
                "{mode}"
            );
        }
        assert_eq!(
            GcController::new(GcMode::Off).current_threshold(),
            GcThreshold::NEVER
        );
    }

    #[test]
    fn alloc_crossing_threshold_raises_pending_flag() {
        const BLOCK: usize = patina_gc::space::blocks::BLOCK;
        const PAIR_SLOT_BYTES: usize = crate::heap::PAIR_SLOT_BYTES;
        let mut heap = Heap::new();
        let mutator = Pin::clone(heap.mutator());
        heap.set_gc_threshold(GcThreshold::bytes(3 * BLOCK));

        // Each refill charges a block, whole (5e.4, #1057): the third
        // crosses, as its first pair is made, and none before it.
        for _ in 0..2 * BLOCK / PAIR_SLOT_BYTES {
            heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
            assert!(!mutator.gc_posted());
        }
        heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        assert!(mutator.gc_posted());
        assert_eq!(heap.bytes_since_gc(), 2 * BLOCK + PAIR_SLOT_BYTES);

        // Sweep is the "collection happened" boundary: it lowers the flag
        // along with the counter.
        collect(&mut heap, &TestRoots::default());
        assert!(!mutator.gc_posted());
        assert_eq!((heap.allocs_since_gc(), heap.bytes_since_gc()), (0, 0));
    }

    #[test]
    fn request_gc_raises_pending_flag_in_any_mode() {
        // A bare heap's threshold is the inert usize::MAX, so only `(gc)`
        // can raise the flag.
        let mut heap = Heap::new();
        let mutator = Pin::clone(heap.mutator());

        heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        assert!(!mutator.gc_posted());

        heap.request_gc();
        assert!(mutator.gc_posted());

        collect(&mut heap, &TestRoots::default());
        assert!(!mutator.gc_posted());
    }

    #[test]
    fn lowering_threshold_below_counter_raises_flag_immediately() {
        let heap = Heap::new();
        let mutator = Pin::clone(heap.mutator());
        for _ in 0..5 {
            heap.alloc_vector_fill(0, TaggedValue::NULL);
        }
        assert!(!mutator.gc_posted());

        heap.set_gc_threshold(GcThreshold::bytes(4 * vector_bytes(0)));
        assert!(mutator.gc_posted());
    }

    #[test]
    fn controller_collect_rearms_adaptive_threshold() {
        const BLOCK: usize = patina_gc::space::blocks::BLOCK;
        let mut heap = Heap::new();
        let mutator = Pin::clone(heap.mutator());
        // Simulate GcMode::On with a tiny floor so the adaptive `2·L` term
        // dominates.
        let mut controller = GcController {
            mode: GcMode::On,
            collector: MajorGc::with_min_bytes(1),
            verify: GcVerify::OFF,
            owed: None,
        };

        // A live vector of over two blocks held by a root, one garbage.
        let len = 2 * BLOCK / 8;
        let kept = heap.alloc_vector_fill(len, TaggedValue::NULL);
        heap.alloc_vector_fill(len, TaggedValue::NULL);
        let roots = TestRoots {
            values: vec![kept],
            ..Default::default()
        };
        controller.collect(&mut heap, &[&roots], None);
        assert!(!mutator.gc_posted());

        // L is the vector, so the re-armed threshold is max(1, 2·L). Pairs
        // cross it at the refill whose block reaches it, so with no more
        // than that block still to allocate, and never past it (5e.4).
        let threshold = 2 * heap.live_bytes();
        assert_eq!(threshold, 2 * vector_bytes(len));
        while !mutator.gc_posted() {
            assert!(heap.bytes_since_gc() < threshold);
            heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        }
        let posted = heap.bytes_since_gc();
        assert!(
            posted <= threshold && threshold - posted < BLOCK,
            "posted at {posted} B of {threshold}"
        );
    }

    #[test]
    fn safe_point_collects_only_with_the_driver_at_depth_zero() {
        let shared = crate::heap::new_shared_heap();
        let mutator = Pin::clone(shared.borrow().mutator());
        let gc = RefCell::new(GcController::from_env());
        let no_roots = TestRoots::default();
        let mut driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");

        shared
            .borrow_mut()
            .alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);

        // Flag down: nothing happens.
        let collected = GcController::safe_point(&gc, &mut driver, |collect| {
            collect(&[&no_roots]);
        });
        assert!(!collected);
        assert_eq!(shared.borrow().gc_collections(), 0);

        // Flag up beneath a nested entry's scope: deferred, and the flag
        // stays up for the outermost loop.
        shared.borrow_mut().request_gc();
        let nested = NoGcScope::enter(&shared);
        let collected = GcController::safe_point(&gc, &mut driver, |collect| {
            collect(&[&no_roots]);
        });
        assert!(!collected);
        drop(nested);
        assert_eq!(shared.borrow().gc_collections(), 0);
        assert!(mutator.gc_posted());

        // Flag up at depth 0, but the backend cannot supply its roots: no
        // collection, and the flag stays up for the next safe point.
        let collected = GcController::safe_point(&gc, &mut driver, |_collect| {});
        assert!(!collected);
        assert!(mutator.gc_posted());

        // Flag up at depth 0: collects and lowers the flag.
        let collected = GcController::safe_point(&gc, &mut driver, |collect| {
            collect(&[&no_roots]);
        });
        assert!(collected);
        assert_eq!(shared.borrow().gc_collections(), 1);
        assert!(!mutator.gc_posted());
    }

    /// A collection waits while a registered provider cannot report its
    /// roots: a safe point leaves the flag up for the next one, and a
    /// collection at a call is posted. Both collect once it can (#682).
    #[test]
    fn a_collection_waits_for_every_registered_provider() {
        struct Waiting(Rc<Cell<bool>>);
        // SAFETY: test-only. It holds no value, so reports none, and keeps
        // nothing of the visitor; `ready` answers as the test sets it.
        unsafe impl RootProvider<CoreModel> for Waiting {
            fn trace_roots(&self, _pass: RootPass, _visitor: &mut DynSlotVisitor<'_>) {}
            fn ready(&self) -> bool {
                self.0.get()
            }
        }
        let shared = crate::heap::new_shared_heap();
        let mutator = Pin::clone(shared.borrow().mutator());
        let gc = RefCell::new(GcController::from_env());
        let ready = Rc::new(Cell::new(false));
        let _token = (shared.borrow().root_set()).register(Box::new(Waiting(Rc::clone(&ready))));
        let mut driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");
        let safe_point =
            |driver: &mut GcDriver| GcController::safe_point(&gc, driver, |collect| collect(&[]));
        let at_call = |driver: &mut GcDriver| {
            GcController::collect_at_call(
                &gc,
                driver,
                AtCall::Asked(CollectKind::Major),
                |collect| collect(&[]),
            )
        };

        shared.borrow_mut().request_gc();
        assert!(!safe_point(&mut driver));
        assert!(mutator.gc_posted());
        assert!(!at_call(&mut driver));
        assert_eq!(shared.borrow().gc_collections(), 0);
        assert_eq!(shared.borrow().gc_deferred_collections(), 1);

        ready.set(true);
        assert!(safe_point(&mut driver));
        assert!(at_call(&mut driver));
        assert_eq!(shared.borrow().gc_collections(), 2);
    }

    /// Zeal (#625): the collection that lowers the pending flag re-installs a
    /// threshold of 0, which raises it again, so every safe point with the
    /// driver at depth 0 collects whether or not anything was allocated, and
    /// `safe_point` says that it did, since the flag cannot.
    #[test]
    fn zeal_collects_at_every_safe_point_that_may() {
        let shared = crate::heap::new_shared_heap();
        let mutator = Pin::clone(shared.borrow().mutator());
        let gc = RefCell::new(GcController {
            mode: GcMode::Zeal,
            collector: MajorGc::new(),
            verify: GcVerify::OFF,
            owed: None,
        });
        let no_roots = TestRoots::default();
        let mut driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");

        let threshold = gc.borrow().current_threshold();
        shared.borrow_mut().set_gc_threshold(threshold);
        assert!(
            mutator.gc_posted(),
            "installing zeal's threshold raises the flag"
        );

        for n in 1..=3 {
            let collected = GcController::safe_point(&gc, &mut driver, |collect| {
                collect(&[&no_roots]);
            });
            assert!(collected);
            assert_eq!(shared.borrow().gc_collections(), n);
            assert!(mutator.gc_posted(), "raised again by the collection itself");
        }
        // Beneath a nested entry's scope it still never collects.
        let nested = NoGcScope::enter(&shared);
        let collected = GcController::safe_point(&gc, &mut driver, |collect| {
            collect(&[&no_roots]);
        });
        drop(nested);
        assert!(!collected);
        assert_eq!(shared.borrow().gc_collections(), 3);
    }

    /// A collection a primitive asks for at its call (#639): with the driver
    /// at depth 0 it collects, in every mode; beneath a `NoGcScope` (a nested
    /// entry's, a holder's), where the backend cannot supply its roots, or in
    /// a loop with no driver, it is posted for the next safe point that may
    /// collect, and counted.
    #[test]
    fn collect_at_call_collects_only_with_the_driver_at_depth_zero() {
        let shared = crate::heap::new_shared_heap();
        let mutator = Pin::clone(shared.borrow().mutator());
        // `PATINA_GC=0`'s mode: no automatic trigger, and still a collection.
        let gc = RefCell::new(GcController::new(GcMode::Off));
        let no_roots = TestRoots::default();
        // `roots` as the backend supplies them, or `None` where it cannot.
        let collect_at_call = |driver: &mut GcDriver, roots: Option<&TestRoots>| {
            GcController::collect_at_call(
                &gc,
                driver,
                AtCall::Asked(CollectKind::Major),
                |collect| {
                    if let Some(roots) = roots {
                        collect(&[roots]);
                    }
                },
            )
        };
        let counts = || {
            let h = shared.borrow();
            (
                h.gc_collections(),
                h.gc_deferred_collections(),
                mutator.gc_posted(),
            )
        };
        let mut driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");

        assert!(collect_at_call(&mut driver, Some(&no_roots)));
        assert_eq!(
            counts(),
            (1, 0, false),
            "collected at the call, nothing posted"
        );

        // A library load holding the registry: no roots, so no collection.
        assert!(!collect_at_call(&mut driver, None));
        assert_eq!(counts(), (1, 1, true), "posted and counted");

        // Beneath a nested entry's scope, and a holder's: deferred whatever
        // the roots.
        let nested = NoGcScope::enter(&shared);
        assert!(!collect_at_call(&mut driver, Some(&no_roots)));
        drop(nested);
        let holder = GcDeferGuard::holding(&shared);
        assert!(!collect_at_call(&mut driver, Some(&no_roots)));
        drop(holder);
        assert_eq!(counts(), (1, 3, true));

        // What was posted collects at the driver's next safe point.
        let collected = GcController::safe_point(&gc, &mut driver, |collect| {
            collect(&[&no_roots]);
        });
        assert!(collected);
        assert_eq!(counts(), (2, 3, false));
        drop(driver);

        // A loop with no driver, a nested entry's, can only post.
        GcController::post_at_call(&shared, AtCall::Asked(CollectKind::Major));
        assert_eq!(counts(), (2, 4, true));
    }

    /// The test switch (#639): with it on, no safe point collects, however
    /// long a request waits; a collection at a call still does.
    #[cfg(feature = "test-support")]
    #[test]
    fn skipping_safe_points_leaves_the_collections_at_calls() {
        let shared = crate::heap::new_shared_heap();
        let mutator = Pin::clone(shared.borrow().mutator());
        let gc = RefCell::new(GcController::new(GcMode::Off));
        let no_roots = TestRoots::default();
        let mut driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");
        shared.borrow_mut().set_skip_safe_points(true);

        shared.borrow_mut().request_gc();
        let collected = GcController::safe_point(&gc, &mut driver, |collect| {
            collect(&[&no_roots]);
        });
        assert!(!collected);
        assert!(mutator.gc_posted());
        assert!(GcController::collect_at_call(
            &gc,
            &mut driver,
            AtCall::Asked(CollectKind::Major),
            |collect| collect(&[&no_roots])
        ));
        assert_eq!(shared.borrow().gc_collections(), 1);
    }

    // ------------------------------------------------------------------------
    // Positive controls for the stale-reference checks (#621). Each one runs
    // in every check build (`GC_CHECK`: debug, or release with `gc-check`);
    // a build without the checks reports it ignored instead of compiling it
    // out, so a lane that meant to run the checks and did not is visible.
    // ------------------------------------------------------------------------

    /// Free the object `make` allocates, then collect again with a root that
    /// still names it. Nothing has reused its granules, which hold the
    /// poison the sweep wrote (5b.1): the marker's check refuses it.
    fn collect_with_a_root_naming_a_freed_object(make: impl FnOnce(&mut Heap) -> TaggedValue) {
        let mut heap = Heap::new();
        let dead = make(&mut heap);
        collect(&mut heap, &TestRoots::default());
        let roots = TestRoots {
            values: vec![dead],
            ..Default::default()
        };
        collect(&mut heap, &roots);
    }

    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    // A pair's granule is poisoned when it is freed (5b.1), and the marker
    // refuses the poison it reads through a root's word (5b.5, #1054).
    #[should_panic(expected = "a stale reference reached granules the poisoning sweep freed")]
    fn marking_a_free_pair_panics() {
        collect_with_a_root_naming_a_freed_object(|heap| {
            heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL)
        });
    }

    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    // As a pair's, in the blocks since 5d.2 (#1056).
    #[should_panic(expected = "a stale reference to granules the poisoning sweep freed")]
    fn marking_a_free_vector_panics() {
        collect_with_a_root_naming_a_freed_object(|heap| {
            heap.alloc_vector(vec![TaggedValue::fixnum(1)])
        });
    }

    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    // As a pair's, in the blocks since 5d.3 (#1056).
    #[should_panic(expected = "a stale reference to granules the poisoning sweep freed")]
    fn marking_a_free_string_panics() {
        collect_with_a_root_naming_a_freed_object(|heap| heap.alloc_str("dead"));
    }

    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    // As a pair's: every other kind's too since 5d.6 (#1056).
    #[should_panic(expected = "a stale reference to granules the poisoning sweep freed")]
    fn marking_a_free_object_panics() {
        collect_with_a_root_naming_a_freed_object(|heap| heap.alloc_real(1e300));
    }

    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    // The granule moved a generation when the pair died (5b.1 PR 3, 5b.5).
    #[should_panic(expected = "so the object it was made for has been freed")]
    fn swept_pair_access_panics_in_debug() {
        let mut heap = Heap::new();
        let dead = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        collect(&mut heap, &TestRoots::default());
        let _ = heap.car(dead);
    }

    #[test]
    fn record_fields_with_live_holder_survive() {
        let mut heap = Heap::new();
        let field_val = heap.alloc_pair(TaggedValue::fixnum(7), TaggedValue::NULL);
        let fields = vec![field_val];
        let record_type = heap.alloc_record_type("point", &["x"]);
        let record = heap.alloc_record(record_type, &fields);

        let roots = TestRoots {
            values: vec![record],
            ..Default::default()
        };
        let stats = collect(&mut heap, &roots);

        assert_eq!(stats.last_swept, 0);
        assert_eq!(heap.car(field_val), TaggedValue::fixnum(7));
    }

    /// The deferral protocol and the no-collection windows (#624, #702).
    ///
    /// The `#[should_panic]` tests are positive controls: each makes the
    /// mistake its check exists for and expects that check's panic. The
    /// depth, holder and poll checks are compiled into check builds only
    /// (`GC_CHECK`: debug, or release with `gc-check`); a build without them
    /// reports those controls ignored rather than compiling them out. The
    /// balance check is in every build, so its control runs in every build.
    mod protocol {
        use super::*;
        use crate::heap::new_shared_heap;

        /// Raise a `(gc)` request and run a safe point that would collect,
        /// as the loop holding `driver` would.
        fn safe_point_that_collects(shared: &SharedHeap, driver: &mut GcDriver) -> bool {
            let gc = RefCell::new(GcController::from_env());
            shared.borrow_mut().request_gc();
            GcController::safe_point(&gc, driver, |collect| {
                collect(&[&TestRoots::default()]);
            })
        }

        #[test]
        fn the_driver_collects_at_depth_zero() {
            let shared = new_shared_heap();
            let mut driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");
            assert!(safe_point_that_collects(&shared, &mut driver));
            assert_eq!(shared.borrow().gc_collections(), 1);
        }

        /// One driver per carrier (C2): while a driver entry holds it, an
        /// entry beneath it gets none, and is nested.
        #[test]
        fn the_carrier_lends_one_driver_at_a_time() {
            let shared = new_shared_heap();
            let driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");
            assert!(GcDriver::acquire(&shared).is_none());
            drop(driver);
            assert!(GcDriver::acquire(&shared).is_some());
        }

        /// What a path that skipped the depth check would do: a collection
        /// with a scope open. The collection itself is direct here, because a
        /// safe point checks the depth first.
        #[test]
        #[cfg_attr(
            not(any(debug_assertions, feature = "gc-check")),
            ignore = "needs a check build"
        )]
        #[should_panic(expected = "a collection ran with 1 NoGcScope(s) open")]
        fn a_collection_beneath_a_no_gc_scope_panics() {
            let shared = new_shared_heap();
            let _nested = NoGcScope::enter(&shared);
            let mut gc = GcController::from_env();
            gc.collect(&mut shared.borrow_mut(), &[&TestRoots::default()], None);
        }

        /// A collection while a context lives: what a path that reached the
        /// collector from inside one would do (#703). Direct here, because a
        /// safe point cannot be reached while the context borrows the driver.
        #[test]
        #[cfg_attr(
            not(any(debug_assertions, feature = "gc-check")),
            ignore = "needs a check build"
        )]
        #[should_panic(expected = "taken whole while a context over it is alive")]
        fn a_collection_while_a_context_lives_panics() {
            let shared = new_shared_heap();
            let instance = crate::Instance::default();
            let mut driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");
            let heap = shared.clone();
            driver.mutate(&instance, |_cx| {
                let mut gc = GcController::from_env();
                gc.collect(&mut heap.borrow_mut(), &[&TestRoots::default()], None);
            });
        }

        /// A file port's object that a safe point's collection, or one
        /// asked for at a call, finds dead is written out by the drain the
        /// entry runs once the collection returns, before the entry does
        /// (#785); the drain's time is part of the record's `after`.
        #[test]
        fn both_collection_entries_drain_before_they_return() {
            use crate::port::Port;

            let fs = crate::vfs::MemoryFs::new();
            let shared = new_shared_heap();
            let gc = RefCell::new(GcController::new(GcMode::Off));
            let mut driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");
            let dead = |path: &str| {
                let port = Port::open_output_file(path, &fs).unwrap();
                port.write_string(path).unwrap();
                shared.borrow_mut().alloc_port(port);
            };
            let text = |path: &str| fs.get_text_file(std::path::Path::new(path));

            dead("/safe-point");
            shared.borrow_mut().request_gc();
            assert!(GcController::safe_point(&gc, &mut driver, |collect| {
                collect(&[&TestRoots::default()]);
            }));
            assert_eq!(text("/safe-point").as_deref(), Some("/safe-point"));

            dead("/at-call");
            assert!(GcController::collect_at_call(
                &gc,
                &mut driver,
                AtCall::Asked(CollectKind::Major),
                |collect| collect(&[&TestRoots::default()]),
            ));
            assert_eq!(text("/at-call").as_deref(), Some("/at-call"));
            let heap = shared.borrow_mut();
            assert_eq!((heap.port_entries(), heap.open_file_ports()), (0, 0));
            // The drain's time is in the record's `after`, and the backend's
            // is added to it.
            let record = unfinished(&heap).expect("a record");
            let (drain, before) = (record.phases.after, record.phases.total());
            assert!(drain > std::time::Duration::ZERO);
            let backend = std::time::Duration::from_millis(5);
            gc.borrow_mut().finish(&heap, backend);
            assert_eq!(heap.last_pause(), before + backend);
        }

        /// F4 (#785): a finalizer allocates nothing. The check's positive
        /// control, a finalizer that allocates.
        #[test]
        #[cfg_attr(
            not(any(debug_assertions, feature = "gc-check")),
            ignore = "needs a check build"
        )]
        #[should_panic(expected = "a finalizer allocated")]
        fn a_finalizer_that_allocates_panics() {
            let shared = new_shared_heap();
            crate::heap::finalize::finalizing(&shared, || {
                shared
                    .borrow_mut()
                    .alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
            });
        }

        /// F4 (#785): a finalizer reaches no poll. The check's positive
        /// control, a finalizer that reaches one.
        #[test]
        #[cfg_attr(
            not(any(debug_assertions, feature = "gc-check")),
            ignore = "needs a check build"
        )]
        #[should_panic(expected = "GC poll inside an AssertNoGc scope")]
        fn a_finalizer_that_reaches_a_poll_panics() {
            let shared = new_shared_heap();
            crate::heap::finalize::finalizing(&shared, || {
                AssertNoGcCount::of(&shared).assert_none_open();
            });
        }

        #[test]
        fn a_holding_extent_with_no_collection_drops_quietly() {
            let shared = new_shared_heap();
            let holder = GcDeferGuard::holding(&shared);
            // A driver taken beneath a holder does not collect: the holder's
            // scope is open.
            let mut driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");
            assert!(!safe_point_that_collects(&shared, &mut driver));
            drop(driver);
            drop(holder);
            assert_eq!(shared.borrow().gc_collections(), 0);
            assert_eq!(shared.borrow().mutator().no_gc_depth(), 0);
        }

        /// What a nested loop allowed to collect (GC_PRD stage 4e) would do
        /// under a holder: the collection itself is direct here, because the
        /// depth check would stop one at a safe point first.
        #[test]
        #[cfg_attr(
            not(any(debug_assertions, feature = "gc-check")),
            ignore = "needs a check build"
        )]
        #[should_panic(expected = "ran inside a GcDeferGuard::holding extent")]
        fn a_collection_inside_a_holding_extent_panics() {
            let shared = new_shared_heap();
            let holder = GcDeferGuard::holding(&shared);
            collect(&mut shared.borrow_mut(), &TestRoots::default());
            drop(holder);
        }

        /// Scopes nest: the depth counts each, the first one opens the
        /// deferral window, and the window closes with the last.
        #[test]
        fn no_gc_scopes_nest_and_share_one_window() {
            let shared = new_shared_heap();
            let depth = || shared.borrow().mutator().no_gc_depth();
            let line = line!() + 1;
            let outer = NoGcScope::enter(&shared);
            let inner = NoGcScope::enter(&shared);
            assert_eq!(depth(), 2);
            // Vectors, charged at each allocation, where a block pair's hole
            // is charged at its refill (5b.4, #1054).
            for i in 0..100 {
                shared
                    .borrow_mut()
                    .alloc_vector_fill(2, TaggedValue::fixnum(i));
            }
            drop(inner);
            assert_eq!(depth(), 1);
            assert_eq!(shared.borrow().deferral_high_water().bytes, 0, "still open");
            drop(outer);
            assert_eq!(depth(), 0);
            let window = shared.borrow().deferral_high_water();
            assert!(window.bytes > 0, "{window:?}");
            assert_eq!(window.site.map(|s| s.line()), Some(line));
        }

        /// Runs in every build: the balance check is an `assert!`, where an
        /// underflow in a release build would wrap the depth and stop
        /// collection for good.
        #[test]
        #[should_panic(expected = "unbalanced GC defer: exit without a matching enter")]
        fn an_unbalanced_defer_exit_panics() {
            crate::Carrier::new().exit_no_gc();
        }

        #[test]
        #[cfg_attr(
            not(any(debug_assertions, feature = "gc-check")),
            ignore = "needs a check build"
        )]
        #[should_panic(expected = "GC poll inside an AssertNoGc scope (1 open)")]
        fn a_poll_inside_an_assert_no_gc_panics() {
            let shared = new_shared_heap();
            let polls = AssertNoGcCount::of(&shared);
            let _window = AssertNoGc::new(&shared);
            polls.assert_none_open();
        }

        /// A collection at a call is a poll site too (#639): it checks for an
        /// open window before it decides whether it may collect, so one
        /// beneath a nested entry's scope, which only posts, panics as well.
        #[test]
        #[cfg_attr(
            not(any(debug_assertions, feature = "gc-check")),
            ignore = "needs a check build"
        )]
        #[should_panic(expected = "GC poll inside an AssertNoGc scope (1 open)")]
        fn a_collection_at_a_call_inside_an_assert_no_gc_panics() {
            let shared = new_shared_heap();
            let gc = RefCell::new(GcController::from_env());
            let mut driver = GcDriver::acquire(&shared).expect("the carrier's driver is free");
            let _nested = NoGcScope::enter(&shared);
            let _window = AssertNoGc::new(&shared);
            GcController::collect_at_call(
                &gc,
                &mut driver,
                AtCall::Asked(CollectKind::Major),
                |collect| {
                    collect(&[&TestRoots::default()]);
                },
            );
        }

        /// And so is the post of a loop with no driver.
        #[test]
        #[cfg_attr(
            not(any(debug_assertions, feature = "gc-check")),
            ignore = "needs a check build"
        )]
        #[should_panic(expected = "GC poll inside an AssertNoGc scope (1 open)")]
        fn a_post_at_a_call_inside_an_assert_no_gc_panics() {
            let shared = new_shared_heap();
            let _window = AssertNoGc::new(&shared);
            GcController::post_at_call(&shared, AtCall::Asked(CollectKind::Major));
        }

        #[test]
        fn assert_no_gc_scopes_nest_and_close() {
            let shared = new_shared_heap();
            let polls = AssertNoGcCount::of(&shared);
            {
                let _outer = AssertNoGc::new(&shared);
                let inner = AssertNoGc::new(&shared);
                // Closing one needs no heap borrow.
                let held = shared.borrow_mut();
                drop(inner);
                drop(held);
            }
            polls.assert_none_open();
        }
    }
}
