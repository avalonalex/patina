//! `MarkRegion<M>`, the production collector's type (`PRD/GC_PRD.md` §9,
//! §14; GC stage 5a.6, #1053): the small-object, non-moving and immortal
//! spaces (5c.1, #1055) and a major collection over them, by the marker
//! (`space::marker`).
//!
//! **What it is now.** An inherent [`MarkRegion::major`], not yet an
//! `unsafe impl Collector` (decision 12 of 5a.6's plan on #1053). The
//! contract's sixth clause traces each host edge inside one fixpoint, and
//! its fourth retires every mutator's buffer through the [`MutatorSet`]. The
//! second is in place: each carrier is bound by
//! [`MarkRegion::bind_mutator`], its record at word 0x50 (Q-N2 (b) on
//! #1053), and `major` retires every carrier of the set it is lent. The
//! first is in place since 5a.7's PR 3: the payload table is the model's
//! ([`ObjectModel::Hosts`]), lent through the [`WeakRegistry`], which
//! borrows it (Q-W1 (b) on #1053). With a table lent, a marking can be
//! complete ([`MarkStats::is_complete`]); with none, it cannot trace a
//! payload's edges, nor learn which payloads died, and reports itself
//! incomplete ([`GcStats::complete`]). Only tests instantiate it before
//! core's heap moves onto it at 5a.12c.
//!
//! **A major's order** is §9.9's, steps 1 to 11 with step 4 removed
//! ([`STEPS`]), after the steps before marking (§9.1): retire every buffer,
//! finish what is left of the last major's sweep and flip
//! ([`Spaces::begin_major`]), drop the
//! logs (none before stage 7), then trace the roots, each provider once,
//! lent ones first ([`Roots::for_each`]). Check and test builds record the
//! steps as they run, so a test holds the order to §9.9's, the hook 5a.8's
//! conformance suite takes.
//!
//! [`MutatorSet`]: crate::MutatorSet

use std::marker::PhantomData;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use crate::budget::{HEAP_RESERVATION_FLOOR, MemoryLimits};
use crate::collector::{HeapError, MutatorSet, WeakRegistry};
use crate::config::HeapConfig;
use crate::finalize::FinalRegistry;
use crate::layout::{GRANULE, HeaderRule, KindId, ObjectModel};
use crate::meta::STATE;
use crate::mutator::Mutator;
use crate::reservation::Reservation;
use crate::roots::Roots;
use crate::space::blocks::{BlockIndex, MEDIUM_MAX, block_state, space_id};
use crate::space::los::{LargeCounts, LargeSwept};
use crate::space::mark::{HEADER_LOW, Refusal};
use crate::space::marker::{KINDS, KindMarks, MarkCounts, Marker};
use crate::space::sos::{BumpBuffer, LocalAllocator, Spaces};
use crate::stats::{GcStats, PauseWork, PhaseTimes};
use crate::visit::RootPass;
use crate::vm::VirtualMemory;
use crate::weak::HostTable;
use crate::word::{Address, Word};

/// A step of §9.9's epilogue, by its number there; step 4 was removed
/// (row 11's ruling of 2026-11-28 on #782), and its number is kept.
/// Non-exhaustive: an embedder's own steps may join (Q-N3 on #1053).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
#[non_exhaustive]
pub enum EpilogueStep {
    /// 1. Trace to completion: the marker's drain.
    Trace = 1,
    /// 2. The one fixpoint of host payloads and ephemerons: the datums of
    ///    the ephemerons whose key was marked since they were chained, and
    ///    the edges of the host payloads the marking met, each payload
    ///    once, traced until none is left (`Marker::fixpoint`).
    Fixpoint = 2,
    /// 3. Break the ephemerons still waiting, whose key is dead: key and
    ///    datum `BWP`, link fixnum 0.
    BreakEphemerons = 3,
    /// 5. Weak-key tables and weak inline-cache entries: the embedder's
    ///    ([`EmbedderSteps::weak_tables`]).
    WeakTables = 5,
    /// 6. Prune the embedder's weak tables: the host payload table, where
    ///    one is lent, queues each payload whose owner died, and they join
    ///    the registry's queue as
    ///    [`FinalKind::HostPayload`](crate::FinalKind::HostPayload); then
    ///    the embedder's own tables ([`EmbedderSteps::prune_tables`]).
    PruneTables = 6,
    /// 7. Classify the finalization registry ([`WeakRegistry::finals`]):
    ///    an entry whose object is dead is queued, a young live one aged;
    ///    nothing is drained inside the collection (the `Collector`
    ///    contract's clause 4).
    Finalization = 7,
    /// 8. Code release: the embedder's ([`EmbedderSteps::release_code`]).
    CodeRelease = 8,
    /// 9. Queue the post-pause work: the block classification, the
    ///    catch-up sweep and the decommit, which the flip queued, and the
    ///    embedder runs in slices once the world is released ([`MarkRegion::sweep_slice`];
    ///    5e.5, #1057). What stays in the pause is the large objects' sweep,
    ///    whose cost is the runs', and in check builds the quarantine of
    ///    what the major freed ([`Spaces::quarantine`]) and the poisoning of
    ///    every free granule ([`Spaces::poison_free`]) (5b.1, #1054), which
    ///    must see the heap before the program allocates.
    PostPause = 9,
    /// 10. Statistics: [`MarkStats`], L being the marked bytes.
    Statistics = 10,
    /// 11. Release the world: `major` returns.
    Release = 11,
}

/// §9.9's epilogue, in its order: what every major runs (the contract's
/// first clause).
pub const STEPS: [EpilogueStep; 10] = [
    EpilogueStep::Trace,
    EpilogueStep::Fixpoint,
    EpilogueStep::BreakEphemerons,
    EpilogueStep::WeakTables,
    EpilogueStep::PruneTables,
    EpilogueStep::Finalization,
    EpilogueStep::CodeRelease,
    EpilogueStep::PostPause,
    EpilogueStep::Statistics,
    EpilogueStep::Release,
];

/// The epilogue steps the embedder owns (§9.9's 5, 6 and 8), which a
/// major runs in their place in [`STEPS`], once marking, the ephemerons'
/// break included, is final (Q-N3 (ii) on #1053, the owner's ruling of
/// 2026-12-15): one trait, a method per step, lent to the major as the
/// payload table is, and statically dispatched. Each method is given
/// `live`, which answers whether a word's object survived this major: true
/// for an immediate, and for a word validation refuses, which the major
/// counts ([`MarkStats::embedder_refused`]) and which makes it incomplete,
/// since the entry it kept may be dead. Every method does nothing by
/// default, and `()` lends none.
///
/// A method runs inside the pause, under whatever borrow the embedder lent
/// the major with: it must not run the program, nor allocate in the
/// collector's spaces. A wrong answer of its own keeps or drops an entry
/// of the embedder's tables, never anything of the collector's, so the
/// trait is safe.
///
/// 5a.12c's: hidden with the major it is lent to
/// ([`MarkRegion::major_with_steps`]), until the `Collector` impl gives
/// `collect` its surface (Q-N2 on #1053). Core's (5a.12c) decides the VM's
/// code release at step 8 and leaves only the bodies' drop to the VM's
/// drain after `collect` (the owner's ruling of 2026-12-16 on #1141;
/// `docs/GC_DESIGN.md` §4.6).
#[doc(hidden)]
pub trait EmbedderSteps<M: ObjectModel> {
    /// Step 5: drop the entries of weak-key tables and weak inline caches
    /// whose object `live` answers dead.
    fn weak_tables(&mut self, live: &mut dyn FnMut(Word) -> bool) {
        let _ = live;
    }

    /// Step 6, after the lent payload table's prune: prune the embedder's
    /// own tables, queueing into `finals` what their drain finalizes (core's
    /// host payloads, by [`FinalRegistry::queue_found`]).
    fn prune_tables(&mut self, live: &mut dyn FnMut(Word) -> bool, finals: &mut FinalRegistry) {
        let _ = (live, finals);
    }

    /// Step 8: release the code whose descriptors `live` answers dead.
    fn release_code(&mut self, live: &mut dyn FnMut(Word) -> bool) {
        let _ = live;
    }
}

impl<M: ObjectModel> EmbedderSteps<M> for () {}

/// What the marker counted in the last major. Beside [`GcStats`], which counts the
/// objects by the groups the arenas had until 5e.3 (#1057).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkStats {
    /// The marker's counts.
    pub counts: MarkCounts,
    /// L (§9.9 step 10): the marked bytes, the marked granules × 16.
    pub marked_bytes: u64,
    /// The block entries the major read as it started, to finish the last
    /// one's sweep: 0 where the slices since had ([`MarkRegion::sweep_slice`]).
    pub blocks_left: u32,
    /// The words the root providers reported.
    pub root_words: u64,
    /// The large-object space after its sweep (5d.1, #1056).
    pub large: LargeCounts,
    /// What that sweep freed.
    pub large_swept: LargeSwept,
    /// Whether a payload table was lent, which step 2 traced through and
    /// step 6 pruned: the [`WeakRegistry`] lent one.
    pub hosts_pruned: bool,
    /// Host payloads step 6 queued, whose owner died.
    pub hosts_queued: u64,
    /// Host payloads whose owner's word validation refused, kept.
    pub hosts_refused: u64,
    /// Finalization entries step 7 queued.
    pub finals_queued: u64,
    /// Finalization entries whose word validation refused, kept registered.
    pub finals_refused: u64,
    /// Words the embedder's steps asked about that validation refused,
    /// answered live ([`EmbedderSteps`]).
    pub embedder_refused: u64,
}

impl MarkStats {
    /// Whether the marking it counts was complete (the `Collector`
    /// contract's clause 5): a payload table was lent, without which a
    /// payload whose owner died goes unqueued, no host payload went
    /// untraced, and no word was taken as live for want of a judgment, an
    /// ephemeron reported with slots not its own, a key, a registered
    /// object, a payload's owner or a word the embedder's steps asked about
    /// that validation refused. Each of these keeps what may be dead.
    pub fn is_complete(&self) -> bool {
        let c = &self.counts;
        self.hosts_pruned
            && c.hosts_untraced == 0
            && c.strong_ephemerons == 0
            && c.refused_keys == 0
            && self.finals_refused == 0
            && self.hosts_refused == 0
            && self.embedder_refused == 0
    }

    /// The major's work in its pause, as SS3 counts it (5e.5, #1057).
    pub fn work(&self) -> PauseWork {
        PauseWork {
            marked_bytes: self.marked_bytes,
            root_words: self.root_words,
            blocks: u64::from(self.blocks_left)
                + self.counts.rescanned_blocks
                + self.large.objects
                + self.large_swept.freed,
        }
    }
}

/// The committed blocks by class ([`MarkRegion::blocks`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlockCounts {
    /// Those no space holds: classified empty, or given back.
    pub free: u32,
    /// Those classified recyclable.
    pub recyclable: u32,
    /// Those classified full, or retired full.
    pub full: u32,
}

/// The production collector's type over model `M` (the module comment says
/// what it is before the `Collector` impl).
pub struct MarkRegion<M: ObjectModel> {
    spaces: Spaces,
    stats: GcStats,
    last_mark: MarkStats,
    /// What the last major marked, by its kind's index (5c.4, #1055),
    /// boxed: the collector moves with its heap, and a loan of it should
    /// not copy 4 KiB.
    last_kinds: Box<[KindMarks; KINDS]>,
    /// The steps the last major ran, in check and test builds.
    #[cfg(any(test, debug_assertions, feature = "gc-check"))]
    steps_run: Vec<EpilogueStep>,
    model: PhantomData<fn() -> M>,
}

impl<M: ObjectModel> MarkRegion<M> {
    /// The collector of one heap, its address space reserved through `vm`
    /// as core reserves its heap's: what `config`'s limit asks for where `vm`
    /// is lazy, the floor where it commits what it reserves. The limit itself
    /// is the embedder's to hold, which knows what is held outside the heap.
    ///
    /// # Errors
    ///
    /// [`HeapError::Reserve`] where the reservation fails, and
    /// [`HeapError::CarveTooSmall`] where it holds no block once its
    /// metadata is carved.
    pub fn new(config: &HeapConfig, vm: Box<dyn VirtualMemory>) -> Result<Self, HeapError> {
        let wanted = if vm.lazy() {
            config.heap_reservation_in(&MemoryLimits::detect())
        } else {
            HEAP_RESERVATION_FLOOR
        };
        let bytes = |size: u64| usize::try_from(size).unwrap_or(usize::MAX);
        let reservation = Reservation::new_in(vm, bytes(wanted), bytes(HEAP_RESERVATION_FLOOR))?;
        Self::with_reservation(reservation)
    }

    /// The collector over `reservation`, which the tests size themselves.
    ///
    /// # Errors
    ///
    /// [`HeapError::CarveTooSmall`] where the reservation holds no block
    /// once its metadata is carved.
    pub fn with_reservation(reservation: Reservation) -> Result<Self, HeapError> {
        let spaces = Spaces::new(reservation).ok_or(HeapError::CarveTooSmall)?;
        Ok(Self {
            spaces,
            stats: GcStats::default(),
            last_mark: MarkStats::default(),
            last_kinds: Box::new([KindMarks::default(); KINDS]),
            #[cfg(any(test, debug_assertions, feature = "gc-check"))]
            steps_run: Vec::new(),
            model: PhantomData,
        })
    }

    /// Have the heap be generational, or not ([`Spaces::set_generational`]):
    /// before a carrier is bound to it.
    pub fn set_generational(&mut self, on: bool) {
        self.spaces.set_generational(on);
    }

    /// The spaces it collects.
    pub fn spaces(&self) -> &Spaces {
        &self.spaces
    }

    /// Bind `mutator` to this collector ([`Spaces::bind`]): its record at
    /// 0x50, its buffer at 0x00 retired. The contract's `bind_mutator`,
    /// inherent until the `Collector` impl. Bind before share (D7 (a)),
    /// then register the carrier with the [`MutatorSet`] the majors are
    /// lent.
    ///
    /// # Panics
    ///
    /// If `mutator` is bound already.
    pub fn bind_mutator(&self, mutator: &mut Mutator) {
        self.spaces.bind(mutator);
    }

    /// Unbind `mutator` ([`Spaces::unbind`]): its buffers retired, its
    /// record freed (Q-N2 (b) on #1053, so a carrier that goes leaks
    /// nothing). Unregister it from its [`MutatorSet`] first. A carrier
    /// dropped bound frees its record as it drops (`Mutator`'s drop), as
    /// core's does, which its heap cannot unbind (5b.5, #1054).
    ///
    /// # Panics
    ///
    /// If `mutator` is not bound to this collector.
    pub fn unbind_mutator(&self, mutator: &mut Mutator) {
        self.spaces.unbind(mutator);
    }

    /// The first byte of `bytes` new bytes for `mutator`, off its buffer:
    /// `None` where that has no room, or for an object over 256 B, and the
    /// caller goes to [`Self::refill_bound`], whose bytes it charges (5e.4,
    /// #1057). For a carrier its caller knows is bound to this collector,
    /// without the check that it is: core's `cons`, whose heap binds its own
    /// carrier when it is made and never unbinds it (5b.5, #1054).
    ///
    /// # Safety
    ///
    /// `mutator` is bound to this collector ([`Self::bind_mutator`]).
    #[inline(always)]
    pub unsafe fn bump_bound(&self, mutator: &Mutator, bytes: usize) -> Option<NonNull<u8>> {
        if bytes > MEDIUM_MAX {
            return None;
        }
        // SAFETY: the caller's.
        let (buf, _) = unsafe { self.spaces.local_bound(mutator) };
        self.spaces.bump_small(buf, bytes)
    }

    /// [`Self::bump_bound`] for an object that mostly dies before the next
    /// major, in blocks apart from the others' ([`Spaces::alloc_apart`]):
    /// core's VM closures (5c.4, #1055). Past it, [`Self::refill_apart_bound`].
    ///
    /// # Safety
    ///
    /// `mutator` is bound to this collector ([`Self::bind_mutator`]).
    #[inline(always)]
    pub unsafe fn bump_apart_bound(&self, mutator: &Mutator, bytes: usize) -> Option<NonNull<u8>> {
        // SAFETY: the caller's.
        let (_, l) = unsafe { self.spaces.local_bound(mutator) };
        self.spaces.bump_apart(l, bytes)
    }

    /// `bytes` new bytes where [`Self::bump_bound`] had no room for them, of
    /// any size, with the bytes handed out so far, this refill's among them
    /// ([`Self::refilled`]).
    ///
    /// # Safety
    ///
    /// `mutator` is bound to this collector ([`Self::bind_mutator`]).
    ///
    /// # Panics
    ///
    /// As [`Spaces::alloc_slow`] does.
    #[inline]
    pub unsafe fn refill_bound(&self, mutator: &Mutator, bytes: usize) -> (NonNull<u8>, usize) {
        // SAFETY: the caller's.
        let (buf, l) = unsafe { self.spaces.local_bound(mutator) };
        (self.spaces.alloc_slow(buf, l, bytes), l.refilled())
    }

    /// [`Self::refill_bound`] where [`Self::bump_apart_bound`] had none.
    ///
    /// # Safety
    ///
    /// `mutator` is bound to this collector ([`Self::bind_mutator`]).
    #[inline]
    pub unsafe fn refill_apart_bound(
        &self,
        mutator: &Mutator,
        bytes: usize,
    ) -> (NonNull<u8>, usize) {
        // SAFETY: the caller's.
        let (_, l) = unsafe { self.spaces.local_bound(mutator) };
        (self.spaces.apart_slow(l, bytes), l.refilled())
    }

    /// The bytes handed out to `mutator`'s buffers so far
    /// ([`LocalAllocator::refilled`]).
    ///
    /// # Panics
    ///
    /// If `mutator` is not bound here.
    #[inline]
    pub fn refilled(&self, mutator: &Mutator) -> usize {
        self.spaces.local(mutator).1.refilled()
    }

    /// The bytes of those that nothing is allocated in yet
    /// ([`Spaces::room`]).
    ///
    /// # Panics
    ///
    /// If `mutator` is not bound here.
    pub fn room(&self, mutator: &Mutator) -> usize {
        let (buf, l) = self.spaces.local(mutator);
        self.spaces.room(buf, l)
    }

    /// Retire `mutator`'s buffers with no major to follow
    /// ([`Spaces::retire`]), so that every byte handed out is one allocated.
    ///
    /// # Panics
    ///
    /// If `mutator` is not bound here.
    pub fn retire(&self, mutator: &Mutator) {
        let (buf, l) = self.spaces.local(mutator);
        self.spaces.retire(buf, l);
    }

    /// The first byte of `bytes` new bytes for `mutator`, bound to this
    /// collector: the fast path's bump of its buffer, else
    /// [`Spaces::alloc_slow`]. Never collects. The contract's `alloc_slow`
    /// comes with the `Collector` impl.
    ///
    /// # Panics
    ///
    /// If `mutator` is not bound here, or as [`Spaces::alloc_slow`] does.
    #[inline]
    pub fn alloc(&self, mutator: &Mutator, bytes: usize) -> NonNull<u8> {
        let (buf, l) = self.spaces.local(mutator);
        if bytes <= MEDIUM_MAX {
            self.spaces.alloc_small(buf, l, bytes)
        } else {
            self.spaces.alloc_slow(buf, l, bytes)
        }
    }

    /// The first byte of `bytes` new bytes in the non-moving space, for an
    /// object allocated old by `mutator`, bound to this collector
    /// ([`Spaces::alloc_old`]; 5c.1, #1055). The contract's `alloc_old`
    /// comes with the `Collector` impl. Never collects.
    ///
    /// # Panics
    ///
    /// If `mutator` is not bound here, or as [`Spaces::alloc_old`] does.
    #[inline]
    pub fn alloc_old(&self, mutator: &Mutator, bytes: usize) -> NonNull<u8> {
        let (_, l) = self.spaces.local(mutator);
        self.spaces.alloc_old(l, bytes)
    }

    /// [`Self::alloc_old`] for a code descriptor, in the descriptors' own
    /// class of the non-moving space ([`Spaces::alloc_code`]; 5c.6, #1055).
    ///
    /// # Panics
    ///
    /// As [`Self::alloc_old`].
    #[inline]
    pub fn alloc_code(&self, mutator: &Mutator, bytes: usize) -> NonNull<u8> {
        let (_, l) = self.spaces.local(mutator);
        self.spaces.alloc_code(l, bytes)
    }

    /// The first byte of `bytes` new bytes in the immortal space
    /// ([`Spaces::alloc_immortal`]; 5c.1, #1055), for an object the binary
    /// or the program text bounds that references nothing mortal (M1).
    /// Never collects; nothing allocated here is ever freed.
    ///
    /// # Panics
    ///
    /// As [`Spaces::alloc_immortal`] does.
    pub fn alloc_immortal(&self, bytes: usize) -> NonNull<u8> {
        self.spaces.alloc_immortal(bytes)
    }

    /// Whether the last major marked the object `word` names in the
    /// blocks, `Some(true)` for an immortal object, which no major marks
    /// and none frees: `None` where the blocks admit no object at it
    /// ([`Regions::object_at`](crate::space::Regions)). Read right after a major, before anything
    /// allocates: an object allocated since is young and unmarked
    /// ([`STATE_FREE`](crate::meta::STATE_FREE)), and reads as one the
    /// major found dead. Core's sweep asks it of a pair, by which its
    /// tables' passes keep or drop an entry, as the major's own steps ask
    /// the marker (5b.5, #1054).
    pub fn is_marked(&self, word: Word) -> Option<bool> {
        let regions = self.spaces.regions();
        match regions.locate(M::LAYOUT, word) {
            Ok(span) => Some(regions.meta(span.start).load() & STATE == self.spaces.epoch().get()),
            // An immortal object is never marked, and never dead (5c.1).
            Err(Refusal::Immortal) => Some(true),
            Err(Refusal::Other) => None,
        }
    }

    /// Hand `f` the start of every object of `kind`, a headered one, that the
    /// last major marked: the small ones by the small-object and non-moving
    /// blocks' start bytes, then the large ones, by the runs it kept. For an embedder's table whose sweep renumbers its entries: each
    /// live object that names one takes the new number (core's identifiers;
    /// 5c.10, #1055). It reads every such block's metadata, so it is run only
    /// where an entry moved. Read as [`Self::is_marked`] is: right after a
    /// major, before anything allocates.
    pub fn each_marked(&self, kind: KindId, f: &mut dyn FnMut(Address)) {
        let HeaderRule::Typed { code } = M::LAYOUT.kind(kind).header else {
            panic!("each_marked asked of {kind:?}, which has no header to tell it by");
        };
        let regions = self.spaces.regions();
        let (epoch, major) = (self.spaces.epoch().get(), self.spaces.major());
        let of_kind = |start: Address| {
            regions.slot(start).load().raw() & 0xFFFF == u64::from(code) << 8 | HEADER_LOW
        };
        for k in 0..self.spaces.pool().claimed_blocks() {
            let block = BlockIndex::new(k);
            let entry = regions.entry(block);
            // A block the major counted nothing in holds nothing it marked.
            if !space_id::is_swept(entry.space()) || entry.counted_epoch() != major {
                continue;
            }
            let base = regions.block_addr(block).get();
            for (g, meta) in regions.block_meta(block).iter().enumerate() {
                if meta.load() & STATE != epoch {
                    continue;
                }
                let start = Address::new(base + g * GRANULE);
                if of_kind(start) {
                    f(start);
                }
            }
        }
        self.spaces.each_large(|start| {
            if of_kind(start) {
                f(start);
            }
        });
    }

    /// The cumulative statistics: [`GcStats::collections`] and
    /// [`GcStats::complete`], and the phases of the last major: `roots` the
    /// providers' tracing, `mark` the drain and step 2's fixpoint, `weak`
    /// step 3, `sweep` what was left of the last major's sweep, before the
    /// flip, and step 9; `after` is zero, since the slices after the pause
    /// ([`Self::sweep_slice`]) are the embedder's to time. The pause's total also counts the retires, the flip and the
    /// other steps.
    pub fn stats(&self) -> GcStats {
        self.stats
    }

    /// What the last major marked.
    pub fn last_mark(&self) -> MarkStats {
        self.last_mark
    }

    /// One slice of the last major's sweep, after its pause (5e.5, #1057):
    /// blocks classified, then caught up, then free ones decommitted while
    /// more than `keep` bytes of them hold memory ([`Spaces::sweep_slice`]).
    /// Answers whether there is more. The embedder runs one at each poll
    /// until it answers false; what it leaves of the first two, the next
    /// major does in its pause.
    pub fn sweep_slice(&self, keep: usize) -> bool {
        self.spaces.sweep_slice(keep)
    }

    /// All that is left of the last major's sweep, at once, and every empty
    /// block's memory given back but `keep` bytes' of them: an idle
    /// collection's (5e.6, #1057; [`Spaces::sweep_now`]).
    pub fn sweep_now(&self, keep: usize) {
        self.spaces.sweep_now(keep);
    }

    /// The committed blocks by class, the last major's sweep finished first:
    /// for the tests, and for a reading a host asks for. It reads every
    /// block's entry.
    pub fn blocks(&self) -> BlockCounts {
        self.spaces.finish_sweep();
        let regions = self.spaces.regions();
        let mut counts = BlockCounts::default();
        for b in 0..self.spaces.pool().claimed_blocks() {
            let entry = regions.entry(BlockIndex::new(b));
            match (entry.space(), entry.state()) {
                (space_id::NONE, _) => counts.free += 1,
                (_, block_state::RECYCLABLE) => counts.recyclable += 1,
                (_, block_state::FULL) => counts.full += 1,
                _ => {}
            }
        }
        counts
    }

    /// What the last major marked of `kind` (5c.4, #1055), objects and
    /// granules: what an embedder tells the kinds it keeps in the blocks
    /// apart by, core its pairs from its closures. Their sums over the
    /// table are the last major's `marked_objects` and `marked_granules`.
    pub fn last_marked_of(&self, kind: KindId) -> KindMarks {
        self.last_kinds[kind.index()]
    }

    /// The steps the last major ran, in order: check and test builds.
    #[cfg(any(test, debug_assertions, feature = "gc-check"))]
    pub fn steps_run(&self) -> &[EpilogueStep] {
        &self.steps_run
    }

    /// A major collection (the module comment has its order). `mutators`
    /// are every carrier that allocates in this collector's spaces, each
    /// bound to it ([`Self::bind_mutator`]); each one's buffers are
    /// retired (the contract's fourth clause), and allocate afresh after.
    /// `roots` is the view made for this collection, `walks` the walk state
    /// made for this marking, which it drains whenever its own work is
    /// done, and `weak` the heap's registry, whose finalization entries
    /// step 7 classifies and the caller drains after. Answers the
    /// cumulative statistics.
    ///
    /// # Panics
    ///
    /// Where `roots` is not ready ([`Roots::ready`]): a provider could not
    /// report now, and the embedder's driver waits for a later safe point
    /// before it collects.
    ///
    /// Where a carrier of `mutators` is not bound to this collector.
    pub fn major(
        &mut self,
        mutators: &mut MutatorSet,
        roots: &Roots<'_, M>,
        walks: &mut M::Walks,
        weak: &mut WeakRegistry<'_, M>,
    ) -> GcStats {
        let buffers = self.locals(mutators);
        self.major_lent(&buffers, roots, walks, weak, None, &mut ())
    }

    /// Each carrier's buffer and allocator, as the space retires them.
    fn locals<'s>(
        &self,
        mutators: &'s mut MutatorSet,
    ) -> Vec<(&'s BumpBuffer, &'s LocalAllocator)> {
        mutators.mutators().map(|m| self.spaces.local(m)).collect()
    }

    /// [`Self::major`], lending the heap being marked as `heap`, which the
    /// marker lends each root provider in turn ([`SlotVisitor::heap`]), and
    /// the embedder's own epilogue steps as `steps`, which run at 5, 6 and
    /// 8. 5a.12c's: hidden, and outside the contract stage 6 freezes, until
    /// the `Collector` impl gives `collect` its surface.
    ///
    /// # Safety
    ///
    /// `heap` is `None`, or the heap whose objects the roots' words name
    /// (`SlotVisitor`'s third clause): a provider reads an object through
    /// it to know what to report, core's VM each frame's code descriptor
    /// for its register maps (#943), so another heap's answer is a value
    /// not reported, and freed.
    ///
    /// [`SlotVisitor::heap`]: crate::SlotVisitor::heap
    #[doc(hidden)]
    pub unsafe fn major_with_steps(
        &mut self,
        mutators: &mut MutatorSet,
        roots: &Roots<'_, M>,
        walks: &mut M::Walks,
        weak: &mut WeakRegistry<'_, M>,
        heap: Option<&M::Heap>,
        steps: &mut impl EmbedderSteps<M>,
    ) -> GcStats {
        let buffers = self.locals(mutators);
        self.major_lent(&buffers, roots, walks, weak, heap, steps)
    }

    /// A major with what the embedder lends: its heap, its epilogue steps,
    /// either, and the payload table `weak` lends, if any.
    fn major_lent<E: EmbedderSteps<M> + ?Sized>(
        &mut self,
        buffers: &[(&BumpBuffer, &LocalAllocator)],
        roots: &Roots<'_, M>,
        walks: &mut M::Walks,
        weak: &mut WeakRegistry<'_, M>,
        heap: Option<&M::Heap>,
        steps: &mut E,
    ) -> GcStats {
        let WeakRegistry { finals, hosts } = weak;
        let mut hosts = hosts
            .as_deref_mut()
            .map(|table| table as &mut dyn HostTable<M>);
        assert!(
            roots.ready(),
            "MarkRegion::major with roots that are not ready: the driver waits for a later safe point"
        );
        #[cfg(any(test, debug_assertions, feature = "gc-check"))]
        self.steps_run.clear();
        let start = Instant::now();
        // §9.1: retire and drop the write barrier's logs, finish the last
        // sweep, flip.
        let blocks_left = self.spaces.begin_major(buffers);
        let flipped = Instant::now();
        let spaces = &self.spaces;
        let mut marker = Marker::<M>::lent(spaces, walks, None, heap);
        roots.for_each(|provider| provider.trace_roots(RootPass::Major, &mut marker));
        let traced = Instant::now();
        let mut stats = MarkStats {
            blocks_left,
            root_words: marker.counts().reported_words,
            ..MarkStats::default()
        };
        // Each step's time, booked to its phase after the loop.
        let mut took = [Duration::ZERO; STEPS.len()];
        for (k, step) in STEPS.into_iter().enumerate() {
            let begun = Instant::now();
            match step {
                EpilogueStep::Trace => marker.drain(),
                EpilogueStep::Fixpoint => marker.fixpoint(hosts.as_deref()),
                EpilogueStep::BreakEphemerons => marker.break_ephemerons(),
                EpilogueStep::Finalization => {
                    let mut refused = 0;
                    stats.finals_queued = finals.classify_major(|word, _, _| {
                        // A word validation refuses is kept, and counted.
                        marker.liveness(word).unwrap_or_else(|| {
                            refused += 1;
                            true
                        })
                    });
                    stats.finals_refused = refused;
                }
                EpilogueStep::PruneTables => {
                    if let Some(table) = hosts.as_deref_mut() {
                        let mut refused = 0;
                        let dead = table.prune(&mut |owner| {
                            // An owner validation refuses is kept, and
                            // counted.
                            marker.liveness(owner).unwrap_or_else(|| {
                                refused += 1;
                                true
                            })
                        });
                        stats.hosts_pruned = true;
                        stats.hosts_queued = dead.len() as u64;
                        stats.hosts_refused = refused;
                        finals.queue_found(&dead);
                    }
                    steps.prune_tables(
                        &mut |word| judged(&marker, word, &mut stats.embedder_refused),
                        finals,
                    );
                }
                EpilogueStep::WeakTables => steps
                    .weak_tables(&mut |word| judged(&marker, word, &mut stats.embedder_refused)),
                EpilogueStep::CodeRelease => steps
                    .release_code(&mut |word| judged(&marker, word, &mut stats.embedder_refused)),
                EpilogueStep::PostPause => {
                    // Check builds hold what this major freed out of reuse
                    // for two collections, before the classification after
                    // the pause counts free granules (5b.1, #1054; §16).
                    #[cfg(any(debug_assertions, feature = "gc-check"))]
                    spaces.quarantine();
                    stats.large_swept = spaces.sweep_large();
                    // Check builds poison every free granule, now that the
                    // marking has stamped what lives and no buffer is
                    // bound (5b.1, #1054; §16).
                    #[cfg(any(debug_assertions, feature = "gc-check"))]
                    spaces.poison_free();
                }
                EpilogueStep::Statistics => {
                    stats.counts = marker.counts();
                    self.last_kinds.copy_from_slice(marker.kind_counts());
                    stats.marked_bytes = stats.counts.marked_granules * GRANULE as u64;
                    stats.large = spaces.large();
                }
                EpilogueStep::Release => spaces.end_major(),
            }
            took[k] = begun.elapsed();
            // Recorded once the step's work is done.
            #[cfg(any(test, debug_assertions, feature = "gc-check"))]
            self.steps_run.push(step);
        }
        let end = Instant::now();
        let time_of = |step: EpilogueStep| {
            let k = STEPS
                .iter()
                .position(|&s| s == step)
                .expect("a step of STEPS");
            took[k]
        };
        self.last_mark = stats;
        self.stats.collections += 1;
        self.stats.complete = stats.is_complete();
        self.stats.last_work = stats.work();
        self.stats.last_pause_micros = (end - start).as_micros();
        // The fixpoint is marking: it drains what the trace left, and traces
        // the host payloads, a tree-walker program's closures among them
        // (5c.5, #1055), so its time is `mark`'s. What the last major's
        // slices left, before the flip, and step 9 are sweep work; the rest
        // of the epilogue only the total's.
        self.stats.last_phases = PhaseTimes {
            roots: traced - flipped,
            mark: time_of(EpilogueStep::Trace) + time_of(EpilogueStep::Fixpoint),
            weak: time_of(EpilogueStep::BreakEphemerons),
            sweep: (flipped - start) + time_of(EpilogueStep::PostPause),
            after: Duration::ZERO,
        };
        self.stats
    }
}

impl<M: ObjectModel> std::fmt::Debug for MarkRegion<M> {
    /// Its statistics: the spaces are a reservation's worth of blocks.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MarkRegion")
            .field("stats", &self.stats)
            .field("last_mark", &self.last_mark)
            .finish_non_exhaustive()
    }
}

/// The answer an embedder's step gets about `word`: its liveness, or live
/// where validation refuses it, counted in `refused`.
fn judged<M: ObjectModel>(marker: &Marker<'_, M>, word: Word, refused: &mut u64) -> bool {
    marker.liveness(word).unwrap_or_else(|| {
        *refused += 1;
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finalize::{FinalCounts, FinalKind};
    use crate::meta::STATE;
    use crate::mutator::TestCarrier;
    use crate::roots::RootSet;
    #[cfg(all(unix, not(miri), any(debug_assertions, feature = "gc-check")))]
    use crate::space::blocks::RUN_BLOCKS;
    use crate::space::blocks::{BLOCK, GRANULES_PER_BLOCK};
    use crate::test_model::{
        Ephemeron, HostHandle, Pair, TestModel, Vector, init_headered, init_pair,
    };
    use crate::visit::{RootProvider, SlotVisitor};
    use crate::vm::VecBacked;
    use crate::weak::test_table::TestHosts;
    use crate::word::{Address, BWP, GC_POISON, Word};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    /// The entries noted, by the walk state of [`Tabled`]'s marker: each
    /// call's header length bits and entry word, in the order of the calls.
    #[derive(Default)]
    struct Noted(Vec<(u64, u64)>);

    impl crate::visit::WalkState<Tabled> for Noted {}

    fn note(walks: &mut Noted, header: Word, entry: Word) {
        walks.0.push((header.raw() >> 16, entry.raw() >> 3));
    }

    crate::declare_layouts! {
        model Tabled;
        table TABLED;
        walks: Noted;
        note_entries: note;
        kind Cons = 0 {
            tag: 0b0100,
            fields { car: value, cdr: value }
        }
        kind Named = 1 {
            tag: 0b1111,
            header: 1,
            fields { name: value, entry: entry }
        }
        kind Other = 2 {
            tag: 0b1111,
            header: 2,
            fields { name: value, entry: fixnum }
        }
    }

    // SAFETY: test-only. The entry and fixnum fields hold fixnums, no kind
    // is exempt from the barrier, and none names a length.
    unsafe impl crate::LayoutPromise for Tabled {}

    // SAFETY: test-only. It reports the one word it holds, pinned.
    unsafe impl RootProvider<Tabled> for Word {
        fn trace_roots(&self, _: RootPass, visitor: &mut dyn SlotVisitor<Tabled>) {
            visitor.pinned(*self);
        }
    }

    /// A marked object with an `entry` field has its header and the field's
    /// word handed to the model's function, a dead one's and another kind's
    /// not, and what the object holds is marked beside; and `each_marked`
    /// hands over the starts of exactly the marked objects of the kind asked
    /// for, whose words can be written there (5c.10, #1055).
    #[test]
    fn a_marked_objects_entries_are_noted_and_its_kind_walked() {
        const { assert!(!Named::LAYOUT.is_pointer_free()) };
        let size = 2 << 20;
        let reservation = Reservation::new_in(Box::new(VecBacked), size, size).unwrap();
        let mut gc = MarkRegion::<Tabled>::with_reservation(reservation).unwrap();
        let mut carrier = TestCarrier::new();
        // SAFETY: not registered yet.
        gc.bind_mutator(unsafe { carrier.get_mut() });
        let mut mutators = MutatorSet::new();
        // SAFETY: the carrier stays at its address until it drops, after the
        // set is cleared below; nothing takes `&mut` to it meanwhile.
        unsafe { mutators.register(carrier.ptr()) };
        let write = |words: &[u64], tag: u64| {
            let start = gc.alloc(carrier.get(), words.len() * 8).addr().get();
            for (k, &word) in words.iter().enumerate() {
                let at = Address::new(start + 8 * k);
                gc.spaces().regions().slot(at).store(Word::from_raw(word));
            }
            let word = Word::from_raw(start as u64 | tag);
            (start, gc.spaces().regions().stamped(word).raw())
        };
        let count = if cfg!(miri) { 300 } else { 3000 };
        let (mut list, mut kept) = (0u64, Vec::new());
        // Enough for several blocks, so the walk crosses them.
        for n in 0..count {
            let (_, leaf) = write(&[fixnum(n).raw(), 0], PAIR);
            let object = |code: u64| [n << 16 | code << 8 | 0x81, leaf, fixnum(n).raw(), 0];
            let (start, named) = write(&object(1), OTHER);
            let (_, other) = write(&object(2), OTHER);
            if n % 3 == 0 {
                let (_, tail) = write(&[named, list], PAIR);
                (_, list) = write(&[other, tail], PAIR);
                kept.push((start, n));
            }
        }
        let root = Word::from_raw(list);
        let mut walks = Noted::default();
        let lent: [&dyn RootProvider<Tabled>; 1] = [&root];
        let set = RootSet::default();
        gc.major(
            &mut mutators,
            &Roots::new(&lent, &set),
            &mut walks,
            &mut WeakRegistry::default(),
        );
        walks.0.sort_unstable();
        let noted: Vec<_> = kept.iter().map(|&(_, n)| (n, n)).collect();
        assert_eq!(walks.0, noted, "each marked object once, and no other");
        assert_eq!(gc.last_marked_of(Named::KIND).objects, count / 3);
        // Made since: young, so no mark of the major's, whatever they hold.
        for n in 0..count {
            let start = gc.alloc(carrier.get(), 32).addr().get();
            for (k, word) in [n << 16 | 1 << 8 | 0x81, 0, 0, 0].into_iter().enumerate() {
                let slot = gc.spaces().regions().slot(Address::new(start + 8 * k));
                slot.store(Word::from_raw(word));
            }
        }
        let mut starts = Vec::new();
        gc.each_marked(Named::KIND, &mut |start| {
            starts.push(start.get());
            let at = Address::new(start.get() + 16);
            gc.spaces().regions().slot(at).store(fixnum(7));
        });
        starts.sort_unstable();
        let mut named: Vec<_> = kept.iter().map(|&(start, _)| start).collect();
        named.sort_unstable();
        assert_eq!(starts, named, "the marked ones of the kind, each once");
        let first = Address::new(kept[0].0 + 16);
        assert_eq!(gc.spaces().regions().slot(first).load(), fixnum(7));
        mutators = MutatorSet::new();
        // SAFETY: the set is cleared above.
        gc.unbind_mutator(unsafe { carrier.get_mut() });
        drop(mutators);
    }

    const PAIR: u64 = 0b0100;
    const VECTOR: u64 = 0b0110;
    const OTHER: u64 = 0b1111;

    fn fixnum(n: u64) -> Word {
        Word::from_raw(n << 3)
    }

    /// A provider that reports the words it holds, pinned, and logs its
    /// name when traced.
    struct Words {
        name: &'static str,
        words: Vec<Word>,
        log: Rc<RefCell<Vec<&'static str>>>,
        ready: Cell<bool>,
    }

    impl Words {
        fn new(name: &'static str, words: Vec<Word>, log: &Rc<RefCell<Vec<&'static str>>>) -> Self {
            Self {
                name,
                words,
                log: Rc::clone(log),
                ready: Cell::new(true),
            }
        }
    }

    // SAFETY: test-only. It reports every word it holds, pinned, and keeps
    // nothing of the visitor.
    unsafe impl RootProvider<TestModel> for Words {
        fn trace_roots(&self, pass: RootPass, visitor: &mut dyn SlotVisitor<TestModel>) {
            assert_eq!(pass, RootPass::Major);
            self.log.borrow_mut().push(self.name);
            for &word in &self.words {
                visitor.pinned(word);
            }
        }

        fn ready(&self) -> bool {
            self.ready.get()
        }
    }

    /// The tests' heap: a collector over 2 MiB and one carrier bound to
    /// it, registered with the set its majors are lent. The set is
    /// declared before the carrier, so it goes first.
    /// Whether a check build's quarantine holds a freed granule out of
    /// reuse for the two majors after the one that freed it (5b.1, #1054):
    /// reuse comes after them. A release build has no quarantine.
    const QUARANTINE: bool = cfg!(any(debug_assertions, feature = "gc-check"));

    struct Heap {
        gc: MarkRegion<TestModel>,
        mutators: MutatorSet,
        mutator: TestCarrier,
        /// The registry, lending no table: what keeps the finalization
        /// entries between majors. A major that lends a table moves them
        /// into the registry it lends for the call (`lend_hosts`).
        weak: WeakRegistry<'static, TestModel>,
    }

    impl Drop for Heap {
        fn drop(&mut self) {
            self.mutators = MutatorSet::new();
            // SAFETY: the set is cleared above.
            self.gc.unbind_mutator(unsafe { self.mutator.get_mut() });
        }
    }

    impl Heap {
        fn new() -> Self {
            let size = 2 << 20;
            Self::over(Reservation::new_in(Box::new(VecBacked), size, size).unwrap())
        }

        /// A heap whose majors arm what they mark for the write barrier (7a).
        fn generational() -> Self {
            let size = 2 << 20;
            let reservation = Reservation::new_in(Box::new(VecBacked), size, size).unwrap();
            let mut gc = MarkRegion::with_reservation(reservation).unwrap();
            gc.set_generational(true);
            Self::with(gc)
        }

        /// A heap over `reservation`.
        fn over(reservation: Reservation) -> Self {
            Self::with(MarkRegion::with_reservation(reservation).unwrap())
        }

        fn with(gc: MarkRegion<TestModel>) -> Self {
            Self {
                gc,
                mutators: MutatorSet::new(),
                mutator: TestCarrier::new(),
                weak: WeakRegistry::default(),
            }
            .bound()
        }

        fn bound(mut self) -> Self {
            // SAFETY: not registered yet.
            self.gc.bind_mutator(unsafe { self.mutator.get_mut() });
            // SAFETY: a `TestCarrier` stays at its address for the heap's
            // life, and the set is cleared before it is unbound or dropped;
            // nothing takes `&mut` to it meanwhile.
            unsafe { self.mutators.register(self.mutator.ptr()) };
            self
        }

        /// The carrier's buffer.
        fn buf(&self) -> &BumpBuffer {
            self.mutator.get().buffer()
        }

        /// The reference with `tag` to the object just made at `p`,
        /// stamped in a check build (5b.1 PR 3).
        fn word(&self, p: NonNull<u8>, tag: u64) -> Word {
            let word = Word::from_raw(p.addr().get() as u64 | tag);
            self.gc.spaces().regions().stamped(word)
        }

        fn pair(&self, car: Word, cdr: Word) -> Word {
            let p = self.gc.alloc(self.mutator.get(), 16);
            // SAFETY: 16 new bytes of the spaces' data, unread.
            unsafe { init_pair(p, car, cdr) };
            self.word(p, PAIR)
        }

        /// A pair in the non-moving space (5c.1).
        fn old_pair(&self, car: Word, cdr: Word) -> Word {
            let p = self.gc.alloc_old(self.mutator.get(), 16);
            // SAFETY: 16 new bytes of the spaces' data, unread.
            unsafe { init_pair(p, car, cdr) };
            self.word(p, PAIR)
        }

        /// A pair in the immortal space (5c.1).
        fn immortal_pair(&self, car: Word, cdr: Word) -> Word {
            let p = self.gc.alloc_immortal(16);
            // SAFETY: 16 new bytes of the spaces' data, unread.
            unsafe { init_pair(p, car, cdr) };
            self.word(p, PAIR)
        }

        fn vector(&self, elements: &[Word]) -> Word {
            let bytes = Vector::LAYOUT.size_for(elements.len()).unwrap();
            let p = self.gc.alloc(self.mutator.get(), bytes);
            // SAFETY: `bytes` new bytes of the spaces' data, unread.
            unsafe { init_headered(p, Vector::LAYOUT.id, elements.len()) };
            let v = self.word(p, VECTOR);
            for (k, &e) in elements.iter().enumerate() {
                self.set(v, 1 + k, e);
            }
            v
        }

        /// An ephemeron of `key` and `datum`, its link at rest.
        fn ephemeron(&self, key: Word, datum: Word) -> Word {
            let p = self.gc.alloc(self.mutator.get(), 32);
            // SAFETY: 32 new bytes of the spaces' data, unread.
            unsafe { init_headered(p, Ephemeron::LAYOUT.id, 0) };
            let e = self.word(p, OTHER);
            self.set(e, 1, key);
            self.set(e, 2, datum);
            self.set(e, 3, fixnum(0));
            e
        }

        /// A host object whose host field is `word`.
        fn host(&self, word: Word) -> Word {
            let p = self.gc.alloc(self.mutator.get(), 16);
            // SAFETY: 16 new bytes of the spaces' data, unread.
            unsafe { init_headered(p, HostHandle::LAYOUT.id, 0) };
            let h = self.word(p, OTHER);
            self.set(h, 1, word);
            h
        }

        fn at(object: Word, k: usize) -> Address {
            Address::new(Address::of_word(object).get() + 8 * k)
        }

        fn set(&self, object: Word, k: usize, value: Word) {
            self.gc
                .spaces()
                .regions()
                .slot(Self::at(object, k))
                .store(value);
        }

        fn get(&self, object: Word, k: usize) -> Word {
            self.gc.spaces().regions().slot(Self::at(object, k)).load()
        }

        fn marked(&self, object: Word) -> bool {
            let meta = self.gc.spaces().regions().meta(Self::at(object, 0));
            meta.load() & STATE == self.gc.spaces().epoch().get()
        }

        fn committed(&self) -> u32 {
            self.gc.spaces().pool().claimed_blocks()
        }

        /// A major from `roots`, lent by one provider.
        fn major(&mut self, roots: &[Word]) -> GcStats {
            self.major_hosts(roots, None)
        }

        /// The majors a check build's quarantine holds a freed granule for
        /// (5b.1, #1054), run with `roots`: after them, what the major
        /// before freed is free again. None in a release build.
        fn past_quarantine(&mut self, roots: &[Word]) {
            if QUARANTINE {
                self.major(roots);
                self.major(roots);
            }
        }

        /// [`Self::major`], lending `hosts`.
        fn major_hosts(&mut self, roots: &[Word], hosts: Option<&mut TestHosts>) -> GcStats {
            let log = Rc::default();
            let provider = Words::new("roots", roots.to_vec(), &log);
            let lent: [&dyn RootProvider<TestModel>; 1] = [&provider];
            let set = RootSet::default();
            let roots = Roots::new(&lent, &set);
            let Some(hosts) = hosts else {
                return self
                    .gc
                    .major(&mut self.mutators, &roots, &mut (), &mut self.weak);
            };
            let mut weak = self.weak.lend_hosts(hosts);
            let stats = self
                .gc
                .major(&mut self.mutators, &roots, &mut (), &mut weak);
            self.weak.take_back(weak);
            stats
        }

        /// [`Self::major`], lending the embedder's epilogue `steps`.
        fn major_steps(&mut self, roots: &[Word], steps: &mut Recorder) -> GcStats {
            let log = Rc::default();
            let provider = Words::new("roots", roots.to_vec(), &log);
            let lent: [&dyn RootProvider<TestModel>; 1] = [&provider];
            let set = RootSet::default();
            let roots = Roots::new(&lent, &set);
            let (mutators, weak) = (&mut self.mutators, &mut self.weak);
            // SAFETY: no heap lent.
            unsafe {
                self.gc
                    .major_with_steps(mutators, &roots, &mut (), weak, None, steps)
            }
        }

        /// Register `object` for finalization as a port with id `id`.
        fn register(&mut self, object: Word, id: u32) {
            self.weak.finals.register(object, FinalKind::Port, id);
        }

        /// The ids the registry's drain answers.
        fn drained(&mut self) -> Vec<u32> {
            self.weak
                .finals
                .drain()
                .into_iter()
                .map(|(_, id)| id)
                .collect()
        }
    }

    /// An embedder's epilogue that asks `live` about its words at each of
    /// its steps, and records the step with the answers; its prune queues
    /// `queue` into the registry.
    struct Recorder {
        words: Vec<Word>,
        queue: Vec<u32>,
        log: Vec<(EpilogueStep, Vec<bool>)>,
    }

    impl Recorder {
        fn ask(&mut self, step: EpilogueStep, live: &mut dyn FnMut(Word) -> bool) {
            let answers = self.words.iter().map(|&w| live(w)).collect();
            self.log.push((step, answers));
        }
    }

    impl EmbedderSteps<TestModel> for Recorder {
        fn weak_tables(&mut self, live: &mut dyn FnMut(Word) -> bool) {
            self.ask(EpilogueStep::WeakTables, live);
        }

        fn prune_tables(&mut self, live: &mut dyn FnMut(Word) -> bool, finals: &mut FinalRegistry) {
            self.ask(EpilogueStep::PruneTables, live);
            finals.queue_found(&std::mem::take(&mut self.queue));
        }

        fn release_code(&mut self, live: &mut dyn FnMut(Word) -> bool) {
            self.ask(EpilogueStep::CodeRelease, live);
        }
    }

    /// The embedder's steps run at 5, 6 and 8, in that order, each with the
    /// final marks: a live word answered live, a dead one dead, an
    /// immediate live, and a word validation refuses live, counted, and
    /// the marking incomplete. What step 6 queues reaches the drain.
    #[test]
    fn the_embedders_steps_run_in_their_place_with_the_final_marks() {
        let mut heap = Heap::new();
        let live = heap.pair(fixnum(1), fixnum(0));
        let dead = heap.pair(fixnum(2), fixnum(0));
        // Reached only through an ephemeron whose key is dead: dead once
        // step 3 has broken it, which the steps after must see.
        let key = heap.pair(fixnum(3), fixnum(0));
        let datum = heap.pair(fixnum(4), fixnum(0));
        let e = heap.ephemeron(key, datum);
        let forged = Word::from_raw(0x1234_5674);
        let mut steps = Recorder {
            words: vec![live, dead, datum, fixnum(7), forged],
            queue: vec![9],
            log: Vec::new(),
        };
        heap.major_steps(&[live, e], &mut steps);
        let answers = vec![true, false, false, true, true];
        assert_eq!(
            steps.log,
            [
                (EpilogueStep::WeakTables, answers.clone()),
                (EpilogueStep::PruneTables, answers.clone()),
                (EpilogueStep::CodeRelease, answers),
            ]
        );
        let mark = heap.gc.last_mark();
        assert_eq!(mark.embedder_refused, 3, "the forged word, once a step");
        assert!(!mark.is_complete());
        assert_eq!(
            heap.weak.finals.drain(),
            [(FinalKind::HostPayload, 9)],
            "step 6's queue reached the registry"
        );
        assert_eq!(heap.gc.steps_run(), STEPS);
        // `()` lends no steps, and refuses nothing.
        heap.major(&[live]);
        assert_eq!(heap.gc.last_mark().embedder_refused, 0);
    }

    /// A small generator, with no dependency.
    struct Lcg(u64);

    impl Lcg {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) % n
        }
    }

    /// The steps are recorded as each one's work ends, so this holds their
    /// order and that none is skipped; that each does its work, the tests
    /// below hold (the drain by the reference, step 9 by classification,
    /// step 10 by the counts).
    /// 5b.1's poisoning sweep (#1054; `PRD/GC_PRD.md` §16, "Poison under
    /// lazy sweep"): after a major of a check build, every granule of a
    /// dead object reads [`GC_POISON`], in a block that keeps a live
    /// object and in one freed whole, and no live object's word does.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poisoning sweep runs in check builds only"
    )]
    fn the_poisoning_sweep_poisons_the_dead_and_spares_the_live() {
        let mut heap = Heap::new();
        let live = heap.pair(fixnum(1), fixnum(2));
        let dead = heap.pair(fixnum(3), fixnum(4));
        let dead_vector = heap.vector(&[fixnum(5); 3]);
        let kept = heap.vector(&[live, fixnum(6)]);
        heap.major(&[kept]);
        assert_eq!(
            (heap.get(live, 0), heap.get(live, 1)),
            (fixnum(1), fixnum(2))
        );
        assert_eq!((heap.get(kept, 1), heap.get(kept, 2)), (live, fixnum(6)));
        assert_eq!(
            (heap.get(dead, 0), heap.get(dead, 1)),
            (GC_POISON, GC_POISON)
        );
        for k in 0..4 {
            assert_eq!(
                heap.get(dead_vector, k),
                GC_POISON,
                "word {k} of the dead vector"
            );
        }
        // A block nothing lives in is freed by classification, and
        // poisoned whole.
        heap.major(&[]);
        for object in [live, kept] {
            assert_eq!(heap.get(object, 0), GC_POISON);
        }
    }

    /// 5b.1's positive control for a stale reference to a headerless object
    /// (#1054): a pair that died, whose block a live pair keeps, validates
    /// by its tag alone, so a later major marks it and reads its poisoned
    /// fields, and refuses them. In CI's controls step; with the sweep or
    /// the marker's check deleted, it fails (#164's rule).
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poisoning sweep runs in check builds only"
    )]
    #[should_panic(expected = "the marker read GC_POISON")]
    fn a_stale_pair_reference_reads_poison_and_is_refused() {
        let mut heap = Heap::new();
        let live = heap.pair(fixnum(1), fixnum(2));
        let stale = heap.pair(fixnum(3), fixnum(4));
        heap.major(&[live]);
        heap.major(&[live, stale]);
    }

    /// 5b.1's positive control for a stale reference to a headered object
    /// (#1054): its poisoned header makes validation refuse it, which a
    /// check build turns into a panic rather than a count. In CI's controls
    /// step; with the sweep or the check deleted, it fails.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poisoning sweep runs in check builds only"
    )]
    #[should_panic(expected = "whose word 0 is GC_POISON")]
    fn a_stale_vector_reference_names_poison_and_is_refused() {
        let mut heap = Heap::new();
        let live = heap.pair(fixnum(1), fixnum(2));
        let stale = heap.vector(&[fixnum(3), fixnum(4)]);
        heap.major(&[live]);
        heap.major(&[live, stale]);
    }

    /// The address `word` names, its stamp masked: what tells a granule
    /// handed out again, since a check build stamps each object's word
    /// with its granule's generation (5b.1 PR 3).
    fn addr(word: Word) -> usize {
        Address::of_word(word).get()
    }

    /// The `STATE` of the granule `object` starts at.
    fn state_of(heap: &Heap, object: Word) -> u8 {
        let at = Address::new(Address::of_word(object).get());
        heap.gc.spaces().regions().meta(at).load() & STATE
    }

    /// 5b.1's quarantine (#1054): a granule a major freed is held out of
    /// reuse through the next two majors, reading as poison, and handed
    /// out after the third.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the quarantine runs in check builds only"
    )]
    fn a_freed_granule_is_held_for_two_majors_then_handed_out() {
        use crate::meta::{STATE_QUARANTINED, STATE_QUARANTINED_OLD};
        let mut heap = Heap::new();
        let live = heap.pair(fixnum(1), fixnum(2));
        let dead = heap.pair(fixnum(3), fixnum(4));
        for (major, state) in [(1, STATE_QUARANTINED), (2, STATE_QUARANTINED_OLD)] {
            heap.major(&[live]);
            assert_eq!(state_of(&heap, dead), state, "after major {major}");
            let fresh: Vec<usize> = (0..64)
                .map(|k| addr(heap.pair(fixnum(k), fixnum(0))))
                .collect();
            assert!(
                !fresh.contains(&addr(dead)),
                "handed out after major {major}"
            );
            assert_eq!(heap.get(dead, 0), GC_POISON, "after major {major}");
        }
        heap.major(&[live]);
        assert_eq!(state_of(&heap, dead), 0, "released by major 3");
        let fresh: Vec<usize> = (0..64)
            .map(|k| addr(heap.pair(fixnum(k), fixnum(0))))
            .collect();
        assert!(fresh.contains(&addr(dead)), "not handed out after major 3");
        assert_eq!(heap.get(live, 0), fixnum(1));
    }

    /// The quarantine counts as occupied (5b.1, #1054): a block of nothing
    /// but garbage stays full through the two majors after its objects
    /// died, and is free at the third.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the quarantine runs in check builds only"
    )]
    fn a_block_of_garbage_is_free_once_its_quarantine_has_passed() {
        let mut heap = Heap::new();
        for k in 0..2 * GRANULES_PER_BLOCK {
            heap.pair(fixnum(k as u64), fixnum(0));
        }
        let committed = heap.committed();
        for major in 1..=3 {
            heap.major(&[]);
            let blocks = heap.gc.blocks();
            let expected = if major < 3 {
                (committed, 0, 0)
            } else {
                (0, 0, committed)
            };
            assert_eq!(
                (blocks.full, blocks.recyclable, blocks.free),
                expected,
                "major {major}"
            );
        }
    }

    /// 5b.1's positive control for the quarantine (#1054): a pair that
    /// died is not allocated over in the two majors after, so a stale
    /// reference to it still reads poison at the third, where the marker
    /// refuses it. In CI's controls step; with the quarantine deleted, or
    /// releasing a granule a major early, the allocations take the dead
    /// pair's granule and the stale reference reads a live pair's fields.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the quarantine runs in check builds only"
    )]
    #[should_panic(expected = "the marker read GC_POISON")]
    fn a_stale_pair_reference_is_not_allocated_over_in_quarantine() {
        let mut heap = Heap::new();
        let live = heap.pair(fixnum(1), fixnum(2));
        let stale = heap.pair(fixnum(3), fixnum(4));
        for _ in 0..2 {
            heap.major(&[live]);
            for k in 0..64 {
                heap.pair(fixnum(k), fixnum(k));
            }
        }
        heap.major(&[live, stale]);
    }

    /// A pair that died, collected past its quarantine, and the pair then
    /// allocated over its granule: the stale word and the fresh one, which
    /// name one address and, in a check build, carry different stamps.
    fn reused_granule(heap: &mut Heap, live: Word) -> (Word, Word) {
        let stale = heap.pair(fixnum(3), fixnum(4));
        heap.major(&[live]);
        heap.past_quarantine(&[live]);
        let fresh = (0..64)
            .map(|k| heap.pair(fixnum(k), fixnum(0)))
            .find(|&w| addr(w) == addr(stale))
            .expect("the granule reused");
        (stale, fresh)
    }

    /// A granule moves one generation when the object on it dies (5b.1
    /// PR 3, #1054): the pair allocated over it carries the next stamp,
    /// and a survivor's word keeps passing the check.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the stamp is a check build's"
    )]
    fn a_freed_granule_moves_one_generation_and_a_survivor_none() {
        let mut heap = Heap::new();
        let live = heap.pair(fixnum(1), fixnum(2));
        let (stale, fresh) = reused_granule(&mut heap, live);
        let stamp = |w: Word| w.raw() >> crate::STAMP_SHIFT;
        assert_eq!((stamp(live), stamp(stale), stamp(fresh)), (1, 1, 2));
        let regions = heap.gc.spaces().regions();
        assert_eq!(regions.stale_stamp(live), None);
        assert_eq!(regions.stale_stamp(fresh), None);
        assert_eq!(regions.stale_stamp(stale), Some(2));
        heap.major(&[live, fresh]);
        let regions = heap.gc.spaces().regions();
        assert_eq!(
            (regions.stale_stamp(live), regions.stale_stamp(fresh)),
            (None, None)
        );
    }

    /// 5b.1's positive control for the stamp at the marker (PR 3, #1054;
    /// ruling T2-1 (a) on #1052): a stale reference to a pair whose
    /// granule holds another pair now, which no poison sees, is refused
    /// where the marker meets it. In CI's controls step; with the
    /// generation's move or the marker's check deleted, the marker traces
    /// the new pair as the stale word's.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the stamp is a check build's"
    )]
    #[should_panic(expected = "the marker followed a stale reference")]
    fn a_stale_reference_to_a_reused_granule_is_refused_by_the_marker() {
        let mut heap = Heap::new();
        let live = heap.pair(fixnum(1), fixnum(2));
        let (stale, fresh) = reused_granule(&mut heap, live);
        heap.major(&[live, fresh, stale]);
    }

    /// 5b.1's positive control for the stamp at an accessor (PR 3, #1054):
    /// `Regions::check_stamp`, which core's pair accessors call once pairs
    /// are in blocks (5b.2), refuses the stale word and passes the live
    /// ones. In CI's controls step; with the generation's move or the
    /// check deleted, nothing panics.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the stamp is a check build's"
    )]
    #[should_panic(expected = "is not its granule's 2, so the object it was made for")]
    fn a_stale_reference_to_a_reused_granule_fails_its_accessor_check() {
        let mut heap = Heap::new();
        let live = heap.pair(fixnum(1), fixnum(2));
        let (stale, fresh) = reused_granule(&mut heap, live);
        let regions = heap.gc.spaces().regions();
        regions.check_stamp(live);
        regions.check_stamp(fresh);
        regions.check_stamp(stale);
    }

    /// A heap over a mapping of 12 MiB, two whole runs of blocks, which
    /// protects the runs whose blocks are all free.
    #[cfg(all(unix, not(miri), any(debug_assertions, feature = "gc-check")))]
    fn protecting_heap() -> Heap {
        let size = 12 << 20;
        let reservation = Reservation::new_in(Box::new(crate::vm::Mmap), size, size).unwrap();
        let heap = Heap::over(reservation);
        assert!(heap.gc.spaces().regions().blocks() >= 2 * RUN_BLOCKS);
        heap.gc.spaces().set_protect_free_runs(true);
        heap
    }

    /// Two runs of garbage, collected until their quarantine has passed:
    /// the heap, and a pair of the first run.
    #[cfg(all(unix, not(miri), any(debug_assertions, feature = "gc-check")))]
    fn two_free_runs() -> (Heap, Word) {
        let mut heap = protecting_heap();
        let first = heap.pair(fixnum(0), fixnum(0));
        for k in 1..2 * RUN_BLOCKS as usize * GRANULES_PER_BLOCK {
            heap.pair(fixnum(k as u64), fixnum(0));
        }
        heap.major(&[]);
        heap.past_quarantine(&[]);
        heap.gc.spaces().finish_sweep();
        (heap, first)
    }

    /// 5b.1's `PROT_NONE` (#1054): a run whose blocks are all free is
    /// protected at the end of a major's sweep, each block flagged, and the take
    /// of one of its blocks lifts the protection of the run, and only of
    /// that run, before the block is written.
    #[test]
    #[cfg(all(unix, not(miri)))]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "PROT_NONE runs in check builds only"
    )]
    fn a_wholly_free_run_is_protected_until_a_block_of_it_is_taken() {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            use crate::space::blocks::block_flags;
            let (heap, first) = two_free_runs();
            let regions = heap.gc.spaces().regions();
            let protected =
                |b: u32| regions.entry(BlockIndex::new(b)).flags() & block_flags::PROTECTED != 0;
            assert!((0..2 * RUN_BLOCKS).all(protected), "both runs protected");
            assert_eq!(heap.gc.blocks().free, heap.committed());
            // The free list is FIFO, so the next block is the first run's.
            let fresh = heap.pair(fixnum(7), fixnum(8));
            assert_eq!(addr(fresh), addr(first), "the first run's first granule");
            assert_eq!(heap.get(fresh, 1), fixnum(8));
            assert!(
                (0..RUN_BLOCKS).all(|b| !protected(b)),
                "the first run lifted"
            );
            assert!(
                (RUN_BLOCKS..2 * RUN_BLOCKS).all(protected),
                "the second kept"
            );
        }
    }

    /// The run the child reads into: `PATINA_GC_PROTECT_CHILD` set, as
    /// [`a_stale_reference_into_a_protected_run_faults`] sets it, it reads
    /// a stale reference's word in a protected run, which faults and stops
    /// the process; unset, as a plain `--include-ignored` run leaves it,
    /// it does nothing.
    #[test]
    #[cfg(all(unix, not(miri), any(debug_assertions, feature = "gc-check")))]
    #[ignore = "run in a child process by a_stale_reference_into_a_protected_run_faults"]
    fn protected_run_child() {
        if std::env::var_os("PATINA_GC_PROTECT_CHILD").is_none() {
            return;
        }
        let (heap, stale) = two_free_runs();
        let word = heap.get(stale, 0);
        println!("read {word:?} from a protected run");
    }

    /// 5b.1's positive control for `PROT_NONE` (#1054): a stale reference
    /// into a run whose blocks are all free faults where it is read. The
    /// read runs in a child process ([`protected_run_child`]), whose death
    /// by `SIGSEGV` or `SIGBUS` is the pass. In CI's controls step; with
    /// the protection deleted, the child reads the poison and exits 0.
    #[test]
    #[cfg(all(unix, not(miri)))]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "PROT_NONE runs in check builds only"
    )]
    fn a_stale_reference_into_a_protected_run_faults() {
        use std::os::unix::process::ExitStatusExt;
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "mark_region::tests::protected_run_child",
                "--include-ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("PATINA_GC_PROTECT_CHILD", "1")
            .output()
            .unwrap();
        let signal = output.status.signal();
        assert!(
            matches!(signal, Some(libc::SIGSEGV | libc::SIGBUS)),
            "the child ended with {:?}, not a fault: {}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn the_steps_are_section_9_9_s_in_its_order_and_a_major_runs_them_all() {
        assert_eq!(STEPS.map(|s| s as u8), [1, 2, 3, 5, 6, 7, 8, 9, 10, 11]);
        let mut heap = Heap::new();
        let root = heap.pair(fixnum(0), fixnum(0));
        heap.major(&[root]);
        assert_eq!(heap.gc.steps_run(), STEPS);
        heap.major(&[]);
        assert_eq!(heap.gc.steps_run(), STEPS, "each major records its own");
    }

    /// Random graphs of pairs and vectors through the spaces: a major marks
    /// what a search of the generator's edges reaches, and reports it.
    /// A carrier dropped while bound frees its record (`Mutator`'s drop),
    /// as core's does, which is shared and outlives its heap's collector,
    /// so that nothing unbinds it (5b.5, #1054). Its block stays in use,
    /// so the collector runs no major after: core's carrier drops with or
    /// after its heap, never before. Miri reports the record as a leak
    /// without the drop.
    #[test]
    fn a_carrier_dropped_bound_frees_its_record() {
        let size = 2 << 20;
        let gc = MarkRegion::<TestModel>::with_reservation(
            Reservation::new_in(Box::new(VecBacked), size, size).unwrap(),
        )
        .unwrap();
        let mut carrier = Mutator::new();
        gc.bind_mutator(&mut carrier);
        gc.alloc(&carrier, 16);
        drop(carrier);
        drop(gc);
    }

    /// What core's sweep asks of a pair (5b.5, #1054): right after a
    /// major, a survivor reads marked and garbage unmarked, and a word the
    /// blocks admit no object at reads `None`. An object allocated since
    /// reads unmarked, which is why it is read before anything allocates.
    #[test]
    fn is_marked_answers_the_last_major_s_marks() {
        let mut heap = Heap::new();
        let live = heap.pair(fixnum(1), fixnum(2));
        let dead = heap.pair(fixnum(3), fixnum(4));
        heap.major(&[live]);
        assert_eq!(heap.gc.is_marked(live), Some(true));
        assert_eq!(heap.gc.is_marked(dead), Some(false));
        assert_eq!(heap.gc.is_marked(fixnum(5)), None, "no reference");
        let outside =
            Word::from_raw((heap.gc.spaces().regions().data_base().get() as u64 - 64) | PAIR);
        assert_eq!(heap.gc.is_marked(outside), None, "outside the data");
        let young = heap.pair(fixnum(6), fixnum(7));
        assert_eq!(heap.gc.is_marked(young), Some(false), "young and unmarked");
    }

    #[test]
    fn a_major_marks_what_a_search_reaches() {
        let rounds = if cfg!(miri) { 2 } else { 20 };
        for round in 0..rounds {
            let mut rng = Lcg(round);
            let mut heap = Heap::new();
            let n = if cfg!(miri) { 40 } else { 800 };
            let objects: Vec<Word> = (0..n)
                .map(|_| match rng.below(4) {
                    0 => heap.vector(&vec![fixnum(0); rng.below(40) as usize]),
                    _ => heap.pair(fixnum(0), fixnum(0)),
                })
                .collect();
            let mut edges = vec![Vec::new(); n];
            for (i, &object) in objects.iter().enumerate() {
                let words = if object.raw() & 15 == PAIR {
                    0..2
                } else {
                    1..1 + (heap.get(object, 0).raw() >> 16) as usize
                };
                for k in words {
                    if rng.below(3) == 0 {
                        let j = rng.below(n as u64) as usize;
                        heap.set(object, k, objects[j]);
                        edges[i].push(j);
                    }
                }
            }
            let roots: Vec<usize> = (0..3).map(|_| rng.below(n as u64) as usize).collect();
            let mut reached = vec![false; n];
            let mut work = roots.clone();
            while let Some(i) = work.pop() {
                if !std::mem::replace(&mut reached[i], true) {
                    work.extend(&edges[i]);
                }
            }
            let words: Vec<Word> = roots.iter().map(|&i| objects[i]).collect();
            let stats = heap.major(&words);
            let marked: Vec<bool> = objects.iter().map(|&o| heap.marked(o)).collect();
            assert_eq!(marked, reached, "round {round}");
            let mark = heap.gc.last_mark();
            let expected = reached.iter().filter(|&&r| r).count() as u64;
            assert_eq!(mark.counts.marked_objects, expected);
            // L, by each reached object's size, as the generator made it.
            let bytes: u64 = (0..n)
                .filter(|&i| reached[i])
                .map(|i| match objects[i].raw() & 15 {
                    PAIR => 16,
                    _ => {
                        let len = (heap.get(objects[i], 0).raw() >> 16) as usize;
                        Vector::LAYOUT.size_for(len).unwrap() as u64
                    }
                })
                .sum();
            assert_eq!(mark.marked_bytes, bytes, "round {round}");
            assert_eq!(mark.marked_bytes, mark.counts.marked_granules * 16);
            assert_eq!((stats.collections, stats.complete), (1, false));
        }
    }

    /// What a major frees, the lazy sweep hands out again, after the
    /// quarantine in a check build; what it keeps, keeps its words.
    #[test]
    fn freed_granules_are_reused_and_survivors_keep_their_words() {
        let mut heap = Heap::new();
        let n = if cfg!(miri) { 300 } else { 6000 };
        let objects: Vec<Word> = (0..n)
            .map(|k| heap.pair(fixnum(k), fixnum(k + 1)))
            .collect();
        let committed = heap.committed();
        let survivors: Vec<Word> = objects.iter().copied().step_by(3).collect();
        heap.major(&survivors);
        heap.past_quarantine(&survivors);
        // A third of each block lives: every block is recyclable.
        let blocks = heap.gc.blocks();
        assert_eq!(
            (blocks.full, blocks.recyclable, blocks.free),
            (0, committed, 0),
            "{blocks:?}"
        );
        let dead: std::collections::HashSet<usize> = objects
            .iter()
            .filter(|o| !survivors.contains(o))
            .map(|&o| addr(o))
            .collect();
        let kept: std::collections::HashSet<usize> = survivors.iter().map(|&o| addr(o)).collect();
        let fresh: Vec<Word> = (0..n)
            .map(|k| heap.pair(fixnum(n + k), fixnum(0)))
            .collect();
        assert!(
            fresh.iter().all(|&f| !kept.contains(&addr(f))),
            "a survivor's granule handed out"
        );
        let reused = fresh.iter().filter(|&&f| dead.contains(&addr(f))).count() as u64;
        assert!(reused >= n / 2, "{reused} of {n} reused");
        assert!(
            heap.committed() <= committed + 1,
            "{} blocks, from {committed}",
            heap.committed()
        );
        for (k, &s) in objects.iter().enumerate().step_by(3) {
            let k = k as u64;
            assert_eq!((heap.get(s, 0), heap.get(s, 1)), (fixnum(k), fixnum(k + 1)));
        }
    }

    /// Seven majors in a row: a survivor reads live after each, and an
    /// object dead since the first never does, at majors 4 and 7 too, when
    /// the epoch is the first's again.
    #[test]
    fn seven_majors_in_a_row_never_read_a_dead_object_live() {
        let mut heap = Heap::new();
        let survivor = heap.pair(fixnum(1), fixnum(0));
        let once = heap.pair(fixnum(2), fixnum(0));
        heap.major(&[survivor, once]);
        assert!(heap.marked(once));
        let first = heap.gc.spaces().epoch();
        for major in 2..=7 {
            let stats = heap.major(&[survivor]);
            assert_eq!(stats.collections, major);
            assert!(heap.marked(survivor), "major {major}");
            assert!(!heap.marked(once), "major {major}");
            if major % 3 == 1 {
                assert_eq!(
                    heap.gc.spaces().epoch(),
                    first,
                    "major {major} aliases the first"
                );
            }
        }
    }

    #[test]
    fn lent_providers_are_traced_before_registered_ones() {
        let mut heap = Heap::new();
        let log: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let (a, b) = (
            Words::new("lent a", vec![], &log),
            Words::new("lent b", vec![], &log),
        );
        let set: Rc<RootSet<TestModel>> = Rc::default();
        let _r1 = set.register(Box::new(Words::new("registered a", vec![], &log)));
        let _r2 = set.register(Box::new(Words::new("registered b", vec![], &log)));
        let lent: [&dyn RootProvider<TestModel>; 2] = [&a, &b];
        let roots = Roots::new(&lent, &set);
        heap.gc.major(
            &mut heap.mutators,
            &roots,
            &mut (),
            &mut WeakRegistry::default(),
        );
        assert_eq!(
            *log.borrow(),
            ["lent a", "lent b", "registered a", "registered b"]
        );
    }

    #[test]
    #[should_panic(expected = "roots that are not ready")]
    fn a_major_whose_roots_are_not_ready_panics() {
        let mut heap = Heap::new();
        let log = Rc::default();
        let busy = Words::new("busy", vec![], &log);
        busy.ready.set(false);
        let set: Rc<RootSet<TestModel>> = Rc::default();
        let _token = set.register(Box::new(busy));
        let roots = Roots::new(&[], &set);
        heap.gc.major(
            &mut heap.mutators,
            &roots,
            &mut (),
            &mut WeakRegistry::default(),
        );
    }

    #[test]
    fn a_major_retires_the_buffers_it_is_lent() {
        let mut heap = Heap::new();
        let root = heap.pair(fixnum(0), fixnum(0));
        assert_ne!((heap.buf().ap(), heap.buf().limit()), (0, 0));
        heap.major(&[root]);
        assert_eq!((heap.buf().ap(), heap.buf().limit()), (0, 0));
        // It allocates afresh, and not over the survivor.
        let next = heap.pair(fixnum(1), fixnum(0));
        assert_ne!(next.raw(), root.raw());
        assert_eq!(heap.get(root, 0), fixnum(0));
    }

    /// The sweep after the pause classifies every block: a block of garbage
    /// is free once it is through (in a check build, once the quarantine has
    /// passed), and the blocks are counted by class.
    #[test]
    fn the_sweep_after_a_major_classifies_every_block() {
        let mut heap = Heap::new();
        let per_block = GRANULES_PER_BLOCK;
        let blocks = if cfg!(miri) { 2 } else { 8 };
        let objects: Vec<Word> = (0..per_block * blocks)
            .map(|k| heap.pair(fixnum(k as u64), fixnum(0)))
            .collect();
        // The first block's pairs all live, the rest garbage.
        let kept = &objects[..per_block];
        heap.major(kept);
        heap.past_quarantine(kept);
        let counts = heap.gc.blocks();
        let committed = heap.committed();
        assert_eq!(
            (counts.full, counts.recyclable, counts.free),
            (1, 0, committed - 1),
            "{counts:?}"
        );
        // Allocating as much again takes the freed blocks, not new ones.
        for k in 0..per_block * blocks {
            heap.pair(fixnum(k as u64), fixnum(0));
        }
        assert!(
            heap.committed() <= committed + 1,
            "{} from {committed}",
            heap.committed()
        );
    }

    /// A major whose predecessor's sweep the slices finished reads no block
    /// entry before it marks, however many blocks a peak left (#616); one
    /// that comes before them reads each in both walks, and says so.
    #[test]
    fn a_major_after_the_slices_reads_no_block_as_it_starts() {
        let mut heap = Heap::new();
        let blocks = if cfg!(miri) { 2 } else { 8 };
        for k in 0..GRANULES_PER_BLOCK * blocks {
            heap.pair(fixnum(k as u64), fixnum(0));
        }
        let kept = heap.pair(fixnum(1), fixnum(2));
        heap.major(&[kept]);
        assert_eq!(heap.gc.last_mark().blocks_left, 0, "the first has none");
        while heap.gc.sweep_slice(usize::MAX) {}
        heap.major(&[kept]);
        assert_eq!(heap.gc.last_mark().blocks_left, 0, "swept since the last");
        let work = |blocks| PauseWork {
            marked_bytes: 16,
            root_words: 1,
            blocks,
        };
        assert_eq!(heap.gc.stats().last_work, work(0));
        heap.major(&[kept]);
        assert_eq!(
            heap.gc.last_mark().blocks_left,
            2 * heap.committed(),
            "at once after another"
        );
        assert_eq!(
            heap.gc.stats().last_work,
            work(2 * u64::from(heap.committed()))
        );
        assert_eq!(heap.get(kept, 1), fixnum(2));
    }

    #[test]
    fn new_reserves_the_floor_over_memory_that_commits() {
        let gc = MarkRegion::<TestModel>::new(&HeapConfig::new(), Box::new(VecBacked)).unwrap();
        assert_eq!(gc.stats().collections, 0);
        assert!(gc.spaces().regions().data_base().get() != 0);
        // Less than one block's 32 KiB.
        let tiny = Reservation::new_in(Box::new(VecBacked), 16 << 10, 16 << 10).unwrap();
        assert!(matches!(
            MarkRegion::<TestModel>::with_reservation(tiny),
            Err(HeapError::CarveTooSmall)
        ));
    }

    /// A major resolves ephemerons by key in its steps 2 and 3: one whose
    /// key another ephemeron's datum reaches is kept, one whose key nothing
    /// reaches is broken, and the next major finds every link at rest and
    /// keeps what it kept; the broken one's key and datum are reused.
    #[test]
    fn a_major_breaks_the_ephemerons_whose_key_is_dead() {
        let mut heap = Heap::new();
        let (k1, k2, dead) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
            heap.pair(fixnum(3), fixnum(0)),
        );
        let (d2, d3) = (heap.pair(fixnum(4), fixnum(0)), heap.pair(dead, fixnum(0)));
        // e2 waits on k2, which e1's datum reaches once e1's key is known
        // live; e3's key is reached only by its own datum.
        let e2 = heap.ephemeron(k2, d2);
        let e1 = heap.ephemeron(k1, k2);
        let e3 = heap.ephemeron(dead, d3);
        let holder = heap.vector(&[e2, e3, e1]);
        for round in 0..2 {
            let stats = heap.major(&[holder, k1]);
            assert!(!stats.complete, "round {round}");
            assert!(
                [k1, k2, d2].iter().all(|&o| heap.marked(o)),
                "round {round}"
            );
            assert!(!heap.marked(dead) && !heap.marked(d3), "round {round}");
            assert_eq!((heap.get(e2, 1), heap.get(e2, 2)), (k2, d2));
            assert_eq!((heap.get(e3, 1), heap.get(e3, 2)), (BWP, BWP));
            for e in [e1, e2, e3] {
                assert_eq!(heap.get(e, 3), fixnum(0), "round {round}");
            }
            let counts = heap.gc.last_mark().counts;
            assert_eq!(
                (counts.ephemerons_broken, counts.chains_woken),
                // Broken once: `BWP` is an immediate, a live key after.
                (u64::from(round == 0), 1),
                "round {round}"
            );
        }
        // The dead key's and its datum's granules are handed out again, in
        // a check build once the quarantine has passed: the loop's second
        // major was one of its two.
        heap.past_quarantine(&[holder, k1]);
        let fresh: Vec<usize> = (0..64)
            .map(|k| addr(heap.pair(fixnum(k), fixnum(0))))
            .collect();
        assert!(fresh.contains(&addr(dead)) && fresh.contains(&addr(d3)));
    }

    /// A registered object a root reaches is not queued across five
    /// majors, and is old after the first; one nothing reaches is queued
    /// by the first, and only once; a word validation refuses is kept and
    /// counted. Nothing is drained inside a major.
    #[test]
    fn step_7_queues_the_registered_objects_that_died() {
        let mut heap = Heap::new();
        let (live, dead) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
        );
        let forged = Word::from_raw(0x1234_5674);
        heap.register(live, 1);
        heap.register(dead, 2);
        heap.register(forged, 3);
        // An immediate is never dead, and validation does not refuse it.
        heap.register(fixnum(5), 4);
        for round in 0..5 {
            heap.major(&[live]);
            let mark = heap.gc.last_mark();
            assert_eq!(mark.finals_queued, u64::from(round == 0), "round {round}");
            assert_eq!(mark.finals_refused, 1, "round {round}");
            assert_eq!(
                heap.weak.finals.counts(),
                FinalCounts {
                    young: 0,
                    old: 3,
                    queued: 1
                },
                "round {round}"
            );
        }
        assert_eq!(heap.drained(), [2]);
    }

    /// Each count that kept what may be dead makes a marking incomplete.
    #[test]
    fn a_marking_is_complete_only_where_nothing_was_kept_unjudged() {
        let lent = MarkStats {
            hosts_pruned: true,
            ..MarkStats::default()
        };
        assert!(lent.is_complete());
        assert!(!MarkStats::default().is_complete(), "no table lent");
        let set: [fn(&mut MarkStats); 5] = [
            |s| s.counts.hosts_untraced = 1,
            |s| s.counts.strong_ephemerons = 1,
            |s| s.counts.refused_keys = 1,
            |s| s.finals_refused = 1,
            |s| s.hosts_refused = 1,
        ];
        for (k, set) in set.into_iter().enumerate() {
            let mut stats = lent;
            set(&mut stats);
            assert!(!stats.is_complete(), "count {k}");
        }
        // What is counted but kept nothing is no matter.
        let mut stats = lent;
        stats.counts.stale_host_words = 1;
        stats.counts.refused_words = 1;
        stats.hosts_queued = 1;
        assert!(stats.is_complete());
    }

    /// Step 6 queues each payload whose owner died, once, as a
    /// `HostPayload` entry of the registry, and the drain answers it; what
    /// only a dead payload held is not marked. A payload whose owner is a
    /// word validation refuses is kept and counted, and the marking is
    /// incomplete; with a table and no refusal it is complete, and with no
    /// table never.
    #[test]
    fn step_6_queues_the_payloads_whose_owner_died() {
        let mut heap = Heap::new();
        let mut hosts = TestHosts::default();
        let (kept, lost) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
        );
        let (_, live_word) = hosts.add(fixnum(0), vec![kept]);
        let (_, dead_word) = hosts.add(fixnum(0), vec![lost]);
        let (live, dead) = (heap.host(live_word), heap.host(dead_word));
        hosts.get_mut(0).owner = live;
        hosts.get_mut(1).owner = dead;
        let forged = Word::from_raw(0x1234_5674);
        hosts.add(forged, vec![]);
        // An owner only a payload's edge reaches, which step 2 marks
        // before step 6 judges it.
        let deep = heap.pair(fixnum(3), fixnum(0));
        let (_, nested_word) = hosts.add(fixnum(0), vec![deep]);
        let nested = heap.host(nested_word);
        hosts.get_mut(3).owner = nested;
        hosts.get_mut(0).words.push(nested);
        let stats = heap.major_hosts(&[live], Some(&mut hosts));
        let mark = heap.gc.last_mark();
        assert!(heap.marked(kept) && heap.marked(deep) && !heap.marked(lost));
        assert_eq!((mark.hosts_queued, mark.hosts_refused), (1, 1));
        assert_eq!(mark.counts.hosts_traced, 2);
        assert!(!stats.complete, "a refused owner left it complete");
        assert!(hosts.queued(1));
        assert!(!hosts.queued(0) && !hosts.queued(2) && !hosts.queued(3));
        // A major before the drain queues the payload no second time.
        heap.major_hosts(&[live], Some(&mut hosts));
        assert_eq!(heap.gc.last_mark().hosts_queued, 0);
        assert_eq!(heap.weak.finals.counts().queued, 1);
        let drained = heap.weak.finals.drain();
        assert_eq!(drained, [(FinalKind::HostPayload, 1)]);
        hosts.drain(&[1]);
        // The forged owner gone, the next major is complete, and queues
        // nothing again.
        hosts.entries[2] = None;
        let stats = heap.major_hosts(&[live], Some(&mut hosts));
        assert!(stats.complete);
        assert_eq!(heap.gc.last_mark().hosts_queued, 0);
        assert_eq!(heap.weak.finals.counts(), FinalCounts::default());
        assert_eq!(hosts.dropped, 1);
        // Lent no table, a major cannot know which payloads died, though
        // it met none and kept nothing unjudged.
        assert!(!heap.major(&[kept]).complete);
        let mark = heap.gc.last_mark();
        assert!(!mark.hosts_pruned && mark.counts.hosts_untraced == 0);
    }

    /// A dead entry is queued once, at the major that finds it dead, and
    /// never classified again: not after its granule is reused, nor at
    /// majors 4 and 7, whose epoch is the first's. One that dies at major 4
    /// is queued there.
    #[test]
    fn a_queued_entry_is_not_classified_after_its_granule_is_reused() {
        let mut heap = Heap::new();
        let early = heap.pair(fixnum(1), fixnum(0));
        let late = heap.pair(fixnum(2), fixnum(0));
        heap.register(early, 1);
        heap.register(late, 2);
        heap.major(&[late]);
        assert_eq!(heap.drained(), [1]);
        // A check build's quarantine holds the granule for two majors, and
        // a third keeps the numbering below on the first's epoch.
        if QUARANTINE {
            for _ in 0..3 {
                heap.major(&[late]);
                assert_eq!(heap.drained(), [] as [u32; 0]);
            }
        }
        // The dead pair's granule goes to a new pair, which a root keeps.
        let fresh: Vec<Word> = (0..64).map(|k| heap.pair(fixnum(k), fixnum(0))).collect();
        let reuse = *fresh
            .iter()
            .find(|&&w| addr(w) == addr(early))
            .expect("the granule reused");
        for major in 2..=7 {
            let roots = if major < 4 {
                vec![late, reuse]
            } else {
                vec![reuse]
            };
            heap.major(&roots);
            let expected: &[u32] = if major == 4 { &[2] } else { &[] };
            assert_eq!(heap.drained(), expected, "major {major}");
        }
        assert_eq!(heap.weak.finals.counts(), FinalCounts::default());
    }

    /// An object held only as an ephemeron's datum is kept while the key
    /// lives and queued by the major that breaks the ephemeron: step 7
    /// classifies after steps 2 and 3.
    #[test]
    fn an_ephemeron_s_datum_is_queued_once_its_key_dies() {
        let mut heap = Heap::new();
        let key = heap.pair(fixnum(1), fixnum(0));
        let datum = heap.pair(fixnum(2), fixnum(0));
        let e = heap.ephemeron(key, datum);
        // The key's holder is reached after the ephemeron is chained, so
        // the datum is marked only by step 2's fixpoint.
        let holder = heap.pair(key, fixnum(0));
        heap.register(datum, 7);
        for _ in 0..2 {
            heap.major(&[holder, e]);
            assert_eq!(heap.gc.last_mark().counts.ephemerons_woken, 1);
            assert_eq!(heap.drained(), [] as [u32; 0]);
        }
        heap.major(&[e]);
        assert_eq!(heap.get(e, 2), BWP);
        assert_eq!(heap.drained(), [7]);
    }

    /// 5c.4 (#1055): what a major marked, by kind, summing to what it
    /// marked, and each major's own.
    #[test]
    fn a_major_counts_what_it_marked_by_kind() {
        let mut heap = Heap::new();
        let a = heap.pair(fixnum(1), fixnum(0));
        let b = heap.pair(a, fixnum(0));
        let _dead = heap.pair(fixnum(2), fixnum(0));
        let root = heap.vector(&[b, a]);
        heap.major(&[root]);
        let marked = |kind| heap.gc.last_marked_of(kind);
        assert_eq!(
            marked(Pair::KIND),
            KindMarks {
                objects: 2,
                granules: 2
            }
        );
        // A header and two elements: 24 bytes, two granules.
        assert_eq!(
            marked(Vector::KIND),
            KindMarks {
                objects: 1,
                granules: 2
            }
        );
        let counts = heap.gc.last_mark().counts;
        assert_eq!((counts.marked_objects, counts.marked_granules), (3, 4));
        heap.major(&[a]);
        let marked = |kind| heap.gc.last_marked_of(kind);
        assert_eq!(
            (marked(Pair::KIND).objects, marked(Vector::KIND)),
            (1, KindMarks::default())
        );
    }

    /// 5c.1 (#1055): an old object is marked, kept and freed as a small
    /// one is, and its granules go back to old objects only.
    #[test]
    fn a_major_marks_and_frees_old_objects_as_small_ones() {
        let mut heap = Heap::new();
        let tail = heap.pair(fixnum(1), fixnum(0));
        let old = heap.old_pair(fixnum(2), tail);
        let dead = heap.old_pair(fixnum(3), fixnum(0));
        let root = heap.vector(&[old]);
        heap.major(&[root]);
        assert!(heap.marked(old) && heap.marked(tail));
        assert_eq!(
            (heap.gc.is_marked(old), heap.gc.is_marked(dead)),
            (Some(true), Some(false))
        );
        assert_eq!(heap.gc.last_mark().counts.marked_objects, 3);
        assert_eq!((heap.get(old, 0), heap.get(old, 1)), (fixnum(2), tail));
        heap.past_quarantine(&[root]);
        // The dead pair's granule, reused by the next old object; a small
        // one goes elsewhere.
        let small = heap.pair(fixnum(4), fixnum(0));
        let again = heap.old_pair(fixnum(5), fixnum(0));
        assert_eq!(Address::of_word(again), Address::of_word(dead));
        assert_ne!(Address::of_word(small), Address::of_word(dead));
        assert_eq!(heap.get(old, 1), tail);
    }

    /// 5c.3 (#1055): an old object with a header, a code descriptor, is of
    /// the kind its header names: one a root reaches is marked and its
    /// constants traced, and one nothing reaches is freed.
    #[test]
    fn an_old_headered_object_is_traced_and_freed() {
        use crate::test_model::CodeDesc;
        let mut heap = Heap::new();
        let code = |constant: Word| {
            let bytes = CodeDesc::LAYOUT.size_for(1).unwrap();
            let p = heap.gc.alloc_old(heap.mutator.get(), bytes);
            // SAFETY: `bytes` new bytes of the spaces' data, unread.
            unsafe { init_headered(p, CodeDesc::LAYOUT.id, 1) };
            let desc = heap.word(p, u64::from(CodeDesc::LAYOUT.tag.bits()));
            heap.set(desc, 6, constant);
            desc
        };
        let constant = heap.pair(fixnum(1), fixnum(0));
        let live = code(constant);
        let lost = heap.pair(fixnum(2), fixnum(0));
        let dead = code(lost);
        let table = &crate::test_model::TABLE;
        assert!(
            matches!(
                table.dispatch_word(live),
                crate::layout::TagDispatch::ByHeaderType
            ) && table.names_block_object(live)
        );
        let root = heap.vector(&[live]);
        heap.major(&[root]);
        assert!(heap.marked(live) && heap.marked(constant));
        // The dead one's granules are swept, its header among them, so the
        // table names nothing there any more.
        assert_eq!(heap.gc.is_marked(live), Some(true));
        assert_ne!(heap.gc.is_marked(dead), Some(true));
        assert!(!heap.marked(lost));
        assert_eq!(heap.gc.last_mark().counts.refused_words, 0);
        assert_eq!(heap.get(live, 6), constant);
    }

    /// 5c.1 (#1055): an immortal object is live whatever reaches it, or
    /// nothing does, and a major neither marks, traces nor frees it: a key
    /// that is immortal keeps its ephemeron's datum, a registered one is
    /// never queued, and a check build's sweep never poisons one.
    #[test]
    fn an_immortal_object_is_live_unmarked_and_untraced() {
        let mut heap = Heap::new();
        let leaf = heap.immortal_pair(fixnum(1), fixnum(2));
        let held = heap.immortal_pair(leaf, fixnum(3));
        let unreached = heap.immortal_pair(fixnum(4), fixnum(0));
        let datum = heap.pair(fixnum(5), fixnum(0));
        let e = heap.ephemeron(unreached, datum);
        let root = heap.vector(&[held, e, leaf]);
        heap.register(unreached, 1);
        for round in 0..3 {
            heap.major(&[root]);
            let mark = heap.gc.last_mark();
            // `held` and `leaf` from the vector; the ephemeron's key is
            // judged, not marked; `held` is not scanned, so its `leaf` is
            // not met through it.
            assert_eq!(mark.counts.immortal_refs, 2, "round {round}");
            assert_eq!(
                (mark.counts.refused_words, mark.counts.refused_keys),
                (0, 0),
                "round {round}"
            );
            assert_eq!(mark.finals_queued, 0, "round {round}");
            assert!(heap.marked(datum), "round {round}");
            assert_eq!((heap.get(e, 1), heap.get(e, 2)), (unreached, datum));
            for w in [leaf, held, unreached] {
                assert_eq!(heap.gc.is_marked(w), Some(true), "round {round}");
                let state = heap.gc.spaces().regions().meta(Heap::at(w, 0)).load() & STATE;
                assert_eq!(state, 0, "round {round}: an immortal object marked");
            }
            // Its words, never poisoned nor quarantined.
            assert_eq!(
                (heap.get(held, 0), heap.get(held, 1), heap.get(unreached, 0)),
                (leaf, fixnum(3), fixnum(4)),
                "round {round}"
            );
        }
        assert!(heap.drained().is_empty());
    }

    /// The lengths of a vector of one page of the large-object space, and of
    /// two (5d.1, #1056).
    const PAGE_1: usize = 1100;
    const PAGE_2: usize = 2100;

    /// A large vector of `len` slots, its last holding `last`.
    fn large(heap: &Heap, len: usize, last: Word) -> Word {
        let mut elements = vec![fixnum(0); len];
        elements[len - 1] = last;
        heap.vector(&elements)
    }

    /// 5d.1's acceptance (#1056): a large object is allocated, marked with
    /// what it holds, kept where it is; one nothing reaches is found dead,
    /// its pages cached and allocated over; and L, the blocks and their
    /// metadata count what each leaves.
    #[test]
    fn a_large_object_is_kept_and_a_dead_one_s_pages_are_reused() {
        let mut heap = Heap::new();
        let child = heap.pair(fixnum(1), fixnum(2));
        let live = large(&heap, PAGE_2, child);
        let dead = large(&heap, PAGE_1, fixnum(5));
        let (live_bytes, dead_bytes) = (8 * PAGE_2 as u64 + 16, 8 * PAGE_1 as u64 + 16);
        let committed = heap.committed();
        assert_eq!(heap.gc.spaces().large().bytes, live_bytes + dead_bytes);
        heap.major(&[live]);
        assert!(heap.marked(live) && heap.marked(child));
        assert_eq!(heap.gc.is_marked(live), Some(true));
        assert_eq!(heap.gc.is_marked(dead), None, "no run starts there now");
        let regions = heap.gc.spaces().regions();
        let start = Heap::at(dead, 0);
        let block = regions.block_of(start).unwrap();
        assert_eq!(regions.run_pages(start, block), None, "its record ended");
        let mark = heap.gc.last_mark();
        assert_eq!(mark.marked_bytes, live_bytes + 16);
        assert_eq!(mark.counts.large_objects, 1);
        assert_eq!((mark.large.objects, mark.large.bytes), (1, live_bytes));
        assert_eq!(
            (mark.large_swept.freed, mark.large_swept.freed_bytes),
            (1, dead_bytes)
        );
        heap.past_quarantine(&[live]);
        // Two pages of its block, one the dead object's: whole, and kept.
        assert_eq!(heap.gc.spaces().large().cached_pages, 2);
        let fresh = large(&heap, PAGE_1, fixnum(7));
        assert_eq!(addr(fresh), addr(dead), "the dead one's page");
        assert_eq!(heap.committed(), committed);
        assert_eq!(heap.gc.is_marked(fresh), Some(false), "young and unmarked");
        // Nothing moved, and nothing was written over the survivor.
        assert_eq!(heap.get(live, PAGE_2), child);
        assert_eq!(heap.get(child, 1), fixnum(2));
        for _ in 0..4 {
            heap.major(&[live, fresh]);
            assert!(heap.marked(live) && heap.marked(fresh) && heap.marked(child));
        }
    }

    /// Every value of a large object's tail is marked, wherever it stands:
    /// the scan passes over two words at once where neither can be a
    /// reference (5d.6, #1056), so a reference is put beside a fixnum in
    /// either place of its two, of each tag, on both sides of a chunk's
    /// end, and last in a tail of an even and an odd length.
    #[test]
    fn each_value_of_a_large_object_is_marked_wherever_it_stands() {
        for len in [PAGE_1, PAGE_1 + 1] {
            let mut heap = Heap::new();
            let mut elements = vec![fixnum(3); len];
            let held: Vec<usize> = (0..len).step_by(3).chain([len - 1]).collect();
            for (n, &k) in held.iter().enumerate() {
                elements[k] = if n % 2 == 0 {
                    heap.pair(fixnum(1), fixnum(2))
                } else {
                    heap.vector(&[fixnum(1)])
                };
            }
            let v = heap.vector(&elements);
            heap.major(&[v]);
            for k in held {
                assert!(heap.marked(elements[k]), "value {k} of {len}");
            }
        }
    }

    /// A run allocated over a dead object's pages, large or small, starts
    /// unmarked, however many majors lie between: the epoch comes round
    /// every third, and a start byte left at it would read as marked
    /// already, its object's children never traced.
    #[test]
    fn a_reused_run_starts_unmarked_whatever_the_epoch() {
        for small in [false, true] {
            // Miri runs the code; the count of majors is a native run's to vary.
            for gap in 0..if cfg!(miri) { 1 } else { 7 } {
                let mut heap = Heap::new();
                let dead = if small {
                    // A block of pairs, its first where a run would start.
                    (0..GRANULES_PER_BLOCK as u64)
                        .map(|k| heap.pair(fixnum(k), fixnum(0)))
                        .collect()
                } else {
                    vec![large(&heap, PAGE_1, fixnum(5))]
                };
                heap.major(&dead);
                heap.major(&[]);
                heap.past_quarantine(&[]);
                for _ in 0..gap {
                    heap.major(&[]);
                }
                let fresh = large(&heap, PAGE_1, fixnum(0));
                assert_eq!(addr(fresh), addr(dead[0]), "small {small}, gap {gap}");
                let child = heap.pair(fixnum(1), fixnum(2));
                heap.set(fresh, 1, child);
                heap.major(&[fresh]);
                assert!(heap.marked(child), "small {small}, gap {gap}");
                heap.major(&[]);
                assert_eq!(heap.gc.spaces().large().objects, 0);
            }
        }
    }

    /// The large objects of a kind are handed to an embedder's walk with the
    /// small ones ([`MarkRegion::each_marked`]).
    #[test]
    fn each_marked_walks_the_large_objects_too() {
        let mut heap = Heap::new();
        let small = heap.vector(&[fixnum(1)]);
        let live = large(&heap, PAGE_1, small);
        let dead = large(&heap, PAGE_1, fixnum(0));
        heap.major(&[live]);
        let mut starts = Vec::new();
        heap.gc
            .each_marked(Vector::KIND, &mut |start| starts.push(start.get()));
        assert_eq!(starts, [addr(small), addr(live)]);
        assert!(!starts.contains(&addr(dead)));
    }

    /// A freed run is held out of reuse for two majors, reading as poison to
    /// its last word, and handed out after the third, as a small object's
    /// granule is.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the quarantine runs in check builds only"
    )]
    fn the_poisoning_sweep_fills_a_freed_run_and_holds_it_for_two_majors() {
        let mut heap = Heap::new();
        let dead = large(&heap, PAGE_2, fixnum(5));
        for major in 1..=2 {
            heap.major(&[]);
            // Beside it, the last round's, dead at this major.
            assert_eq!(heap.gc.spaces().large().held_pages, 2 * major);
            for k in [0, 1, PAGE_2 / 2, PAGE_2, BLOCK / 8 - 1] {
                assert_eq!(heap.get(dead, k), GC_POISON, "word {k} after {major}");
            }
            let fresh = large(&heap, PAGE_2, fixnum(0));
            assert_ne!(addr(fresh), addr(dead), "handed out after {major}");
        }
        heap.major(&[]);
        assert_eq!(heap.get(dead, PAGE_2), GC_POISON);
        let fresh = large(&heap, PAGE_2, fixnum(0));
        assert_eq!(addr(fresh), addr(dead), "not handed out after the third");
    }

    /// 5d.1's positive control for a freed run at the marker (#1056): a
    /// reference to a large object that died is refused on its poison.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poison is a check build's"
    )]
    #[should_panic(expected = "whose word 0 is GC_POISON")]
    fn a_stale_reference_to_a_freed_run_is_refused() {
        let mut heap = Heap::new();
        let live = heap.pair(fixnum(1), fixnum(2));
        let stale = large(&heap, PAGE_1, fixnum(5));
        heap.major(&[live]);
        heap.major(&[live, stale]);
    }

    /// A large object that died, and the one allocated over its pages once
    /// its quarantine had passed: one address, and in a check build two
    /// stamps.
    fn reused_run(heap: &mut Heap) -> (Word, Word) {
        let stale = large(heap, PAGE_1, fixnum(5));
        heap.major(&[]);
        heap.past_quarantine(&[]);
        let fresh = large(heap, PAGE_1, fixnum(6));
        assert_eq!(addr(fresh), addr(stale));
        (stale, fresh)
    }

    /// 5d.1's positive control for the stamp at the marker (#1056): a
    /// reference to a large object whose pages another holds now, which no
    /// poison sees.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the stamp is a check build's"
    )]
    #[should_panic(expected = "is not its granule's 2, and the granule holds another object")]
    fn a_stale_reference_to_a_reused_run_is_refused_by_its_stamp() {
        let mut heap = Heap::new();
        let (stale, fresh) = reused_run(&mut heap);
        heap.major(&[fresh, stale]);
    }

    /// 5d.1's positive control for the stamp at an accessor (#1056).
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the stamp is a check build's"
    )]
    #[should_panic(expected = "is not its granule's 2, so the object it was made for")]
    fn a_stale_reference_to_a_reused_run_fails_its_accessor_check() {
        let mut heap = Heap::new();
        let (stale, fresh) = reused_run(&mut heap);
        let regions = heap.gc.spaces().regions();
        regions.check_stamp(fresh);
        regions.check_stamp(stale);
    }

    /// 5d.1's positive control for a reference to a page inside another run
    /// (#1056): the pages of two objects that died, joined and allocated as
    /// one, where the second's word names no run's start, and the first
    /// word it reads is a live object's.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "a release build drops such a reference"
    )]
    #[should_panic(expected = "a page of the large-object space at which")]
    fn a_stale_reference_into_the_middle_of_a_run_is_refused() {
        let mut heap = Heap::new();
        let first = large(&heap, PAGE_1, fixnum(5));
        let stale = large(&heap, PAGE_1, fixnum(6));
        heap.major(&[]);
        heap.past_quarantine(&[]);
        let fresh = large(&heap, PAGE_2, fixnum(7));
        assert_eq!(addr(fresh), addr(first));
        assert_eq!(addr(stale), addr(first) + BLOCK / 2);
        heap.major(&[fresh, stale]);
    }

    /// Ephemerons take a large key and a large datum as any others: a live
    /// key keeps its datum, and a dead one breaks its ephemeron.
    #[test]
    fn an_ephemeron_holds_large_objects() {
        let mut heap = Heap::new();
        let held = heap.pair(fixnum(1), fixnum(2));
        let key = large(&heap, PAGE_1, fixnum(0));
        let datum = large(&heap, PAGE_1, held);
        let gone = large(&heap, PAGE_1, fixnum(0));
        // The key met before and after its ephemeron.
        for order in [[0usize, 1], [1, 0]] {
            let live = heap.ephemeron(key, datum);
            let dead = heap.ephemeron(gone, datum);
            let words = [key, live];
            heap.major(&[words[order[0]], words[order[1]], dead]);
            assert_eq!((heap.get(live, 1), heap.get(live, 2)), (key, datum));
            assert!(heap.marked(datum) && heap.marked(held));
            assert_eq!((heap.get(dead, 1), heap.get(dead, 2)), (BWP, BWP));
            if order[0] == 0 {
                break;
            }
        }
    }

    /// Past 32 MiB of free pages, a major gives whole blocks of the recycle
    /// cache back to the pool, for either space.
    #[test]
    #[cfg(all(unix, not(miri)))]
    fn the_recycle_cache_keeps_32_mib() {
        let size = 128 << 20;
        let reservation = Reservation::new_in(Box::new(crate::vm::Mmap), size, size).unwrap();
        let mut heap = Heap::over(reservation);
        // 48 MiB of dead objects, 1 MiB and a page each.
        let len = ((1 << 20) + BLOCK / 2) / 8 - 1;
        for _ in 0..48 {
            large(&heap, len, fixnum(0));
        }
        let committed = heap.committed();
        heap.major(&[]);
        heap.past_quarantine(&[]);
        let mark = heap.gc.last_mark();
        assert_eq!(mark.large.cached_pages, 2048);
        assert_eq!(mark.large.objects, 0);
        let returned = committed - 1024;
        assert_eq!(mark.large_swept.returned_blocks, returned);
        // Found empty once, so none of them gives its memory back; but the
        // half blocks past each object's end, which the cache has had since
        // the objects were made, do after a check build's three majors.
        while heap.gc.sweep_slice(0) {}
        let tails = if QUARANTINE { 24 } else { 0 };
        let went = heap.gc.spaces().bytes_decommitted();
        assert_eq!(went, u64::from(tails) * BLOCK as u64);
        assert_eq!(heap.gc.blocks().free, returned + tails);
        // The small-object space takes them, and then the large-object
        // space the rest, as contiguous blocks.
        for k in 0..2 * GRANULES_PER_BLOCK as u64 {
            heap.pair(fixnum(k), fixnum(0));
        }
        let three_quarters = 24 << 20;
        for _ in 0..2 {
            large(&heap, three_quarters / 8 - 1, fixnum(0));
        }
        assert!(heap.committed() <= committed + 768, "one from the cache");
        assert_eq!(heap.gc.spaces().large().objects, 2);
    }

    /// The armed granules of the `words` words of `object`, by number.
    fn armed(heap: &Heap, object: Word, words: usize) -> Vec<usize> {
        let meta = |g: usize| heap.gc.spaces().regions().meta(Heap::at(object, 2 * g));
        let armed = |&g: &usize| meta(g).load() & crate::meta::LOG != 0;
        (0..words.div_ceil(2)).filter(armed).collect()
    }

    fn logged(heap: &Heap) -> Option<Vec<Address>> {
        heap.gc.spaces().logged_granules(heap.mutator.get())
    }

    /// A store of `value` as the word `k` of `object`, past the barrier.
    fn store(heap: &Heap, object: Word, k: usize, value: Word) {
        let slot = heap.gc.spaces().regions().slot(Heap::at(object, k));
        heap.gc.spaces().log_store(heap.mutator.get(), slot);
        slot.store(value);
    }

    /// On a generational heap a major arms every granule of what it marks,
    /// and none of what is made after it; a store into an armed granule logs
    /// it once, and the next major drops the log and arms it again (7a, #1492).
    #[test]
    fn a_major_arms_what_it_marks_and_a_store_logs_a_granule_once() {
        let mut heap = Heap::generational();
        let pair = heap.pair(fixnum(1), fixnum(2));
        let old = heap.old_pair(fixnum(1), fixnum(2));
        let three = heap.vector(&[fixnum(0); 3]);
        let five = heap.vector(&[fixnum(0); 5]);
        let nine = heap.vector(&[fixnum(0); 9]);
        let big = large(&heap, 2047, fixnum(0));
        let all = [
            (pair, 2),
            (old, 2),
            (three, 4),
            (five, 6),
            (nine, 10),
            (big, 2048),
        ];
        for (object, words) in all {
            assert_eq!(armed(&heap, object, words), [0usize; 0], "{object:?}, new");
        }
        let roots = all.map(|(object, _)| object);
        heap.major(&roots);
        for (object, words) in all {
            let every: Vec<usize> = (0..words / 2).collect();
            assert_eq!(armed(&heap, object, words), every, "{object:?}, marked");
        }
        let young = heap.pair(fixnum(3), fixnum(4));
        assert_eq!(armed(&heap, young, 2), [0usize; 0]);
        store(&heap, young, 0, big);
        assert_eq!(logged(&heap), Some(vec![]));
        // Two words of one granule, and one of another.
        store(&heap, nine, 2, young);
        store(&heap, nine, 3, young);
        store(&heap, big, 2047, young);
        let granules = vec![Heap::at(nine, 2), Heap::at(big, 2046)];
        assert_eq!(logged(&heap), Some(granules));
        assert_eq!(armed(&heap, nine, 10), [0, 2, 3, 4]);
        assert_eq!(armed(&heap, big, 2048).len(), 1023);
        heap.major(&roots);
        assert_eq!(logged(&heap), Some(vec![]));
        assert_eq!(armed(&heap, nine, 10).len(), 5);
        assert_eq!(armed(&heap, big, 2048).len(), 1024);
    }

    /// A log that filled up holds nothing until the next major, and says so.
    #[test]
    fn a_full_log_is_dropped_until_the_next_major() {
        use crate::space::log::LOG_LIMIT;
        let mut heap = Heap::generational();
        let v = heap.vector(&[fixnum(0); 2 * LOG_LIMIT + 1]);
        heap.major(&[v]);
        for g in 0..LOG_LIMIT {
            store(&heap, v, 2 * g + 1, v);
        }
        assert_eq!(
            logged(&heap).map(|granules| granules.len()),
            Some(LOG_LIMIT)
        );
        store(&heap, v, 2 * LOG_LIMIT + 1, v);
        assert_eq!(logged(&heap), None);
        heap.major(&[v]);
        assert_eq!(logged(&heap), Some(vec![]));
    }

    /// A large object made where one died starts with no granule armed, and a
    /// heap that is not generational arms nothing.
    #[test]
    fn a_dead_large_object_leaves_no_granule_armed() {
        let mut heap = Heap::generational();
        let dead = large(&heap, 2047, fixnum(0));
        heap.major(&[dead]);
        assert_eq!(armed(&heap, dead, 2048).len(), 1024);
        heap.major(&[]);
        assert_eq!(armed(&heap, dead, 2048), [0usize; 0]);
        let mut heap = Heap::new();
        let kept = large(&heap, 2047, fixnum(0));
        heap.major(&[kept]);
        assert_eq!(armed(&heap, kept, 2048), [0usize; 0]);
    }

    /// The take of a run's blocks lifts the protection of the runs of
    /// blocks they are in before anything is written there.
    #[test]
    #[cfg(all(unix, not(miri), any(debug_assertions, feature = "gc-check")))]
    fn a_large_object_is_allocated_over_a_protected_run() {
        use crate::space::blocks::block_flags;
        let (heap, _) = two_free_runs();
        let regions = heap.gc.spaces().regions();
        let protected =
            |b: u32| regions.entry(BlockIndex::new(b)).flags() & block_flags::PROTECTED != 0;
        assert!((0..2 * RUN_BLOCKS).all(protected));
        let committed = heap.committed();
        let len = 3 * BLOCK / 8;
        let v = large(&heap, len, fixnum(9));
        assert_eq!(addr(v), regions.data_base().get());
        assert_eq!(heap.get(v, len), fixnum(9));
        assert_eq!(heap.committed(), committed);
        assert!((0..RUN_BLOCKS).all(|b| !protected(b)) && protected(RUN_BLOCKS));
    }
}
