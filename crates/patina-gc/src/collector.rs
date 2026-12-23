//! The collector contract (`PRD/GC_PRD.md` §14; 5a.3's PR 5 on #1053):
//! [`Collector`], what a heap's collector implements, and what
//! [`Collector::collect`] is lent: the carriers and threads
//! ([`MutatorSet`]), the roots ([`Roots`]), the embedder's walk state
//! ([`ObjectModel::Walks`]) and the weak registry ([`WeakRegistry`]).
//!
//! Declared here, and implemented by nothing outside a test before 5a.8's
//! `NullGc` (in the conformance suite) and 5a.12c's `MarkRegion<CoreModel>`.
//! Until then core's collector implements core's own crate-private trait
//! (D18 on #1053). [`MarkRegion`](crate::MarkRegion) exists from 5a.6 with
//! an inherent major beside this contract, which only tests instantiate.

use std::fmt;
use std::ops::Range;
use std::ptr::NonNull;

use crate::attrs::GcAttrs;
use crate::config::HeapConfig;
use crate::finalize::FinalRegistry;
use crate::layout::{KindId, ObjectModel};
use crate::mutator::Mutator;
use crate::pin::PinToken;
use crate::reservation::ReserveError;
use crate::roots::Roots;
use crate::stats::GcStats;
use crate::table::HeapTable;
use crate::vm::VirtualMemory;
use crate::word::Address;

/// The kinds of collection (`PRD/GC_PRD.md` §14). Core's `CollectKind`
/// since 5a.3 (D14 on #1053), re-exported there at its old name and path:
/// what a primitive asks for at its call (`Step::Collect`, #639). Every
/// collection is a full one until generations add `Minor` (stage 7); a
/// match on it is where each backend then learns of that.
///
/// Exhaustive on purpose: core and the VM bind it irrefutably
/// (`let CollectKind::Major = kind;`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectionKind {
    /// A full collection: everything unreachable is reclaimed, and every
    /// ephemeron whose key is unreachable is broken. What `(gc)` asks for.
    Major,
}

/// A heap's collector (`PRD/GC_PRD.md` §14): `MarkRegion<CoreModel>` from
/// 5a.12c, and in the conformance suite `NullGc` and the reference
/// collector (5a.8).
///
/// **Receivers** (T2-13a (a) on #1053, the owner's ruling of 2026-12-06):
/// every method but [`Self::collect`] takes `&self`, and the embedder
/// reaches `collect` only from its collection driver (core's `GcDriver`,
/// at `GcController::safe_point` and `collect_at_call`; `PRD/GC_PRD.md`
/// §11.3). By design (5a.3), no signature here names a `RefCell`, a guard
/// type or the embedder's heap.
///
/// **Why `collect` is safe** (Q2 (a) on #1053, the owner's ruling of
/// 2026-12-10; its argument corrected in review). What it is lent is the
/// embedder's to make complete, and an incomplete `roots` frees objects
/// that are still reachable. A freed word is still safe to read through
/// this crate's safe API. The safe methods that reach heap memory at an
/// address or a block ([`Regions::slot`](crate::space::Regions::slot),
/// [`meta`](crate::space::Regions::meta),
/// [`block_meta`](crate::space::Regions::block_meta) and
/// [`entry`](crate::space::Regions::entry)) have two properties:
/// - they check it against a reservation that stays mapped while it is
///   borrowed (only [`Reservation::decommit`](crate::Reservation::decommit),
///   through `&mut`, decommits, and a page never written reads as zero);
/// - they answer a cell valid for any bits.
///
/// The spaces' methods reach heap memory only through them. So a freed and
/// reused word reads as some value, never as undefined memory. The other
/// safe methods that take an address only compare or record it
/// ([`Reservation::contains`](crate::Reservation::contains),
/// [`PinTable::pin`](crate::PinTable::pin) and
/// [`is_pinned`](crate::PinTable::is_pinned),
/// [`PinToken::inert`](crate::PinToken::inert)), ask the system about its
/// page (`vm::page_is_mapped`), or answer a pointer whose use is unsafe
/// ([`Regions::ptr`](crate::space::Regions::ptr)).
///
/// What a wrong `roots` can break is then code that trusts the collector's
/// answers: the embedder's own unsafe code, and the collector's. So an
/// implementation keeps its own marking sound whatever an earlier `roots`
/// held: a word a provider or a drain shows it can name an object an
/// earlier collection freed, whose memory is still the reservation's but
/// whose header and length may be anything. Clauses 8 and 10 hold for a
/// heap whose every collection was lent its complete roots. The embedder
/// keeps the route to `collect` behind its own rules: core's collector is
/// behind `GcController::collect`, which is crate-private and reached only
/// through the public `safe_point` and `collect_at_call`, which take the
/// carrier's `GcDriver` and the roots its backend lends (#624, #702). This
/// paragraph needs a review for any later safe API of this crate that
/// reaches memory at an address without both properties: a space that
/// decommits under a shared borrow (5e), or a reader that answers a typed
/// reference.
///
/// # Safety
///
/// An implementation promises, for the heap it was made for:
///
/// 1. **Order.** Every collection runs §9.9's steps 1–11 (step 4 removed)
///    in that order. A step may be empty; none is reordered.
/// 2. **Roots.** `collect` traces every provider of `roots`, each once,
///    with the [`RootPass`](crate::RootPass) of `kind`, in the view's order
///    ([`Roots::for_each`]), through visitors that keep
///    [`SlotVisitor`](crate::SlotVisitor)'s clauses. It keeps no provider,
///    no visitor it lent one, and nothing it borrowed from `roots`, past the
///    call: a lent provider is valid only for the call (D6 (a)).
/// 3. **The walk state.** The visitor it marks with answers `walks` from
///    `walks()`, and the collector drains it through
///    [`ObjectModel::drain_walks`] whenever its own worklist is empty, until
///    that answers false, before step 2's fixpoint ends. Any other visitor
///    it makes owns a default walk state. (A marking that ignores `walks`
///    loses the embedder's account, not soundness: nothing unsafe reads a
///    walk state.)
/// 4. **Safety, always** (§14's obligations table): it never breaks an
///    ephemeron whose key is live; never queues a reachable registered
///    object or payload; never finalizes or decommits inside `collect`;
///    never calls a host payload off the collecting thread; leaves every
///    ephemeron link word at fixnum 0; and retires every mutator's
///    allocation buffer and drains or drops every mutator's logs. (Before
///    stage 7 there is no log. A carrier's buffer is its word at 0x00,
///    [`Mutator::buffer`], and the rest of its allocation state is the
///    record [`Self::bind_mutator`] made, at 0x50 (Q-N2 (b) on #1053), so
///    the buffers are reached through `mutators`.)
/// 5. **Completeness.** A collection whose [`GcStats::complete`] it
///    reports true broke every ephemeron with an unreachable key and queued
///    every unreachable registered object and payload.
/// 6. **Host edges.** Each edge its visitors are shown by
///    [`SlotVisitor::host`](crate::SlotVisitor::host) is traced through the
///    embedder's payload trace, on the collecting thread, inside step 2's
///    one fixpoint.
/// 7. **The mutators.** Through `mutators`, and through every `&Mutator` a
///    method is passed, it writes only the [`Mutator`]'s cell and atomic
///    words, and it keeps no reference to one past the call.
///    [`Self::bind_mutator`] and [`Self::unbind_mutator`] alone write the
///    plain words (`meta_bias`, the record at 0x50), on a `Mutator` not
///    shared (D7 (a)).
/// 8. **Allocation.** `alloc_slow`, `try_alloc` and `alloc_old` never
///    collect. Each answers memory of at least `bytes` bytes, aligned to the
///    heap's granule, that no live object occupies.
/// 9. **Attributes and pins.** [`Self::attrs`] answers the same value for
///    the collector's life. While a token [`Self::pin`] answered lives, its
///    object, while it is reachable, stays at its address: a pin keeps an
///    object in place, not alive. A collector whose `attrs().can_pin` is
///    false moves no object (`can_move` is false) and answers
///    [`PinToken::inert`].
/// 10. **Liveness answers.** `is_live` and `forwarded` answer truly, under
///     the conditions their callers keep.
///
/// An implementation without `unsafe` fails the build:
///
/// ```compile_fail,E0200
/// # use std::ptr::NonNull;
/// # use patina_gc::{Address, AllocKind, CollectionKind, Collector, GcAttrs, GcStats, HeapConfig,
/// #     HeapError, Mutator, MutatorSet, Oom, PinToken, Roots, VirtualMemory, WeakRegistry};
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// pub struct Gc;
/// impl Collector<Model> for Gc {
///     fn new(_: &HeapConfig, _: Box<dyn VirtualMemory>) -> Result<Self, HeapError> { Ok(Gc) }
///     fn attrs(&self) -> GcAttrs { GcAttrs::ARENA }
///     fn bind_mutator(&self, _: &mut Mutator) {}
///     fn unbind_mutator(&self, _: &mut Mutator) {}
///     fn alloc_slow(&self, _: &Mutator, _: usize, _: AllocKind) -> NonNull<u8> { unimplemented!() }
///     fn try_alloc(&self, _: &Mutator, _: usize, _: AllocKind) -> Result<NonNull<u8>, Oom> { unimplemented!() }
///     fn alloc_old(&self, _: &Mutator, _: usize, _: AllocKind) -> NonNull<u8> { unimplemented!() }
///     unsafe fn log_slow(&self, _: &Mutator, _: Address) {}
///     unsafe fn log_range(&self, _: &Mutator, _: Address, _: usize, _: usize) {}
///     unsafe fn identity_hash(&self, _: &Mutator, _: Address) -> u64 { 0 }
///     unsafe fn pin(&self, obj: Address) -> PinToken { PinToken::inert(obj) }
///     unsafe fn is_live(&self, _: Address) -> bool { true }
///     unsafe fn forwarded(&self, _: Address) -> Option<Address> { None }
///     fn requested(&self, _: &Mutator) -> Option<CollectionKind> { None }
///     fn collect(&mut self, _: CollectionKind, _: &mut MutatorSet, _: &Roots<'_, Model>,
///                _: &mut (), _: &mut WeakRegistry<Model>) -> GcStats { GcStats::default() }
/// }
/// ```
///
/// Its twin, the same `unsafe impl`, compiles:
///
/// ```
/// # use std::ptr::NonNull;
/// # use patina_gc::{Address, AllocKind, CollectionKind, Collector, GcAttrs, GcStats, HeapConfig,
/// #     HeapError, Mutator, MutatorSet, Oom, PinToken, Roots, VirtualMemory, WeakRegistry};
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// pub struct Gc;
/// // SAFETY: only for the test. It allocates nothing, traces nothing, and
/// // collects nothing, so it frees nothing.
/// unsafe impl Collector<Model> for Gc {
///     fn new(_: &HeapConfig, _: Box<dyn VirtualMemory>) -> Result<Self, HeapError> { Ok(Gc) }
///     fn attrs(&self) -> GcAttrs { GcAttrs::ARENA }
///     fn bind_mutator(&self, _: &mut Mutator) {}
///     fn unbind_mutator(&self, _: &mut Mutator) {}
///     fn alloc_slow(&self, _: &Mutator, _: usize, _: AllocKind) -> NonNull<u8> { unimplemented!() }
///     fn try_alloc(&self, _: &Mutator, _: usize, _: AllocKind) -> Result<NonNull<u8>, Oom> { unimplemented!() }
///     fn alloc_old(&self, _: &Mutator, _: usize, _: AllocKind) -> NonNull<u8> { unimplemented!() }
///     unsafe fn log_slow(&self, _: &Mutator, _: Address) {}
///     unsafe fn log_range(&self, _: &Mutator, _: Address, _: usize, _: usize) {}
///     unsafe fn identity_hash(&self, _: &Mutator, _: Address) -> u64 { 0 }
///     unsafe fn pin(&self, obj: Address) -> PinToken { PinToken::inert(obj) }
///     unsafe fn is_live(&self, _: Address) -> bool { true }
///     unsafe fn forwarded(&self, _: Address) -> Option<Address> { None }
///     fn requested(&self, _: &Mutator) -> Option<CollectionKind> { None }
///     fn collect(&mut self, _: CollectionKind, _: &mut MutatorSet, _: &Roots<'_, Model>,
///                _: &mut (), _: &mut WeakRegistry<Model>) -> GcStats { GcStats::default() }
/// }
/// ```
///
/// `collect` through a shared reference fails the build (T2-13a (a)):
///
/// ```compile_fail,E0596
/// # use patina_gc::{CollectionKind, Collector, MutatorSet, Roots, WeakRegistry};
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// pub fn collect<C: Collector<Model>>(c: &C, m: &mut MutatorSet, r: &Roots<'_, Model>,
///                                     w: &mut (), weak: &mut WeakRegistry<Model>) {
///     let _ = c.collect(CollectionKind::Major, m, r, w, weak);
/// }
/// ```
///
/// Its twin, the same text but for `c: &mut C`, compiles:
///
/// ```
/// # use patina_gc::{CollectionKind, Collector, MutatorSet, Roots, WeakRegistry};
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// pub fn collect<C: Collector<Model>>(c: &mut C, m: &mut MutatorSet, r: &Roots<'_, Model>,
///                                     w: &mut (), weak: &mut WeakRegistry<Model>) {
///     let _ = c.collect(CollectionKind::Major, m, r, w, weak);
/// }
/// ```
pub unsafe trait Collector<M: ObjectModel>: Sized + 'static {
    /// Make the collector of one heap, configured by `config`, reserving
    /// its address space through `vm`. Fails where the reservation does.
    fn new(config: &HeapConfig, vm: Box<dyn VirtualMemory>) -> Result<Self, HeapError>;

    /// What the collector asks of the code that runs against it (§9): fixed
    /// for its life (the ninth clause). The JIT reads it, and
    /// `install_code` refuses a body compiled against other attributes.
    fn attrs(&self) -> GcAttrs;

    /// Write this collector's per-heap words into `mutator`, a carrier not
    /// yet shared: bind before share (D7 (a) on #1053). The embedder then
    /// shares the carrier and registers it with its [`MutatorSet`].
    fn bind_mutator(&self, mutator: &mut Mutator);

    /// Undo [`Self::bind_mutator`] for a carrier that goes: retire its
    /// buffers and free what binding made for it (its record at word 0x50,
    /// Q-N2 (b) on #1053), so nothing leaks. The embedder unregisters the
    /// carrier from its [`MutatorSet`] first, and calls this through
    /// `&mut`, with nothing else reading it. A carrier may be bound again
    /// afterwards.
    fn unbind_mutator(&self, mutator: &mut Mutator);

    /// Allocate `bytes` for an object of `kind` where `mutator`'s buffer
    /// cannot. Never collects.
    fn alloc_slow(&self, mutator: &Mutator, bytes: usize, kind: AllocKind) -> NonNull<u8>;

    /// Allocate a size the program chose (§8). Never collects; answers
    /// [`Oom`] where the heap cannot.
    fn try_alloc(
        &self,
        mutator: &Mutator,
        bytes: usize,
        kind: AllocKind,
    ) -> Result<NonNull<u8>, Oom>;

    /// Allocate directly in the old space (the NMS), remembered whole.
    /// Never collects.
    fn alloc_old(&self, mutator: &Mutator, bytes: usize, kind: AllocKind) -> NonNull<u8>;

    /// The barrier's slow path: the Rust twin of the inline one.
    ///
    /// # Safety
    ///
    /// `mutator` is bound to this collector, and `granule` is a granule of
    /// an object this collector allocated and has not freed, which the
    /// barrier's fast path found unlogged. Provisional until stage 7 first
    /// calls it.
    unsafe fn log_slow(&self, mutator: &Mutator, granule: Address);

    /// Log a bulk store into the `len` words of `obj` from word `start`.
    ///
    /// # Safety
    ///
    /// `mutator` is bound to this collector; `obj` is an object this
    /// collector allocated and has not freed; and the `len` words from word
    /// `start` lie within it. Provisional until stage 7 first calls it.
    unsafe fn log_range(&self, mutator: &Mutator, obj: Address, start: usize, len: usize);

    /// `obj`'s identity hash, fixed for its life: the form
    /// [`Regions::identity_hash`](crate::space::Regions::identity_hash) gives it
    /// (O1 (a) on #1055), carried by the copy once stage 8 moves objects.
    /// Core's safe wrapper takes a `Value<'gc>`.
    ///
    /// # Safety
    ///
    /// `mutator` is bound to this collector, and `obj` is an object this
    /// collector allocated and has not freed.
    unsafe fn identity_hash(&self, mutator: &Mutator, obj: Address) -> u64;

    /// Keep `obj` at its address while the token lives (the ninth clause).
    ///
    /// # Safety
    ///
    /// `obj` is an object this collector allocated and has not freed; the
    /// caller uses its address outside the heap only while the token lives;
    /// and the caller keeps `obj` reachable while it uses the address (a
    /// root does that, as core's `Owned` handle does for a buffer,
    /// `PRD/FFI_DESIGN.md`): a pin keeps an object in place, not alive.
    /// Provisional until stage 8 first pins.
    unsafe fn pin(&self, obj: Address) -> PinToken;

    /// Whether `obj` survived the current collection's marking, or, between
    /// collections, the last one. The immortal space (primitives and their
    /// descriptors, canonical boxes, core syntax) answers true.
    ///
    /// # Safety
    ///
    /// `obj` is the address of an object this collector allocated and had
    /// not freed when the current collection began, or, between collections,
    /// has not freed: what a weak table holds. Provisional until the
    /// first impl. `MarkRegion` has no answer here yet: inside its major
    /// the marker reads liveness from the marks (crate-private; step 7
    /// classifies the finalization registry by it), where no caller of
    /// this method can reach; between collections an object allocated
    /// since the last one has an unmarked start byte, so the answer needs
    /// the allocator's state, which Q-N2 on #1053 places. 5a.7's plan had
    /// an inherent `MarkRegion::is_live` from the marks, which would have
    /// called such an object dead.
    unsafe fn is_live(&self, obj: Address) -> bool;

    /// `obj`'s new address, once a collection that moves has moved it,
    /// inside that collection; `None` otherwise.
    ///
    /// # Safety
    ///
    /// As [`Self::is_live`]'s. Provisional until stage 8 first moves.
    unsafe fn forwarded(&self, obj: Address) -> Option<Address>;

    /// The collection this collector asks for, if any, read from
    /// `mutator`'s posted events.
    fn requested(&self, mutator: &Mutator) -> Option<CollectionKind>;

    /// Collect (`PRD/GC_PRD.md` §9.9, §14). The driver lends:
    /// - `mutators`, every carrier and thread to retire, drain or reset;
    /// - `roots`, a view made for this collection, which it has asked
    ///   [`Roots::ready`] (it waits for a later safe point otherwise) and
    ///   lends at once, with nothing registered in between, and whose copy
    ///   of the registered providers it drops after this returns;
    /// - `walks`, the walk state made for this marking (core's
    ///   `TreeWalks::marking`), which it reads afterwards: core settles its
    ///   frame account from it (#991) after this returns and before it
    ///   drops `roots`, the order core's own driver keeps (Q1 (A) on #1053,
    ///   the owner's ruling of 2026-12-10);
    /// - `weak`, the heap's weak registry, lending the payload table if the
    ///   embedder has one (the sixth clause traces through it).
    ///
    /// The one `&mut self` method (T2-13a (a)). Under `threaded`, stage 6's
    /// text adds `M::Walks: Send`; parallel marking may later add provided
    /// `WalkState` methods to fork and join the state.
    fn collect(
        &mut self,
        kind: CollectionKind,
        mutators: &mut MutatorSet,
        roots: &Roots<'_, M>,
        walks: &mut M::Walks,
        weak: &mut WeakRegistry<'_, M>,
    ) -> GcStats;

    /// Reserved for guardians (`PRD/GC_PRD.md` §2, decision 11; D16 on
    /// #1053): register `obj` with representative `rep`, the same address
    /// where the object is its own. The default panics, so that a collector
    /// that has not learned guardians cannot drop one silently.
    ///
    /// # Safety
    ///
    /// `mutator` is bound to this collector, and `obj` and `rep` are objects
    /// it allocated and has not freed. Provisional until stage 7.
    unsafe fn guard(&self, mutator: &Mutator, obj: Address, rep: Address) {
        let _ = (mutator, obj, rep);
        unimplemented!("guardians come at stage 7 or later (PRD/GC_PRD.md §2, decision 11)")
    }
}

/// The heap's carriers and green threads, lent to [`Collector::collect`]
/// (`PRD/GC_PRD.md` §14): one [`Mutator`] under M:1, two in the
/// two-mutator lane, N later.
///
/// A registry, not an owner (D7 (a) on #1053). Each `Mutator` lives in its
/// carrier, which the heap and the machines share (core's pinned
/// `Carrier`), so the set holds its address and yields `&Mutator`. What a
/// collector writes through it is the `Mutator`'s cell and atomic words
/// ([`Collector`]'s seventh clause).
///
/// Declared at 5a.3. The heap holds one beside its collector from 5a.12c,
/// so the driver lends both at once.
pub struct MutatorSet {
    mutators: HeapTable<Vec<NonNull<Mutator>>>,
    /// Every rooted green thread: none before stage 9, which adds them.
    threads: Vec<ThreadGcState>,
}

impl MutatorSet {
    /// A set with no carrier and no thread.
    pub fn new() -> Self {
        Self {
            mutators: HeapTable::new(Vec::new()),
            threads: Vec::new(),
        }
    }

    /// Register `mutator`, which [`Self::mutators`] then yields, after the
    /// ones registered before it.
    ///
    /// # Safety
    ///
    /// - `mutator` points at a live [`Mutator`], and carries provenance
    ///   over the whole of it: it was derived from a reference to the
    ///   `Mutator`, or to a value that holds it.
    /// - From the registration until the last use of what the set's last
    ///   call of [`Self::mutators`] yields (a registration lasts as long as
    ///   the set, since nothing unregisters before stage 9), the `Mutator`
    ///   stays alive and at that address, and nothing makes a reference to
    ///   it that claims unique access: no `&mut Mutator`, and no `&mut` to
    ///   an `Unpin` value that holds it. So bind it
    ///   ([`Collector::bind_mutator`]) before you register it.
    ///
    /// Core's `Carrier` is pinned in an `Rc` and `!Unpin` (#1096). Its
    /// `drop`, under the drop glue's `&mut Carrier`, must come after the
    /// last use of what the set yields (5a.12c orders the heap's fields so).
    /// That a `&mut` to a `!Unpin` type claims no unique access is what the
    /// compiler and Miri do today, as [`Mutator::post_remote_at`] says.
    ///
    /// # Panics
    ///
    /// If `mutator` is registered already.
    ///
    /// A call outside `unsafe` fails the build (D7 (a)):
    ///
    /// ```compile_fail,E0133
    /// use std::ptr::NonNull;
    /// use patina_gc::{Mutator, MutatorSet};
    /// let mutator = Mutator::new();
    /// let mut set = MutatorSet::new();
    /// set.register(NonNull::from(&mutator));
    /// assert_eq!(set.mutators().count(), 1);
    /// ```
    ///
    /// Its twin, the same call in an `unsafe` block, compiles and runs:
    ///
    /// ```
    /// use std::ptr::NonNull;
    /// use patina_gc::{Mutator, MutatorSet};
    /// let mutator = Mutator::new();
    /// let mut set = MutatorSet::new();
    /// // SAFETY: the `Mutator` is a local that outlives the set, declared
    /// // after it, and nothing borrows it mutably; the pointer comes from a
    /// // reference to the whole of it.
    /// unsafe { set.register(NonNull::from(&mutator)) };
    /// assert_eq!(set.mutators().count(), 1);
    /// ```
    pub unsafe fn register(&self, mutator: NonNull<Mutator>) {
        self.mutators.with_mut(|mutators| {
            assert!(!mutators.contains(&mutator), "a mutator registered twice");
            mutators.push(mutator);
        });
    }

    /// Every registered `Mutator`, in the order of registration, each where
    /// it lives: a collector retires its allocation buffer, drains (minor)
    /// or drops (major) its store buffer, range entries and remember-whole
    /// list, and resets its deferral high-water counters.
    pub fn mutators(&mut self) -> impl Iterator<Item = &Mutator> + '_ {
        self.mutators.get_mut().iter().map(|mutator| {
            // SAFETY: `register`'s contract: the `Mutator` is alive and at
            // this address, and nothing claims unique access to it, until
            // the last use of what this call yields. The pointer carries
            // provenance over the whole `Mutator`, and the reference lives
            // no longer than this set's exclusive borrow.
            unsafe { mutator.as_ref() }
        })
    }

    /// Every rooted green thread, for the collector to retire: empty until
    /// stage 9. A thread's watermark is read and re-installed by the root
    /// provider that owns its frames, from the machine's own record, which
    /// the machine lends in [`Roots`]. This is the collector's view, for
    /// retiring and `ran_since_gc`. Stage 7 (watermarks) and stage 9 (green
    /// threads) fix the route (D6 (a)'s fifth condition on #1053).
    pub fn threads(&mut self) -> impl Iterator<Item = &mut ThreadGcState> + '_ {
        self.threads.iter_mut()
    }
}

impl Default for MutatorSet {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for MutatorSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let registered = self.mutators.with(Vec::len);
        write!(f, "MutatorSet({registered} registered)")
    }
}

/// A green thread's collection state (`PRD/GC_PRD.md` §14): whether it ran
/// since the last collection, its stack's watermark (a byte offset), and
/// its stack. Nothing makes one before stage 9.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadGcState {
    /// Whether the thread ran since the last collection.
    pub ran_since_gc: bool,
    /// The stack's watermark, a byte offset from its base.
    pub watermark: usize,
    /// The thread's register stack.
    pub stack: Range<Address>,
}

/// What a collector allocates, by its layout's kind (D15 on #1053). Nothing
/// allocates through the contract before `MarkRegion` implements it, which
/// may reshape it; 5a.6's tests allocate through the space itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AllocKind(pub KindId);

/// A program-sized allocation the heap cannot make (`PRD/GC_PRD.md` §8;
/// the `Mutator`'s `status` word reports it to a `Leaf` helper). A
/// placeholder until `MarkRegion` implements the contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Oom {
    /// The bytes asked for.
    pub requested: usize,
}

/// Why a collector could not be made (D15 on #1053). Non-exhaustive.
#[derive(Debug)]
#[non_exhaustive]
pub enum HeapError {
    /// The heap's reservation of address space failed.
    Reserve(ReserveError),
    /// The reservation holds no block once its metadata and block table
    /// are carved from it (5a.6).
    CarveTooSmall,
}

impl fmt::Display for HeapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reserve(_) => f.write_str("the heap's reservation of address space failed"),
            Self::CarveTooSmall => {
                f.write_str("the heap's reservation holds no block once its metadata is carved")
            }
        }
    }
}

impl std::error::Error for HeapError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Reserve(error) => Some(error),
            Self::CarveTooSmall => None,
        }
    }
}

impl From<ReserveError> for HeapError {
    fn from(error: ReserveError) -> Self {
        Self::Reserve(error)
    }
}

/// The heap's weak references, ephemerons, host payloads and finalization
/// registry, lent to [`Collector::collect`], of which no collector keeps a
/// copy (`PRD/GC_PRD.md` §14). Non-exhaustive: 5a.7 gives it its fields one
/// PR at a time (D15 on #1053). Ephemerons need no field: an ephemeron's
/// link word chains it while it waits, and the marker holds the rest for
/// one marking.
///
/// Host payloads: the embedder's table, the model's
/// [`ObjectModel::Hosts`], borrowed for `'h`, not owned (Q-W1 (b) on
/// #1053): core keeps its table in an `Rc` that every tree-walker call
/// reads, and lends it for a collection
/// ([`WeakRegistry::with_hosts`]). With none lent, a marking that meets a
/// payload reports itself incomplete.
#[non_exhaustive]
pub struct WeakRegistry<'h, M: ObjectModel> {
    /// The finalization registry, classified at §9.9's step 7 (5a.7's
    /// PR 2).
    pub finals: FinalRegistry,
    /// The payload table lent, if any: traced at step 2, pruned at step 6.
    pub(crate) hosts: Option<&'h mut M::Hosts>,
}

impl<'h, M: ObjectModel> WeakRegistry<'h, M> {
    /// An empty registry, with no payload table lent.
    pub fn new() -> Self {
        Self {
            finals: FinalRegistry::default(),
            hosts: None,
        }
    }

    /// An empty registry lending `hosts`, the embedder's payload table.
    pub fn with_hosts(hosts: &'h mut M::Hosts) -> Self {
        Self {
            finals: FinalRegistry::default(),
            hosts: Some(hosts),
        }
    }

    /// The payload table lent, if any.
    pub fn hosts(&mut self) -> Option<&mut M::Hosts> {
        self.hosts.as_deref_mut()
    }

    /// A registry for one collection: this one's entries, moved into it,
    /// and `hosts` lent. The embedder keeps its registry between
    /// collections and lends its table for each; [`Self::take_back`]
    /// returns the entries once `collect` does.
    pub fn lend_hosts<'t>(&mut self, hosts: &'t mut M::Hosts) -> WeakRegistry<'t, M> {
        WeakRegistry {
            finals: std::mem::take(&mut self.finals),
            hosts: Some(hosts),
        }
    }

    /// Take back the entries [`Self::lend_hosts`] moved into `lent`, with
    /// what the collection did to them, and end the loan.
    pub fn take_back(&mut self, lent: WeakRegistry<'_, M>) {
        self.finals = lent.finals;
    }
}

impl<M: ObjectModel> Default for WeakRegistry<'_, M> {
    fn default() -> Self {
        Self::new()
    }
}

impl<M: ObjectModel> std::fmt::Debug for WeakRegistry<'_, M> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WeakRegistry")
            .field("finals", &self.finals)
            .field("hosts", &self.hosts.is_some())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::HostId;
    use crate::mutator::event;
    use crate::roots::RootSet;
    use crate::slot::HeapSlot;
    use crate::visit::{RootPass, RootProvider, SlotVisitor, WalkState};
    use crate::word::Word;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// [`Walked`]'s walk state: the words queued for its drain, and how
    /// many the drain walked.
    #[derive(Default)]
    struct Counted {
        queue: Vec<Word>,
        drained: usize,
    }

    crate::declare_layouts! {
        model Walked;
        table WALKED;
        walks: Counted;
    }
    // SAFETY: no field declared fixnum, host or link holds a reference, no kind
    // is written after its initialization unless it has a barrier, and no
    // tag names a foreign object but those `foreign_tags:` names.
    unsafe impl crate::LayoutPromise for Walked {}

    impl WalkState<Walked> for Counted {
        fn drain<V: SlotVisitor<Walked> + ?Sized>(visitor: &mut V) -> bool {
            let Some(word) = visitor.walks().queue.pop() else {
                return false;
            };
            visitor.pinned(word);
            visitor.walks().drained += 1;
            true
        }
    }

    /// The stub collector's marker: it records what it is shown, and
    /// answers the walk state its collector was lent.
    struct Marker<'w> {
        walks: &'w mut Counted,
        shown: Vec<Word>,
    }

    // SAFETY: test-only. It stores into no slot, answers the walk state
    // its collector was lent (the second clause), and lends no heap.
    unsafe impl SlotVisitor<Walked> for Marker<'_> {
        fn slot(&mut self, slot: &HeapSlot) {
            self.shown.push(slot.load());
        }
        fn pinned(&mut self, word: Word) {
            self.shown.push(word);
        }
        fn host(&mut self, _: HostId) {
            unreachable!("no host payload is reported here")
        }
        fn ephemeron(&mut self, _: Address, _: &HeapSlot, _: &HeapSlot) {
            unreachable!("no ephemeron is reported here")
        }
        fn walks(&mut self) -> &mut Counted {
            &mut *self.walks
        }
    }

    /// A collector that marks with the walk state it is lent, and allocates
    /// nothing: what it was shown, and how many carriers it was lent.
    #[derive(Default)]
    struct Stub {
        shown: Vec<Word>,
        mutators: usize,
    }

    // SAFETY: only for the test. It allocates nothing, frees nothing, and
    // writes no `Mutator` word; its `collect` traces every provider of the
    // view once, in its order, and drains the lent walk state to a
    // fixpoint, keeping nothing past the call.
    unsafe impl Collector<Walked> for Stub {
        fn new(_: &HeapConfig, _: Box<dyn VirtualMemory>) -> Result<Self, HeapError> {
            Ok(Self::default())
        }
        fn attrs(&self) -> GcAttrs {
            GcAttrs::ARENA
        }
        fn bind_mutator(&self, _: &mut Mutator) {}
        fn unbind_mutator(&self, _: &mut Mutator) {}
        fn alloc_slow(&self, _: &Mutator, _: usize, _: AllocKind) -> NonNull<u8> {
            unimplemented!("the stub allocates nothing")
        }
        fn try_alloc(&self, _: &Mutator, bytes: usize, _: AllocKind) -> Result<NonNull<u8>, Oom> {
            Err(Oom { requested: bytes })
        }
        fn alloc_old(&self, _: &Mutator, _: usize, _: AllocKind) -> NonNull<u8> {
            unimplemented!("the stub allocates nothing")
        }
        unsafe fn log_slow(&self, _: &Mutator, _: Address) {}
        unsafe fn log_range(&self, _: &Mutator, _: Address, _: usize, _: usize) {}
        unsafe fn identity_hash(&self, _: &Mutator, obj: Address) -> u64 {
            obj.get() as u64
        }
        unsafe fn pin(&self, obj: Address) -> PinToken {
            PinToken::inert(obj)
        }
        unsafe fn is_live(&self, _: Address) -> bool {
            true
        }
        unsafe fn forwarded(&self, _: Address) -> Option<Address> {
            None
        }
        fn requested(&self, mutator: &Mutator) -> Option<CollectionKind> {
            mutator.gc_posted().then_some(CollectionKind::Major)
        }
        fn collect(
            &mut self,
            kind: CollectionKind,
            mutators: &mut MutatorSet,
            roots: &Roots<'_, Walked>,
            walks: &mut Counted,
            _weak: &mut WeakRegistry<'_, Walked>,
        ) -> GcStats {
            let pass = match kind {
                CollectionKind::Major => RootPass::Major,
            };
            let mut marker = Marker {
                walks,
                shown: Vec::new(),
            };
            roots.for_each(|provider| provider.trace_roots(pass, &mut marker));
            while Walked::drain_walks(&mut marker) {}
            self.shown = marker.shown;
            self.mutators = mutators.mutators().count();
            GcStats {
                collections: 1,
                ..GcStats::default()
            }
        }
    }

    /// A provider that pins its word, queues another into the visitor's
    /// walk state, and records the pass it was traced for.
    struct Queues {
        pinned: Word,
        queued: Word,
        passes: Rc<RefCell<Vec<RootPass>>>,
    }

    // SAFETY: test-only. It reports the one value it holds, pinned, hands
    // the walk state the other, and keeps nothing of the visitor.
    unsafe impl RootProvider<Walked> for Queues {
        fn trace_roots(&self, pass: RootPass, visitor: &mut dyn SlotVisitor<Walked>) {
            self.passes.borrow_mut().push(pass);
            visitor.pinned(self.pinned);
            visitor.walks().queue.push(self.queued);
        }
    }

    /// The driver's side of `collect` (Q1 (A) on #1053): it asks the view
    /// `ready`, makes the walk state, lends both, and reads the state back.
    /// The stub traces the lent provider, then the registered one, and
    /// drains the state it was lent: only a marking with that state leaves
    /// it drained (a default state's drain leaves this one at zero).
    #[test]
    fn a_collector_traces_lent_then_registered_and_drains_the_walk_state_it_is_lent() {
        let passes = Rc::new(RefCell::new(Vec::new()));
        let lent = Queues {
            pinned: Word::from_raw(0x10),
            queued: Word::from_raw(0x11),
            passes: Rc::clone(&passes),
        };
        let set: Rc<RootSet<Walked>> = Rc::default();
        let _token = set.register(Box::new(Queues {
            pinned: Word::from_raw(0x20),
            queued: Word::from_raw(0x21),
            passes: Rc::clone(&passes),
        }));
        let lent_providers: [&dyn RootProvider<Walked>; 1] = [&lent];
        let roots = Roots::new(&lent_providers, &set);
        assert!(roots.ready());
        let mut walks = Counted::default();
        let mut mutators = MutatorSet::new();
        let mut stub = Stub::default();
        let stats = stub.collect(
            CollectionKind::Major,
            &mut mutators,
            &roots,
            &mut walks,
            &mut WeakRegistry::default(),
        );
        drop(roots);
        assert_eq!(stats.collections, 1);
        assert_eq!(
            &stub.shown[..2],
            [Word::from_raw(0x10), Word::from_raw(0x20)]
        );
        assert_eq!(*passes.borrow(), [RootPass::Major, RootPass::Major]);
        assert_eq!(walks.drained, 2, "the lent walk state was drained");
        assert!(walks.queue.is_empty());
        assert_eq!(stub.shown.len(), 4, "each queued word was walked once");
        assert_eq!(stub.mutators, 0);
    }

    /// `guard`'s default panics: a collector that has not learned guardians
    /// cannot drop one silently.
    #[test]
    #[should_panic(expected = "guardians come at stage 7")]
    fn guard_default_panics() {
        let stub = Stub::default();
        let mutator = Mutator::new();
        let obj = Address::new(0x100);
        // SAFETY: test-only. The stub reads nothing at the address, and its
        // `guard` is the default, which panics before reading anything.
        unsafe { stub.guard(&mutator, obj, obj) };
    }

    /// A set yields each `Mutator` registered, bound first, where it lives,
    /// in the order of registration (the Miri witness of `register` and
    /// `mutators`).
    #[test]
    fn a_mutator_set_yields_each_registered_mutator_where_it_lives_in_order() {
        let stub = Stub::default();
        let mut first = Mutator::new();
        let mut second = Mutator::new();
        stub.bind_mutator(&mut first);
        stub.bind_mutator(&mut second);
        second.post(event::GC_MAJOR);
        let mut set = MutatorSet::new();
        // SAFETY: both are locals that outlive the set, declared after
        // them, bound before they are registered, and never borrowed
        // mutably again; each pointer comes from a reference to the whole.
        unsafe {
            set.register(NonNull::from(&first));
            set.register(NonNull::from(&second));
        }
        let seen: Vec<&Mutator> = set.mutators().collect();
        assert_eq!(seen.len(), 2);
        assert!(std::ptr::eq(seen[0], &first));
        assert!(std::ptr::eq(seen[1], &second));
        assert!(!seen[0].gc_posted());
        assert!(seen[1].gc_posted());
        assert_eq!(stub.requested(seen[1]), Some(CollectionKind::Major));
        assert_eq!(set.threads().count(), 0);
        assert_eq!(format!("{set:?}"), "MutatorSet(2 registered)");
    }

    /// A post through the registered pointer, as a remote poster makes one,
    /// is seen through the reference the set yields.
    #[test]
    fn a_post_through_a_registered_pointer_is_seen_through_the_set() {
        let mutator = Mutator::new();
        let mut set = MutatorSet::new();
        let pointer = NonNull::from(&mutator);
        // SAFETY: the `Mutator` is a local that outlives the set, and is
        // never borrowed mutably; the pointer comes from a reference to the
        // whole of it.
        unsafe { set.register(pointer) };
        // SAFETY: as above: it is live for the call, and nothing claims
        // unique access to it.
        let before = unsafe { Mutator::post_remote_at(pointer.as_ptr(), event::SIGNAL) };
        assert_eq!(before, 0);
        let seen: Vec<&Mutator> = set.mutators().collect();
        assert!(seen[0].poll_due());
        assert!(seen[0].take_signal_restoring(Mutator::NO_LIMIT));
        assert!(!mutator.poll_due());
    }

    /// A `Mutator` registered twice would have its buffer retired twice.
    #[test]
    #[should_panic(expected = "a mutator registered twice")]
    fn registering_a_mutator_twice_panics() {
        let mutator = Mutator::new();
        let set = MutatorSet::new();
        // SAFETY: the `Mutator` is a local that outlives the set, and is
        // never borrowed mutably; the pointer comes from a reference to the
        // whole of it.
        unsafe {
            set.register(NonNull::from(&mutator));
            set.register(NonNull::from(&mutator));
        }
    }

    /// The placeholders make and report what they say.
    #[test]
    fn the_placeholders_construct_and_report() {
        let error = HeapError::from(ReserveError::Misplaced { size: 1, base: 2 });
        assert_eq!(
            error.to_string(),
            "the heap's reservation of address space failed"
        );
        let source = std::error::Error::source(&error).expect("a reservation's error");
        assert!(matches!(
            source.downcast_ref::<ReserveError>(),
            Some(ReserveError::Misplaced { size: 1, base: 2 })
        ));
        assert_eq!(Oom { requested: 8 }.requested, 8);
        assert_eq!(AllocKind(KindId::new(3)).0.index(), 3);
        assert_eq!(
            WeakRegistry::<Walked>::default().finals.counts(),
            crate::finalize::FinalCounts::default()
        );
        assert_eq!(format!("{:?}", CollectionKind::Major), "Major");
    }
}
