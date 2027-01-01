//! The byte account (#606, `PRD/GC_PRD.md` §15): what each object costs the
//! collection trigger, and the totals `(gc-stats)` reports.
//!
//! The trigger used to count objects, so a 100,000-element vector cost it
//! what a pair costs, and a VM continuation's snapshot of a thousand frames
//! cost it one slot. Now it counts **bytes**, an object's as its allocation
//! buffer is refilled (5e.4, #1057; `docs/GC_DESIGN.md` §6): an object's own,
//! a vector's elements, a string's characters, a record's fields, a VM
//! continuation's words (#945), a bytevector's bytes and a bignum's limbs
//! among them, and its *payload*, the memory it owns outright outside the
//! heap — a tree-walker capture's own allocation and stacks, a macro's
//! relinks. An object's size is its layout's, and one function measures each
//! payload, which allocation and marking both call, so what an object was
//! charged at birth is what marking counts while it lives.
//! The frames a tree-walker closure or capture holds are not its payload:
//! the frame account charges them at capture, counts them at mark and
//! settles them after the sweep, on terms of its own (**Frames**, below), and
//! there what marking counts can differ from what capture charged.
//!
//! **Payloads do not grow after allocation**, so no growth is charged for
//! them (a frame can, and the frame account charges it at the define, below).
//! A vector's, a string's and a bytevector's length is in its header, which
//! nothing writes after its allocation; a record's field count and a
//! closure's free variables are fixed at construction, and the heap writes
//! them in place; a `values` object and a continuation's snapshot are never
//! written after allocation. A parameter's value is a field of it (#930): a
//! `parameterize` saves and restores it through `%parameterize-swap!`, in
//! its own frames.
//!
//! **Shared `Rc` payloads are not charged to their object** — a procedure's
//! body and environment, a macro's body and frames, a library, an
//! environment specifier's environment (a host payload since #992), a
//! tree-walker closure's frame and a tree-walker capture's
//! frames and levels, which are `Rc` links shared with every other capture.
//! Attributing them to one object would charge the same memory once per
//! object that names it. What a namespace holds GC_PRD §15 charges as
//! **external bytes**, once per holder; so is a macro's body, once, by its
//! host payload, from its registration until classification queues it
//! (`CompiledMacro::heap_bytes`; #1026, Q4 (a), the owner's ruling of
//! 2026-12-04). A frame a tree-walker payload or a macro captured, the
//! frame account charges once an epoch (below). A namespace —
//! an environment made without a parent (the global environment, a
//! library's, and those `environment` and the R5RS constructors build) or a
//! host namespace, whose parent is the global one (#835) — charges its own
//! tables, once when it is made and again as they grow, and gives them back
//! when it drops (#615; `Environment`'s `NamespaceCharge` says what it
//! counts). So does the heap's scope-set table (#788), which holds each set
//! an identifier carries once: an identifier holds its set's id, and
//! the table charges what it holds beyond the empty set's entry as it grows,
//! and gives it back as the sweep frees sets and it shrinks.
//! [`Heap::charge_external_bytes`] is the entry point
//! for a holder with the heap in hand, and an [`ExternalBytes`] handle for
//! one without: the handle needs no heap borrow, because such a holder
//! usually dies when the last `Rc` naming it drops, and that can be in the
//! drain, where a macro's body drops (#1026), or at classification, which
//! has the heap whole, where a namespace only dead host
//! payload entries hold gives its charge up (ruling 6 (iv) on #782, #992),
//! and a namespace's tables grow wherever a definition lands. The sweep
//! settles L after classification, so what that gave back is out of the L it
//! sets. A holder that a backend
//! drops after the sweep, in its own work after the collection, gives back
//! later than that: on the VM a namespace whose last holder is a dead unit's
//! link table drops at code release (#836). So the collection's finish
//! settles L again from the external bytes held then
//! ([`Heap::settle_live_bytes`]), and what the backend's work gave back is
//! out of L too.
//!
//! **An open file port** (#607, GC_PRD §9.6 F3) is charged
//! [`FILE_PORT_BYTES`] of external bytes for its buffer, and counted toward
//! **descriptor pressure**: the file ports opened since the last collection
//! and not closed since. When that count reaches the installed
//! [`GcThreshold::descriptors`], `min(128, RLIMIT_NOFILE / 4)`
//! ([`descriptor_pressure_threshold`]), the heap posts a collection, which
//! closes the dead ones: it queues each dead file port's object with the
//! `FinalRegistry`, and the drain after it takes the entry out of the heap's
//! `PortTable`, and a port's file closes as its last `Rc` drops (#785). A
//! port holds only the entry's number, so its payload is charged
//! nothing. A [`FilePortCharge`] that the port's data holds gives both back
//! when the port closes, explicitly or by dropping, or when the collection
//! that queues it takes the charge out first, with no heap borrow. The
//! rule for every kind the registry finalizes: what a queued entry holds
//! outside the heap leaves the external bytes at classification, before
//! the sweep settles L, so L counts nothing dead. A
//! loop that closes what it opens never reaches the descriptor threshold,
//! though its charges still count toward the byte trigger like the
//! allocations they stand for; one that drops its ports collects every
//! `threshold` opens rather than running out of descriptors, and an open
//! that runs out anyway collects at its call and tries once more
//! (`patina_primitives::Step::Collect`).
//!
//! **Frames** (#991, ruling 6 on #782). A tree-walker closure's payload,
//! its object's, is nothing: its lambda's shape is code (#989), and
//! its slab entry the host payload table's capacity (#990). A capture's is
//! its `Rc<CpsContinuation>` allocation and the three stacks it copies
//! ([`cps_continuation_payload`]). What they hold beside that, the frames
//! they captured, is the **frame account**'s, and so, on either backend,
//! are a macro's definition frame and each foreign expansion's frame
//! (`Heap::alloc_macro_with_relinks`, #1026), and a raw frame a host's
//! environment specifier holds (#1003). A frame is charged once, at
//! its first capture in an epoch, at what it holds
//! (`Environment::frame_bytes`), parent-first with every ancestor not yet
//! charged (`Environment::charge_captured`), into `bytes-allocated` and the
//! trigger (`Heap::note_frames`); a capture also charges each continuation
//! level it is the first in the epoch to take, at the level's two
//! continuation entries (`LEVEL_LINK_BYTES`, `CpsContinuation::charge_levels`).
//! A frame's stamp names the epoch it is charged in, and a level flag. Each
//! collection's marking counts every captured frame it reaches into L,
//! once (`Environment::count_at_mark`), and re-stamps it for the epoch the
//! sweep starts, so a later capture does not charge it again; a frame only
//! dead payloads reached is not counted. A level's links are counted only
//! where marking reaches the frame as the level of a continuation it found
//! live (`Environment::count_level_at_mark`), so the links of a capture that
//! died leave L though a closure keeps its frame. A define that grows a
//! frame charged this epoch charges the growth at once (4f.6b,
//! `Environment::charge_growth`), through the namespace's handle, since it
//! has no heap, against an epoch mirrored for it (`SharedCounts::frame_epoch`).
//! The collection's driver settles the account after the sweep
//! ([`ByteAccount`]'s doc; `Heap::settle_frames`, which left the sweep at
//! 5a.3, Q1 (A) on #1053): what it held and charged against what marking
//! counted, the excess given back, and no shortfall, which a check build
//! asserts at every collection beside a per-frame recount
//! ([`FrameLedger`]). A chain of wrappers with no frame is not charged, and
//! its code is on an account of its own ([`CodeCharge`], #1354). Until #991
//! a closure was charged an estimate of one frame, `CAPTURED_FRAME_BYTES` (#637),
//! and a capture an estimate of each level, `CAPTURED_LEVEL_BYTES` (#656),
//! under a latch that never cleared; before
//! those, charged their objects alone, closure-heavy programs peaked at
//! 64–126 MB under the 8 MiB interval, and 6,000 captures at the bottom of
//! a 1,000-deep recursion made no collection and peaked at 5.36 GiB.
//!
//! Until #990 the closure's payload had a path of its own through
//! allocation, marking and sweep, whose non-leaf arm measured +0.16–0.40%
//! instructions on the VM's allocation-heavy loops (#637); since #990 a
//! closure is a variant of its own with a constant arm, a leaf.
//!
//! The policy that reads the account lives in the collector
//! (`MajorGc::auto_threshold` in `gc.rs`): the next collection
//! after `max(8 MiB, 2·L)` bytes, L being the bytes the last collection
//! found live, here without compiled code, half of which is the least it
//! waits for (#1354), half as many again while the boost is on (`Boost`
//! there, 5e.4, #1057). An object over 8 KiB counts toward it by the 16 KiB pages it
//! takes, though its charge is its own bytes: what it leaves of its last
//! page comes off the threshold (`Heap::pace_by_pages`, 5d.6). L is the
//! sweep's until the backend finishes the collection
//! (`GcController::finish_collection`), which settles it once the backend's
//! own work has given back what it holds for the dead, and arms the
//! threshold again from the settled L: an L that counted a dead namespace
//! put each collection further off than the one before, by about 1.76 times
//! in a loop that made nothing else, so its garbage grew without bound.
//! `PATINA_GC_STRESS` counts polls, not bytes ([`GcThreshold`]; allocations
//! until 5e.4, #1057).
//! Descriptor pressure applies in every mode that collects on its own, and
//! not under `PATINA_GC=0`.

use std::cell::Cell;
use std::mem::size_of;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::OnceLock;

use super::mutator::{Carrier, event};
use super::{Heap, add};
use crate::cont_value::PromptFrame;
use crate::continuation::{CpsContinuation, DynamicWindRecord};
use crate::environment::RC_COUNTS;
use crate::tagged_value::TaggedValue;

/// Bytes of one pair slot: the whole of a pair.
pub const PAIR_SLOT_BYTES: usize = size_of::<(TaggedValue, TaggedValue)>();

/// What an open file port is charged as external bytes (#607): its buffer,
/// at the 8 KiB capacity that `NativeFs` gives the `BufReader` and
/// `BufWriter` under it (`std`'s default), the figure GC_PRD §9.6 F3 sets.
pub const FILE_PORT_BYTES: usize = 8 * 1024;

/// Descriptor pressure's cap: the file ports opened since the last
/// collection, and not closed, that post one however high the descriptor
/// limit is.
const DESCRIPTOR_PRESSURE_CAP: usize = 128;

/// How many file ports opened since the last collection, and not closed
/// since, post a collection (#607): `min(128, RLIMIT_NOFILE / 4)`, at least
/// one. The soft limit is read once per process, when the first collector
/// installs its threshold; a program that changes it later is not followed.
/// Where there is no such limit to read (not a Unix), the cap alone.
pub fn descriptor_pressure_threshold() -> usize {
    static THRESHOLD: OnceLock<usize> = OnceLock::new();
    *THRESHOLD.get_or_init(|| {
        descriptor_limit()
            .map_or(DESCRIPTOR_PRESSURE_CAP, |limit| {
                DESCRIPTOR_PRESSURE_CAP.min(limit / 4)
            })
            .max(1)
    })
}

/// The soft `RLIMIT_NOFILE`, or `None` where it is unlimited or cannot be
/// read. Read at each call; [`descriptor_pressure_threshold`] keeps the
/// value it read first.
#[cfg(unix)]
pub fn descriptor_limit() -> Option<usize> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes the one `rlimit` it is given, which lives
    // for the call, and reads nothing else.
    let status = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) };
    if status != 0 || limit.rlim_cur == libc::RLIM_INFINITY {
        return None;
    }
    Some(usize::try_from(limit.rlim_cur).unwrap_or(usize::MAX))
}

/// No descriptor limit to read.
#[cfg(not(unix))]
pub fn descriptor_limit() -> Option<usize> {
    None
}

/// A tree-walker capture's payload: its `Rc<CpsContinuation>` allocation
/// and the two stacks it copies, at capacity. Exact. Its frames and the
/// links of the levels it holds are the frame account's (#991,
/// `CpsContinuation::charge_levels`), so the capture's heap object is
/// charged only this beside its granule. Nothing changes the stacks once the
/// capture is made, so marking measures it again and gets the same.
pub(crate) fn cps_continuation_payload(k: &CpsContinuation) -> usize {
    RC_COUNTS
        + size_of::<CpsContinuation>()
        + k.dynamic_winds.capacity() * size_of::<DynamicWindRecord>()
        + k.prompt_stack.capacity() * size_of::<PromptFrame>()
}

/// What raises the collection-pending flag: polls since the last collection
/// reaching `polls`, bytes allocated reaching `bytes`, or file ports opened
/// and not closed reaching `descriptors`, whichever comes first. The mode
/// made concrete (`GcController::current_threshold`): the adaptive default
/// counts bytes, `PATINA_GC_STRESS` polls, and zeal's threshold of no polls
/// is already crossed; each of them counts descriptors too, and
/// `PATINA_GC=0` counts nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GcThreshold {
    /// Counted down in the carrier's `ticks` (`patina_gc::Mutator::tick`),
    /// which stops at `i32::MAX` of them. Until 5e.4 (#1057) stress counted
    /// allocations.
    pub polls: usize,
    /// Allocations, which only the census build compares: its nurseries
    /// (`GcMode::Nursery`).
    pub allocations: usize,
    pub bytes: usize,
    /// Descriptor pressure's threshold (#607): file ports opened since the
    /// last collection and not closed since. Compared where a file port is
    /// charged ([`Heap::charge_file_port`]).
    pub descriptors: usize,
}

impl GcThreshold {
    /// Never crossed: only `(gc)` raises the flag.
    pub const NEVER: Self = Self {
        polls: usize::MAX,
        allocations: usize::MAX,
        bytes: usize::MAX,
        descriptors: usize::MAX,
    };

    /// Crossed at the `n`th poll, or already, with an `n` of 0.
    pub const fn polls(n: usize) -> Self {
        Self {
            polls: n,
            ..Self::NEVER
        }
    }

    /// Crossed after `n` allocations, whatever their size, in a census
    /// build; in any other nothing counts toward it.
    pub const fn allocations(n: usize) -> Self {
        Self {
            allocations: n,
            ..Self::NEVER
        }
    }

    /// Crossed after `n` bytes of allocation.
    pub const fn bytes(n: usize) -> Self {
        Self {
            bytes: n,
            ..Self::NEVER
        }
    }

    /// This threshold, crossed also when `n` file ports opened since the last
    /// collection are still open.
    pub const fn with_descriptors(self, n: usize) -> Self {
        Self {
            descriptors: n,
            ..self
        }
    }
}

/// The heap's byte totals. Allocation adds to the shared `since_gc`; a sweep
/// moves that into `through_last_gc`, adds what it freed to `reclaimed` and
/// records what marking found live as `live`.
///
/// **The frame account** (#991, ruling 6 on #782). A frame a payload
/// captures is charged at its first capture in an epoch
/// (`Heap::note_frames`, into `frames_charged`), counted by each marking
/// that reaches it (`Environment::count_at_mark`, into L), and settled by
/// the collection's driver once the sweep is done (`Heap::settle_frames`,
/// the sweep's until 5a.3; Q1 (A) on #1053): what the account held at the
/// last collection and has charged
/// since, `frames_held + frames_charged` and the growth of frames charged
/// this epoch (`SharedCounts::frames_grown`, charged at the define since
/// 4f.6b), against what this marking counted. The excess is given back — the
/// frames only dead payloads reached, or none — as external bytes are, so it
/// is not in `reclaimed` (5c.11, #1055). There is no shortfall in a
/// correct run, and a check build asserts so, with a per-frame recount
/// ([`FrameLedger`]); release books one, which only a stale stamp aliasing
/// the epoch after a whole wrap could make, as allocated before this
/// collection. So the account never double counts:
///
/// 1. every frame byte entering `bytes-allocated` enters `frames_charged`
///    at capture or `frames_grown` at the define;
/// 2. at each collection `frames_held + frames_charged` is redistributed in
///    full: what was counted stays in L as the new `frames_held`, the rest
///    leaves the account;
/// 3. L counts each frame at most once (the walk state's `seen_envs`), and each
///    level's links at most once, where marking reaches the frame as a live
///    continuation's level (`Environment::count_level_at_mark`), and
///    replaces `frames_held` rather than adding to it.
///
/// After every collection allocated = reclaimed + L + the external bytes
/// given back, those frames' among them. A frame is never
/// charged twice in one epoch (its stamp), and one carried from an earlier
/// epoch is re-stamped by the marking that counts it, so it is not charged
/// again.
#[derive(Debug)]
pub(super) struct ByteAccount {
    /// The counts a holder of external bytes writes, shared with every
    /// [`ExternalBytes`] handle.
    pub(super) shared: Rc<SharedCounts>,
    /// Bytes charged before the last collection.
    pub(super) through_last_gc: u64,
    /// Bytes the collections have freed: each dead object's slot and
    /// payload, measured at its death.
    pub(super) reclaimed: u64,
    /// L: the bytes the last collection found live, the external bytes held
    /// when it was finished included, or when it swept if no backend has
    /// finished it ([`Heap::settle_live_bytes`]). Zero before the first
    /// collection.
    pub(super) live: Cell<usize>,
    /// The frame epoch (#991): what a frame's stamp names when it is in the
    /// frame account. Starts at 1 — 0 is never an epoch — and advances at
    /// every sweep, teardown's included, wrapping after `EPOCH_MAX` to 1
    /// (`environment::next_epoch`). Not `gc_collections`, which teardown
    /// restores, and which a stamp's 29 bits could not hold.
    pub(super) frame_epoch: u32,
    /// The markings begun on this heap, in a check build: a marking
    /// re-stamps the frames it counts for the epoch its sweep starts, so it
    /// is a pair with that sweep, and `Heap::sweep` checks that its mark
    /// bits are the last marking's (`MarkBits`' `marking`), of this epoch.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(super) markings: Cell<u64>,
    /// Frame bytes charged at capture since the last sweep
    /// (`Heap::note_frames`): captures only. A frame's growth after its
    /// charge is `SharedCounts::frames_grown`, charged where no heap is.
    pub(super) frames_charged: Cell<usize>,
    /// Frame bytes the last marking counted, and L holds.
    pub(super) frames_held: usize,
    /// Frame bytes the settlements have let go, for the tests' balance.
    #[cfg(test)]
    pub(super) frames_released: u64,
}

impl ByteAccount {
    /// An empty account that posts a collection to `mutator`, the heap's
    /// carrier, when an external charge crosses the byte threshold.
    pub(super) fn new(mutator: Pin<Rc<Carrier>>) -> Self {
        Self {
            shared: Rc::new(SharedCounts {
                since_gc: Cell::new(0),
                external: Cell::new(0),
                threshold: Cell::new(usize::MAX),
                mutator,
                descriptors: Cell::new(0),
                open_file_ports: Cell::new(0),
                cycle: Cell::new(0),
                posted: Cell::new(None),
                open_window: Cell::new(None),
                wait_site: Cell::new(None),
                namespaces: Cell::new(0),
                binding_records: Cell::new(0),
                cells: Cell::new(0),
                code_units: Cell::new(0),
                code: Cell::new(0),
                introduced: Cell::new(false),
                idle: Cell::new(super::idle::Backoff::START),
                limit: Cell::new(super::limit::Limit::NONE),
                blocks_seen: Cell::new(0),
                external_room: Cell::new(isize::MAX),
                external_over: Cell::new(false),
                overdue_at: Cell::new(usize::MAX),
                room_asked: Cell::new(0),
                kept: Cell::default(),
                frame_epoch: Cell::new(1),
                frames_grown: Cell::new(0),
                #[cfg(any(debug_assertions, feature = "gc-check"))]
                frame_ledger: std::cell::RefCell::new(FrameLedger::default()),
            }),
            through_last_gc: 0,
            reclaimed: 0,
            live: Cell::new(0),
            frame_epoch: 1,
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            markings: Cell::new(0),
            frames_charged: Cell::new(0),
            frames_held: 0,
            #[cfg(test)]
            frames_released: 0,
        }
    }

    /// A handle to this account's external bytes, for a holder made with
    /// the heap, before the heap exists to answer
    /// [`Heap::external_bytes_handle`]: the scope-set table (#788).
    pub(super) fn external_bytes_handle(&self) -> ExternalBytes {
        ExternalBytes(Rc::clone(&self.shared))
    }
}

/// The part of the byte account that a holder outside the heap writes, so
/// that charging or giving back external bytes needs no heap borrow (#615).
///
/// The trigger's count is here and not on the heap because a namespace
/// charges as its tables grow, and a table grows wherever a definition
/// lands, some of them under a heap borrow; the byte threshold and the
/// pending flag are here so that such a charge raises the flag the moment
/// it crosses, as an allocation does, rather than at the next allocation.
#[derive(Debug)]
pub(super) struct SharedCounts {
    /// Bytes charged since the last collection, by allocations and external
    /// charges both: what the trigger compares.
    pub(super) since_gc: Cell<usize>,
    /// Bytes held outside the heap on behalf of its objects, now.
    pub(super) external: Cell<usize>,
    /// The installed [`GcThreshold::bytes`]: `Heap::set_gc_threshold` writes
    /// it, and an external charge compares `since_gc` against it.
    pub(super) threshold: Cell<usize>,
    /// The heap's carrier, where a charge that crosses the threshold posts
    /// the collection (`Heap::mutator`, #699).
    pub(super) mutator: Pin<Rc<Carrier>>,
    /// Descriptor pressure (#607): the file ports opened since the last
    /// collection and not closed since. Here rather than on the heap because
    /// a port's charge is given back inside a collection, at classification
    /// (#785), or wherever its last `Rc` drops, and its [`FilePortCharge`]
    /// takes itself off with no heap borrow.
    pub(super) descriptors: Cell<usize>,
    /// The file ports open now, opened in any cycle: the use of the
    /// descriptor limit, `RLIMIT_NOFILE`, as far as the heap's ports go.
    /// Here for the reason `descriptors` is.
    pub(super) open_file_ports: Cell<usize>,
    /// Collections so far, as the sweep counts them when it resets
    /// `descriptors`: a [`FilePortCharge`] records the cycle it was made in,
    /// so that closing a port an earlier collection found live does not take
    /// off one opened since.
    pub(super) cycle: Cell<u64>,
    /// When the pending flag last rose from down, and the bytes charged
    /// then (#648): the start of the wait that K16's first high-water mark
    /// and the time to safepoint measure. Taken by the collection.
    pub(super) posted: Cell<Option<(usize, std::time::Instant)>>,
    /// The site of the deferral window open now (`NoGcScope::enter`),
    /// mirrored here so that a post with no heap to hand sees it.
    pub(super) open_window: Cell<Option<&'static std::panic::Location<'static>>>,
    /// The first deferral window that held the collection pending now:
    /// open when it was posted, or opened while it waited.
    pub(super) wait_site: Cell<Option<&'static std::panic::Location<'static>>>,
    /// The live namespaces (`Environment`'s `NamespaceCharge`), counted
    /// when one is made and when its charge is given up, at classification
    /// or at its drop (#992): here for the reason the external bytes are,
    /// since either can be inside a collection, which has the heap whole.
    pub(super) namespaces: Cell<usize>,
    /// The binding records the live namespaces hold (#834): a running sum,
    /// raised as a namespace makes one and lowered by its records when it
    /// drops.
    pub(super) binding_records: Cell<usize>,
    /// The cells of their own the live namespaces' records name now (#834):
    /// a running sum, raised as a namespace makes one, lowered when one of
    /// its records is re-pointed away from its own cell, and by its cells
    /// when it drops.
    pub(super) cells: Cell<usize>,
    /// The code units the VM has loaded and not released (#836): its count,
    /// written whenever its table of units changes ([`Heap::set_code_units`]).
    /// Here rather than a field of `Heap`, where one more field moves the
    /// allocator's hot fields (`HandleTable`'s `root_set` has the
    /// measurement).
    pub(super) code_units: Cell<usize>,
    /// The part of `external` that is compiled code's ([`CodeCharge`]).
    pub(super) code: Cell<usize>,
    /// Whether a namespace of the heap ever held a definition weakly, one a
    /// macro introduced at top level (5c.9, #1055): whether a marking keeps
    /// a watch on scopes. It latches on. Here for the reason `code_units` is.
    pub(super) introduced: Cell<bool>,
    /// When a wait may next bring an idle collection (5e.6, #1057;
    /// `heap/idle.rs`). Here for the reason `code_units` is.
    pub(super) idle: Cell<super::idle::Backoff>,
    /// The heap's limit (5e.7, #1057; `heap/limit.rs`). Here for the reason
    /// `code_units` is, as the next is.
    pub(super) limit: Cell<super::limit::Limit>,
    /// The blocks that held memory when a refill last looked whether the
    /// heap had grown (`Heap::note_growth`).
    pub(super) blocks_seen: Cell<u32>,
    /// What may be charged outside the heap, no block more or less, before
    /// a collection is posted for its limit's sake: what
    /// `Heap::keep_to_limit` left, and under 0 once it was more.
    pub(super) external_room: Cell<isize>,
    /// Whether it was since then, so that the collection it posted gives the
    /// free blocks' memory back.
    pub(super) external_over: Cell<bool>,
    /// What [`Self::since_gc`] reads where the collection posted is overdue
    /// (`Heap::collection_overdue`): [`WAIT_BOUND`](super::telemetry::WAIT_BOUND)
    /// after its post, or at once in the reserve of the heap's limit. A word
    /// of its own, since a VM return asks while one waits.
    pub(super) overdue_at: Cell<usize>,
    /// The collections the call in hand has had for want of room
    /// (`Heap::room_for`; 5e.8, #1057).
    pub(super) room_asked: Cell<u8>,
    /// What the last collection that found less than half of the limit live
    /// kept (`Heap::what_grew`; 5g.3, #1059).
    pub(super) kept: Cell<super::limit::Kept>,
    /// The frame epoch now (#991), mirrored from `ByteAccount::frame_epoch`
    /// for the growth charge, which has no heap (`Environment::charge_growth`):
    /// written where that is, at the sweep and by `set_frame_epoch_for_test`.
    pub(super) frame_epoch: Cell<u32>,
    /// Bytes frames charged this epoch have grown by since the last sweep
    /// (#991, 4f.6b): a define into a frame charged this epoch, charged as it
    /// grows ([`ExternalBytes::charge_frame_growth`]). The driver settles it
    /// with `ByteAccount::frames_charged` (`Heap::settle_frames`).
    pub(super) frames_grown: Cell<usize>,
    /// The frame account's per-frame recount, in a check build
    /// ([`FrameLedger`]).
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(super) frame_ledger: std::cell::RefCell<FrameLedger>,
}

impl SharedCounts {
    /// Post a collection to the carrier. When none was posted, note when and
    /// where it was (#648): once per collection cycle, so allocation does no
    /// new work while the post stands.
    ///
    /// A holder's, which has no heap to take the room of its buffers off the
    /// count: the wait it starts can read short by that room (5e.4, #1057).
    pub(super) fn raise_pending(&self) {
        self.raise_pending_at(self.since_gc.get());
    }

    /// [`Self::raise_pending`] at `since_gc`, the bytes allocated since the
    /// last collection.
    #[inline]
    pub(super) fn raise_pending_at(&self, since_gc: usize) {
        if !self.mutator.gc_posted() {
            self.note_posted(since_gc);
            self.mutator.post(event::GC_MAJOR);
        }
    }

    #[cold]
    #[inline(never)]
    fn note_posted(&self, since_gc: usize) {
        self.posted.set(Some((since_gc, std::time::Instant::now())));
        if self.overdue_at.get() != 0 {
            self.overdue_at
                .set(since_gc.saturating_add(super::telemetry::WAIT_BOUND));
        }
        if self.wait_site.get().is_none() {
            self.wait_site.set(self.open_window.get());
        }
    }

    /// Count `bytes` toward the next collection, and answer the count for
    /// the caller to compare. Saturating, so a size an embedder got wrong
    /// cannot wrap the count past the threshold and put the collection off.
    #[inline]
    pub(super) fn count(&self, bytes: usize) -> usize {
        let since_gc = self.since_gc.get().saturating_add(bytes);
        self.since_gc.set(since_gc);
        since_gc
    }

    /// Take `bytes` handed out and never used back off the count
    /// ([`Heap::settle_refills`]). A count that saturated stays so.
    pub(super) fn uncount(&self, bytes: usize) {
        let since_gc = self.since_gc.get();
        if since_gc != usize::MAX {
            self.since_gc.set(since_gc - bytes);
        }
    }

    /// Hold `bytes` more outside the heap and count them like an
    /// allocation, raising the pending flag if they cross the byte threshold,
    /// or bring the heap near its limit.
    fn charge_external(&self, bytes: usize) {
        self.external.set(self.external.get().saturating_add(bytes));
        self.charge_outside(bytes);
    }

    /// Count `bytes` held outside the heap, external bytes or a frame's, as
    /// [`Self::charge_external`] says.
    #[inline]
    fn charge_outside(&self, bytes: usize) {
        let paced = self.count(bytes) >= self.threshold.get();
        if self.take_external_room(bytes) || paced {
            self.raise_pending();
        }
    }

    /// `bytes` more are held outside the heap: whether they bring it near
    /// its limit (`Heap::keep_to_limit`).
    #[inline]
    pub(super) fn take_external_room(&self, bytes: usize) -> bool {
        let bytes = isize::try_from(bytes).unwrap_or(isize::MAX);
        let room = self.external_room.get().saturating_sub(bytes);
        self.external_room.set(room);
        if room < 0 {
            self.external_over.set(true);
            self.overdue_at.set(0);
        }
        room < 0
    }

    /// Hold `bytes` fewer outside the heap ([`ExternalBytes::release`]).
    fn release_external(&self, bytes: usize) {
        let held = self.external.get();
        debug_assert!(
            bytes <= held,
            "released {bytes} external bytes, but only {held} are charged"
        );
        self.external.set(held.saturating_sub(bytes));
        let bytes = isize::try_from(bytes).unwrap_or(isize::MAX);
        (self.external_room).set(self.external_room.get().saturating_add(bytes));
    }

    /// The sweep's part of descriptor pressure: the ports opened before this
    /// collection that it found live count toward no later one.
    pub(super) fn start_cycle(&self) {
        self.descriptors.set(0);
        self.cycle.set(self.cycle.get().wrapping_add(1));
    }

    /// The bytes frames charged this epoch have grown by since the last
    /// sweep (#991, 4f.6b): `host-frame-bytes`' third term.
    #[inline]
    pub(super) fn frames_grown(&self) -> usize {
        self.frames_grown.get()
    }

    /// Marking counted `bytes` for the frame numbered `env_id`, charged in
    /// `epoch`, the collection's (#991, the recount's (F)): the ledger holds
    /// that frame at exactly those bytes for this epoch, booked when it was
    /// charged or carried from the last marking, with every growth since.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(super) fn ledger_count(&self, env_id: u64, epoch: u32, bytes: usize) {
        let mut ledger = self.frame_ledger.borrow_mut();
        let entry = ledger.frames.get(&env_id).map(|e| (e.epoch, e.bytes));
        assert!(
            entry == Some((epoch, bytes)),
            "the frame account's recount: frame {env_id} counted {bytes} at mark, booked {entry:?}"
        );
        let first = ledger.next.insert(env_id, bytes).is_none();
        assert!(
            first,
            "the frame account's recount: frame {env_id} counted twice in one marking"
        );
        ledger.next_total += bytes;
    }

    /// Marking counted `bytes` of level links (#991): into what the
    /// marking in progress counted in all.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(super) fn ledger_count_links(&self, bytes: usize) {
        self.frame_ledger.borrow_mut().next_total += bytes;
    }

    /// The settlement's check of the frame account (#991, 4f.6b; ruling 6),
    /// in a check build, before it settles (`Heap::settle_frames`, the
    /// driver's step after the sweep since 5a.3): `before`, what the account
    /// held and has charged since, against `counted`, what this marking
    /// counted. In this order:
    ///
    /// - **(N)** the settlement is never negative: every live frame's bytes
    ///   are in the account, its growth charged at the define. One
    ///   exemption, which no check build reaches: a frame alive and
    ///   unreached for a whole wrap of `EPOCH_MAX` collections keeps a stamp
    ///   that may alias the epoch (`Environment::count_at_mark`), which
    ///   release books as allocated;
    /// - **(R)** the account equals the ledger: what the heap charged at a
    ///   capture (`Heap::note_frames`) against what the environments booked
    ///   frame by frame as they stamped each (`Environment::charge_chain`,
    ///   `Environment::mark_level`), and the growth charged, which the
    ///   ledger books from the same figure and checks by measuring the frame
    ///   again ([`ExternalBytes::ledger_grow`]'s (G));
    /// - **(M)** every byte marking counted went through the ledger, frame
    ///   by frame, where (F) checked it ([`SharedCounts::ledger_count`]):
    ///   both sides are written from one figure at each counting site, so
    ///   this guards a counting site that skips the ledger, not the figure.
    ///
    /// The independent recount is (F) and (G), each of which measures the
    /// frame again ([`FrameLedger`]); (R) and (M) check that every charge
    /// and every count was booked frame by frame.
    ///
    /// Then the ledger takes what this marking counted as what it carries
    /// into `next`, the epoch the sweep starts. A heap's teardown marks
    /// nothing and is no collection, so it checks nothing — `counted` is 0,
    /// which makes (N) hold of any account — and only rolls the ledger over:
    /// a unit test may charge a frame bare (`Environment::charge_captured`
    /// with no booking) and drop its heap.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(super) fn check_frame_settlement(
        &self,
        before: usize,
        counted: usize,
        next: u32,
        teardown: bool,
    ) {
        let mut ledger = self.frame_ledger.borrow_mut();
        if !teardown {
            assert!(
                before >= counted,
                "a negative frame settlement: the account held {before}, marking counted {counted}"
            );
            assert_eq!(
                ledger.booked, before,
                "the frame account's recount: the account holds {before}, the ledger {}",
                ledger.booked
            );
            assert_eq!(
                ledger.next_total, counted,
                "the frame account's recount: marking counted {counted}, the ledger {}",
                ledger.next_total
            );
        }
        let counted_frames = std::mem::take(&mut ledger.next);
        ledger.frames = counted_frames
            .into_iter()
            .map(|(id, bytes)| {
                let entry = LedgerEntry {
                    epoch: next,
                    bytes,
                    checked: bytes,
                };
                (id, entry)
            })
            .collect();
        ledger.booked = counted;
        ledger.next_total = 0;
    }
}

/// The frame account's independent recount (#991, 4f.6b; ruling 6: "a check
/// build asserts the account against an independent recount"), in a check
/// build. Marking cannot run twice, and a walk of the live frames cannot see
/// the frames charged and dead before the collection, so the recount is a
/// ledger, written on the environments' side at the points that stamp and
/// measure a frame — `Environment::charge_chain`, `Environment::mark_level`
/// and `Environment::charge_growth` — where the account is written on the
/// heap's, by `Heap::note_frames` and [`ExternalBytes::charge_frame_growth`],
/// and marking measures each frame again (`Environment::count_at_mark`).
/// Keyed by `Environment::env_id`, which is never reused, and not a field
/// of `Environment`, whose size `frame_bytes` counts.
///
/// What is independent of the account is the measuring: marking's (F)
/// ([`SharedCounts::ledger_count`]) and the growth's (G)
/// ([`ExternalBytes::ledger_grow`]) each take a frame's `frame_bytes` again
/// and hold it to what the ledger booked for it, so growth left uncharged,
/// a growth charged the wrong delta, or a term of `frame_bytes` that
/// capture and marking disagree on, fails at the frame's next charged
/// growth or the next marking that reaches it, whichever comes first; a
/// frame that dies first is checked by neither. The bookkeeping checks are
/// the settlement's (R) and (M) ([`SharedCounts::check_frame_settlement`]): a
/// capture stamped and not booked, or booked twice, breaks (R) — and twice
/// in one epoch panics at the second booking; a frame counted twice in one
/// marking panics at the second count.
#[cfg(any(debug_assertions, feature = "gc-check"))]
#[derive(Debug, Default)]
pub(super) struct FrameLedger {
    /// Each frame in the account, by its number.
    frames: rustc_hash::FxHashMap<u64, LedgerEntry>,
    /// Everything booked since the last settlement, and what that settlement
    /// carried.
    booked: usize,
    /// What the marking in progress counted, per frame, and in all, frames
    /// and level links.
    next: rustc_hash::FxHashMap<u64, usize>,
    next_total: usize,
}

/// A frame in the recount's ledger (#991, [`FrameLedger`]).
#[cfg(any(debug_assertions, feature = "gc-check"))]
#[derive(Debug, Clone, Copy)]
struct LedgerEntry {
    /// The epoch the account holds the frame in.
    epoch: u32,
    /// The bytes booked for it: its charge or its count, and its growth
    /// since.
    bytes: usize,
    /// What `bytes` was when the frame was last measured: at its charge, at
    /// its count, or at a growth's (G) ([`ExternalBytes::ledger_grow`]).
    checked: usize,
}

/// What an open file port holds against the collector (#607): the
/// [`FILE_PORT_BYTES`] of its buffer, charged as external bytes, and its
/// place in descriptor pressure's count. [`Heap::charge_file_port`] makes
/// one when the port gets its heap object, and the port's data holds it
/// beside the file, so both go together: when the port is closed, or when
/// its last `Rc` drops. A collection that finds the port's objects dead,
/// with its every `Rc` held by their queued entries, takes the charge out at
/// classification, before it settles L, while the collection has the heap whole,
/// so giving it back needs no heap borrow; the drain after the collection
/// closes the file (#785).
#[derive(Debug)]
pub(crate) struct FilePortCharge {
    counts: Rc<SharedCounts>,
    /// The collection cycle the port was opened in ([`SharedCounts::cycle`]).
    cycle: u64,
}

impl Drop for FilePortCharge {
    fn drop(&mut self) {
        let counts = &self.counts;
        counts.release_external(FILE_PORT_BYTES);
        counts
            .open_file_ports
            .set(counts.open_file_ports.get().saturating_sub(1));
        // A port an earlier collection found live was counted toward that
        // one, and is not among the ones opened since.
        if counts.cycle.get() == self.cycle {
            counts
                .descriptors
                .set(counts.descriptors.get().saturating_sub(1));
        }
    }
}

/// What compiled code holds in Rust, charged as external bytes for as long as
/// this is held (#1354): made with the charge, and given back by its drop
/// alone, so once, wherever that is. The entry of a VM body in the code
/// store, a VM unit's link table, a tree-walker lambda's shape and a block of
/// the VM's machine code (#1441) hold one each. Its drop borrows nothing.
///
/// Counted apart too ([`Heap::code_bytes`]), since the pacing leaves it out
/// of the L it doubles (`MajorGc::target`).
#[derive(Debug)]
pub struct CodeCharge {
    counts: Rc<SharedCounts>,
    bytes: usize,
}

impl CodeCharge {
    /// Charge `bytes` to `heap` ([`Heap::charge_external_bytes`]).
    pub(crate) fn new(heap: &Heap, bytes: usize) -> Self {
        let counts = Rc::clone(&heap.account.shared);
        counts.charge_external(bytes);
        counts.code.set(counts.code.get() + bytes);
        CodeCharge { counts, bytes }
    }
}

impl Drop for CodeCharge {
    fn drop(&mut self) {
        self.counts.release_external(self.bytes);
        lower(&self.counts.code, self.bytes, "bytes of code");
    }
}

/// A handle to the heap's external bytes ([`Heap::external_bytes_handle`]),
/// through which a holder charges what it holds and gives it back when it
/// dies, with no heap borrow either way.
///
/// A holder of external bytes, such as an environment's tables, usually dies
/// when the last `Rc` naming it drops, and that can be while the heap is
/// borrowed, so a `Drop` that borrowed the heap would panic. A
/// namespace only dead host payload entries hold gives its charge up at
/// classification, under a collection's borrow (ruling 6 (iv) on #782,
/// #992). The handle
/// shares the total with the heap instead, and the sweep reads it after
/// classification, so bytes given back there are out
/// of the L that collection sets, as are those the backend's work after the
/// sweep gives back, since the collection's finish reads the total again
/// (`Heap::settle_live_bytes`). A file port's buffer shares the total
/// through its [`FilePortCharge`], which a collection that finds the port
/// dead takes out at classification, under the same borrow and before the
/// sweep settles L (#785). A namespace charges its
/// tables as they grow (`Environment`'s `NamespaceCharge`), which can be
/// under a heap borrow too, so a charge goes through the handle as well.
#[derive(Debug, Clone)]
pub struct ExternalBytes(Rc<SharedCounts>);

impl ExternalBytes {
    /// The external bytes held now.
    pub fn held(&self) -> usize {
        self.0.external.get()
    }

    /// Charge `bytes` held outside the heap: [`Heap::charge_external_bytes`]
    /// without the heap. They count toward the next collection like an
    /// allocation, raising the pending flag if they cross the threshold, and
    /// into L at every collection until they are given back.
    pub fn charge(&self, bytes: usize) {
        self.0.charge_external(bytes);
    }

    /// Give back `bytes` charged with [`ExternalBytes::charge`] or
    /// [`Heap::charge_external_bytes`]. Not a reclamation: `bytes-reclaimed`
    /// counts only what collections free. Giving back more than is held is a
    /// bug in the holder: it panics in debug builds and gives back what is
    /// held in release.
    pub fn release(&self, bytes: usize) {
        self.0.release_external(bytes);
    }

    /// Charge what a table has grown by since it last settled, or give back
    /// what it has shrunk by: it holds `bytes` now, and `charged` is what it
    /// has charged. Nothing where it holds as much as before: to a heap past
    /// its limit a charge of no bytes too is one that wants a collection, and
    /// a sweep settles.
    pub(crate) fn settle(&self, charged: &mut usize, bytes: usize) {
        if bytes > *charged {
            self.charge(bytes - *charged);
        } else if bytes < *charged {
            self.release(*charged - bytes);
        }
        *charged = bytes;
    }

    /// A namespace was made: one more in [`Heap::namespaces`]. Crate-private,
    /// as the four below are, so that a host holding the raw handle cannot
    /// forge the counts.
    pub(crate) fn namespace_made(&self) {
        let namespaces = &self.0.namespaces;
        namespaces.set(namespaces.get() + 1);
    }

    /// A namespace dropped, holding `records` binding records and `cells`
    /// cells of its own: it leaves [`Heap::namespaces`], and they leave
    /// [`Heap::binding_records`] and [`Heap::cells`]. Borrow-free, since a
    /// namespace gives its charge up at classification, inside a
    /// collection, or at its drop, wherever that is (#992).
    pub(crate) fn namespace_dropped(&self, records: usize, cells: usize) {
        let counts = &self.0;
        debug_assert!(
            counts.namespaces.get() > 0,
            "a namespace dropped, but none is counted"
        );
        counts
            .namespaces
            .set(counts.namespaces.get().saturating_sub(1));
        lower(&counts.binding_records, records, "binding records");
        lower(&counts.cells, cells, "cells");
    }

    /// A namespace made `n` binding records (#834).
    pub(crate) fn records_made(&self, n: usize) {
        let records = &self.0.binding_records;
        records.set(records.get() + n);
    }

    /// A namespace made `n` cells of its own (#834).
    pub(crate) fn cells_made(&self, n: usize) {
        let cells = &self.0.cells;
        cells.set(cells.get() + n);
    }

    /// A namespace's records stopped naming `n` cells of its own: each was
    /// re-pointed away from its cell, which an importer's record or an
    /// export may still keep (#834).
    pub(crate) fn cells_let_go(&self, n: usize) {
        lower(&self.0.cells, n, "cells");
    }

    /// A namespace's placeholder store let go of `n` binding records (#836):
    /// placeholders and weak read-through records the sweep's pass dropped,
    /// one a define or an import adopted into a slot, where its namespace
    /// counts it again, or the store's own as it drops.
    pub(crate) fn records_let_go(&self, n: usize) {
        lower(&self.0.binding_records, n, "binding records");
    }

    /// The frame epoch now (#991, 4f.6b): the heap's, mirrored for a frame's
    /// growth charge, which has no heap (`Environment::charge_growth`).
    #[inline]
    pub(crate) fn frame_epoch(&self) -> u32 {
        self.0.frame_epoch.get()
    }

    /// A frame charged this epoch grew by `bytes` (#991, 4f.6b): counted
    /// toward `bytes-allocated` and the trigger as an allocation's, raising
    /// the pending flag if they cross the threshold, or bring the heap near
    /// its limit, and into the frame account the collection settles. Not
    /// external bytes.
    pub(crate) fn charge_frame_growth(&self, bytes: usize) {
        let s = &self.0;
        s.frames_grown.set(s.frames_grown.get() + bytes);
        s.charge_outside(bytes);
    }

    /// The recount's record of a capture's charge (#991, [`FrameLedger`]):
    /// the frame numbered `env_id` stamped for `epoch` at `bytes`. A frame is
    /// charged at most once an epoch; a stale entry is replaced.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) fn ledger_charge(&self, env_id: u64, epoch: u32, bytes: usize) {
        let mut ledger = self.0.frame_ledger.borrow_mut();
        let entry = LedgerEntry {
            epoch,
            bytes,
            checked: bytes,
        };
        let old = ledger.frames.insert(env_id, entry);
        assert!(
            !old.is_some_and(|old| old.epoch == epoch),
            "the frame account's recount: frame {env_id} charged twice in epoch {epoch}"
        );
        ledger.booked += bytes;
    }

    /// The recount's record of a level's links taken by a capture (#991):
    /// `bytes` booked.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) fn ledger_links(&self, bytes: usize) {
        self.0.frame_ledger.borrow_mut().booked += bytes;
    }

    /// The recount's record of a charged frame's growth (#991, 4f.6b): the
    /// frame numbered `env_id`, held this epoch, grew by `bytes`. Asserts
    /// (G): what the ledger now holds for it is what `measure`, its
    /// `frame_bytes`, answers, so this growth charged the wrong delta, or a
    /// growth not charged since the frame was last measured, fails here.
    ///
    /// A frame whose scoped entries have spilled (`spills`) is measured by
    /// a walk of every entry, and a body of macro-introduced definitions
    /// grows it at each one; such a frame is measured only once what it
    /// holds has doubled since it was last measured, so that its checks
    /// cost a walk per doubling, linear in all, not one per definition.
    /// What goes unmeasured stays in what the ledger holds, so the next
    /// measurement, or marking's (F), still finds it. A frame with no
    /// spilled entry is measured at every growth.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) fn ledger_grow(
        &self,
        env_id: u64,
        bytes: usize,
        spills: bool,
        measure: impl FnOnce() -> usize,
    ) {
        let epoch = self.frame_epoch();
        let (booked, checked) = {
            let mut ledger = self.0.frame_ledger.borrow_mut();
            let Some(entry) = ledger.frames.get_mut(&env_id).filter(|e| e.epoch == epoch) else {
                panic!(
                    "the frame account's recount: frame {env_id} grew in the account but the \
                     ledger does not hold it"
                );
            };
            entry.bytes += bytes;
            let (booked, checked) = (entry.bytes, entry.checked);
            if !spills || booked >= 2 * checked {
                entry.checked = booked;
            }
            ledger.booked += bytes;
            (booked, checked)
        };
        if spills && booked < 2 * checked {
            return;
        }
        let frame_bytes = measure();
        assert_eq!(
            booked, frame_bytes,
            "the frame account's recount: frame {env_id} holds {frame_bytes} after growing \
             {bytes}, booked {booked}"
        );
    }
}

/// Take `n` off the running sum `count` of `what`. Taking off more than is
/// counted is a bug in the counting: it panics in debug builds, and floors
/// at 0 in release.
fn lower(count: &Cell<usize>, n: usize, what: &str) {
    let held = count.get();
    debug_assert!(n <= held, "{n} {what} let go, but only {held} are counted");
    count.set(held.saturating_sub(n));
}

/// A host's account of the bytes it holds outside the heap on its values'
/// behalf (#710, `PRD/GC_PRD.md` §11.5's external-bytes accounter, after
/// V8's `ExternalMemoryAccounter`): a buffer a host primitive keeps for an
/// object, say. What it charges counts toward the next collection like an
/// allocation, and into L until it is given back; whatever it still holds
/// when it is dropped is given back then.
#[derive(Debug)]
pub struct ExternalAccounter {
    bytes: ExternalBytes,
    held: usize,
}

impl ExternalAccounter {
    /// An accounter holding nothing, charging through `bytes`.
    ///
    /// Raw (#831): `ExternalBytes` is reached only through the raw
    /// `Heap::external_bytes_handle`. A host gets an accounter from
    /// `Interpreter::external_bytes`, which is inside the promise.
    pub fn new(bytes: ExternalBytes) -> Self {
        ExternalAccounter { bytes, held: 0 }
    }

    /// Charge `bytes` more.
    pub fn increase(&mut self, bytes: usize) {
        self.held += bytes;
        self.bytes.charge(bytes);
    }

    /// Give back `bytes` of what this accounter charged. Giving back more is
    /// a bug in the host: it panics in debug builds, and gives back what is
    /// held in release.
    pub fn decrease(&mut self, bytes: usize) {
        debug_assert!(
            bytes <= self.held,
            "an external-bytes accounter gave back {bytes} of the {} it held",
            self.held
        );
        let bytes = bytes.min(self.held);
        self.held -= bytes;
        self.bytes.release(bytes);
    }

    /// What this accounter holds now.
    pub fn held(&self) -> usize {
        self.held
    }
}

impl Drop for ExternalAccounter {
    fn drop(&mut self) {
        if self.held > 0 {
            self.bytes.release(self.held);
        }
    }
}

impl Heap {
    /// Bytes allocated since the last collection, and the external bytes
    /// charged. The adaptive trigger compares a count that runs ahead of it
    /// against `max(8 MiB, 2·L)`, by the room the heap's buffers have
    /// (`Heap::charge_refills`; 5e.4, #1057), which this takes off.
    pub fn bytes_since_gc(&self) -> usize {
        let charged = self.account.shared.since_gc.get();
        // Saturated by a size an embedder got wrong.
        if charged == usize::MAX {
            return charged;
        }
        charged - (self.region.as_ref()).map_or(0, |region| region.room(self.mutator()))
    }

    /// L: the bytes the last collection found live — the slots of the
    /// objects it marked, their payloads (a live VM continuation's snapshot
    /// among them) and the external bytes held when the backend finished it
    /// (`Heap::settle_live_bytes`), or when it swept, for a collection no
    /// backend finished. Zero before the first collection.
    pub fn live_bytes(&self) -> usize {
        self.account.live.get()
    }

    /// Settle L for the collection whose record is unfinished, once the
    /// backend's work after it is done: what marking found live in the
    /// heap, plus the external bytes held now. The record's `live` and
    /// `external` follow, so the log and `(gc-stats)` read the same L. The
    /// sweep read the external bytes as it ended, and a holder the backend
    /// drops after it gives back later: the VM's code release drops each
    /// namespace whose last holder was a dead unit's link table (#836),
    /// which the sweep's L therefore counted live.
    ///
    /// Returns whether L moved, for the controller to arm its threshold
    /// again (`GcController::finish_collection`, the only caller). It did
    /// not when the external bytes are what the sweep read, nor with no
    /// record unfinished: then nothing is written. The tree-walker drops
    /// after its sweep too since #987: its drain drops dead captures'
    /// payloads, and a namespace whose last holder was one gives its charge
    /// back there, before the finish, which reads it out of L.
    ///
    /// The heap's part is the record's `live` less its `external`. Both
    /// are the sweep's own: the L it set, and the external bytes it read to
    /// set it, handed up with what it swept (`Heap::sweep`) and not read a
    /// second time, so their difference is the figure the sweep had and
    /// nothing is marked or measured again, whatever gave bytes back
    /// between the sweep's reading and the record. Where an embedder's
    /// wrong size had saturated the sum, the difference is short by that
    /// part.
    ///
    /// Only for the last sweep's record: its number is the count of
    /// collections as its sweep ended. A sweep that records nothing sets L
    /// too, with an earlier record still unfinished: a raw collection in a
    /// backend's unit tests (`collect_for_tests`), which counts itself, and
    /// a teardown, which does not and closes the record instead
    /// (`Heap::teardown`). Settled from that record, L would take an earlier
    /// collection's marked bytes for this sweep's.
    pub(crate) fn settle_live_bytes(&self) -> bool {
        self.telemetry.with_mut(|telemetry| {
            let Some(record) = telemetry.unfinished.as_mut() else {
                return false;
            };
            if record.number != self.gc_collections {
                return false;
            }
            let external = self.account.shared.external.get();
            if external == record.external {
                return false;
            }
            let marked = record.live.saturating_sub(record.external);
            let live = marked.saturating_add(external);
            record.live = live;
            record.external = external;
            self.account.live.set(live);
            true
        })
    }

    /// Every byte charged since the heap was made: each allocation's slot and
    /// payload, and the external bytes charged.
    pub fn bytes_allocated(&self) -> u64 {
        self.account
            .through_last_gc
            .saturating_add(self.bytes_since_gc() as u64)
    }

    /// Every byte the collections have freed since the heap was made: each
    /// dead object's slot and payload. Grows only at a collection, which is
    /// what makes it a reclamation proof's guard. External bytes are not in
    /// it when they are given back, the captured frames that leave the frame
    /// account at a collection among them since 5c.11 (#1055).
    pub fn bytes_reclaimed(&self) -> u64 {
        self.account.reclaimed
    }

    /// [`Self::bytes_reclaimed`] and the frames the settlements let go: what
    /// a test that gives back no other external bytes finds gone.
    #[cfg(test)]
    pub(crate) fn bytes_freed(&self) -> u64 {
        self.account.reclaimed + self.account.frames_released
    }

    /// Bytes held outside the heap on behalf of its objects, now: what
    /// holders have charged ([`Heap::charge_external_bytes`]), and the frames
    /// the tree-walker's payloads captured, the frame account
    /// ([`Heap::host_frame_bytes`]), which `committed_bytes` held until 5c.11
    /// (#1055; the owner's ruling of 2026-12-03 on #782).
    pub fn external_bytes(&self) -> usize {
        (self.account.shared.external.get()).saturating_add(self.host_frame_bytes())
    }

    /// A handle through which a holder of external bytes gives them back
    /// without borrowing the heap ([`ExternalBytes`]).
    pub fn external_bytes_handle(&self) -> ExternalBytes {
        ExternalBytes(Rc::clone(&self.account.shared))
    }

    /// A namespace made a binding its trace holds weakly (5c.9, #1055).
    #[inline]
    pub(crate) fn note_introduced(&self) {
        self.account.shared.introduced.set(true);
    }

    /// Whether a namespace ever made one, so that a marking keeps a watch
    /// on scopes (`walks::ScopeWatch`).
    pub(crate) fn holds_introduced(&self) -> bool {
        self.account.shared.introduced.get()
    }

    /// The live namespaces, each of which charges its tables
    /// (`Environment`'s `NamespaceCharge`): the global environment, each
    /// loaded library's, each live environment specifier's,
    /// `%parameterize-swap!`'s compile namespace, and each live host
    /// namespace, the environment `Interpreter::new_environment` answers
    /// (#835). A frame is not counted. `(gc-stats)`'s `namespaces`.
    pub fn namespaces(&self) -> usize {
        self.account.shared.namespaces.get()
    }

    /// The binding records the live namespaces hold (#834): each slot's and
    /// each scoped entry's, and each of a host namespace's read-through
    /// records (#835). A frame's imports are not counted, nor a record that
    /// only code keeps after its namespace dropped (an early link's, #837),
    /// nor the fresh record an early link makes over a frame's import. A
    /// running sum, exact once the dead namespaces have dropped.
    /// `(gc-stats)`'s `binding-records`.
    pub fn binding_records(&self) -> usize {
        self.account.shared.binding_records.get()
    }

    /// The cells of their own the live namespaces' records name now (#834),
    /// a host namespace's among them (#835). Not counted: a free cell, the
    /// one a host namespace's read-through records name among them, and a
    /// cell only an importer's record or an export keeps once its namespace
    /// dropped or re-pointed away from it. A running sum, exact once the
    /// dead namespaces have dropped. `(gc-stats)`'s `cells`.
    pub fn cells(&self) -> usize {
        self.account.shared.cells.get()
    }

    /// The code units the VM has loaded and not released (#836). A unit is
    /// what one compilation loaded: a form's top code object (a program's
    /// form, a library body form, a datum `eval` compiled) with the code of
    /// the lambdas nested in it, kept and let go whole. The VM writes the
    /// count ([`Heap::set_code_units`]) as it loads a unit and as it lets
    /// units go, when a form returns and after a collection. A loaded unit's
    /// constants are roots, so after a collection the count can still
    /// include a unit kept only by a closure that the constants of a unit
    /// the same collection let go reached; the next collection lets it go.
    /// The tree-walker loads no code, and it reads 0 there. `(gc-stats)`'s
    /// `code-units`.
    pub fn code_units(&self) -> usize {
        self.account.shared.code_units.get()
    }

    /// Record `n` as the VM's count of loaded code units
    /// ([`Heap::code_units`]), which the VM writes as its table of units
    /// changes. A diagnostic that nothing in the heap reads: a host that
    /// writes it corrupts only what `(gc-stats)` reports.
    #[doc(hidden)]
    pub fn set_code_units(&self, n: usize) {
        self.account.shared.code_units.set(n);
    }

    /// The scope sets the heap's scope-set table holds, and its syntax
    /// objects' table (#1640), not counting the
    /// empty set (#788): read after a collection, the sets the marked
    /// identifiers carry; between collections, those and the ones interned
    /// since. `(gc-stats)`'s `scope-sets`.
    pub fn scope_sets(&self) -> usize {
        let of_syntax = self.syntax.with(|tables| tables.sets.len());
        self.scope_sets.with(|table| table.len()) + of_syntax
    }

    /// The memory the heap's objects have, live or not: each block the
    /// collector has committed, whole (5b.5, #1054), and each large object's
    /// run of pages, less what it has given back to the system since (5e.5,
    /// #1057; [`Heap::bytes_decommitted`]). It does not count the metadata (`metadata-bytes`), the
    /// external bytes, which [`Heap::external_bytes`] reports apart (GC_PRD's
    /// footprint is the two together), the frames the tree-walker's payloads
    /// captured among them, or the tables beside the heap.
    pub fn committed_bytes(&self) -> usize {
        self.region
            .as_ref()
            .expect("the heap's collector, not out for a collection")
            .spaces()
            .pool()
            .committed_blocks() as usize
            * patina_gc::space::blocks::BLOCK
    }

    /// The frames a payload holds (#991, ruling 6): the tree-walker's that
    /// its closures and captures hold, and on either backend a raw frame a
    /// host's environment specifier holds (#1003) or a macro holds (#1026):
    /// `(gc-stats)`'s `host-frame-bytes`, a component of
    /// [`Heap::external_bytes`]. The frame account: what the last marking
    /// counted, and what has been charged since, by a capture
    /// (`Heap::note_frames`) or by a define that grew a frame charged this
    /// epoch (4f.6b, [`ExternalBytes::charge_frame_growth`]), with the
    /// continuation levels' links. Between collections an upper figure: a
    /// frame that died since the last collection is in it until the next.
    /// 0 on the VM unless a host has built a specifier over a raw frame
    /// (`Cx::alloc_environment_specifier`) or a macro is defined over one, a
    /// definition frame or a foreign expansion's that is not a namespace
    /// (#1026), since the VM captures no frame.
    pub fn host_frame_bytes(&self) -> usize {
        self.account.frames_held
            + self.account.frames_charged.get()
            + self.account.shared.frames_grown()
    }

    /// Charge `bytes` held outside the heap on an object's behalf: they
    /// count toward the next collection like an allocation, and into L at
    /// every collection until they are given back, through
    /// [`Heap::release_external_bytes`] or, from a holder's `Drop`, an
    /// [`ExternalBytes`] handle. GC_PRD §15's external bytes: environment
    /// tables (#615, which charge through a handle as they grow), port
    /// buffers, code, and what an embedder reports.
    ///
    /// Saturating, so a size an embedder got wrong cannot wrap the count the
    /// trigger compares and put off the next collection.
    pub fn charge_external_bytes(&self, bytes: usize) {
        self.account.shared.charge_external(bytes);
    }

    /// Give back external bytes charged with
    /// [`Heap::charge_external_bytes`]: [`ExternalBytes::release`], for a
    /// caller that holds the heap.
    pub fn release_external_bytes(&self, bytes: usize) {
        self.external_bytes_handle().release(bytes);
    }

    /// Charge `bytes` of machine code, which the VM keeps outside the heap
    /// (#1441), for as long as what this answers is held.
    #[doc(hidden)]
    pub fn charge_code(&self, bytes: usize) -> CodeCharge {
        CodeCharge::new(self, bytes)
    }

    /// `(gc-stats)`'s `code-bytes` (#1354): the part of
    /// [`Heap::external_bytes`] that compiled code holds, the VM's bodies, link
    /// tables and machine code or the tree-walker's lambdas.
    pub fn code_bytes(&self) -> usize {
        self.account.shared.code.get()
    }

    /// Charge a file port that has just opened (#607): [`FILE_PORT_BYTES`]
    /// of external bytes, and one more port in descriptor pressure's count.
    /// When the count reaches the installed [`GcThreshold::descriptors`] and
    /// no collection is pending already, post one for the next safe point
    /// and count it in [`Heap::descriptor_collections`]. The port holds what
    /// this returns until it closes. `alloc_port` calls it, once per port.
    pub(crate) fn charge_file_port(&self) -> FilePortCharge {
        let counts = &self.account.shared;
        counts.charge_external(FILE_PORT_BYTES);
        let open = counts.descriptors.get().saturating_add(1);
        counts.descriptors.set(open);
        counts
            .open_file_ports
            .set(counts.open_file_ports.get().saturating_add(1));
        if open >= self.gc_threshold.get().descriptors && !self.mutator.gc_posted() {
            counts.raise_pending();
            add(&self.descriptor_collections, 1);
        }
        FilePortCharge {
            counts: Rc::clone(counts),
            cycle: counts.cycle.get(),
        }
    }

    /// File ports opened since the last collection and not closed since:
    /// what descriptor pressure compares with [`GcThreshold::descriptors`].
    pub fn descriptors_since_gc(&self) -> usize {
        self.account.shared.descriptors.get()
    }

    /// File ports open now, whenever they opened: the use of the descriptor
    /// limit ([`descriptor_limit`]), as far as the heap's own ports go.
    pub fn open_file_ports(&self) -> usize {
        self.account.shared.open_file_ports.get()
    }

    /// Collections that descriptor pressure posted: each time the file ports
    /// opened since the last collection, and not closed, reached the
    /// threshold with no collection pending already.
    pub fn descriptor_collections(&self) -> u64 {
        self.descriptor_collections.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A carried relink (#837) is 48 bytes, which a macro is charged per
    /// relink (`block_macros::relink_bytes`). Pinned exactly, so that a
    /// change that moves it is seen and measured before it is accepted.
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn a_carried_relinks_size_is_watched() {
        assert_eq!(size_of::<crate::binding_record::CarriedRelink>(), 48);
    }

    /// A macro object is charged for the relinks it carries (#837), and a
    /// collection counts them live with it: the allocation of one with two
    /// relinks moves the allocated bytes by a plain macro's and two
    /// `CarriedRelink`s, and the collection that marks it finds that much
    /// more live, and the two records and two cells the relinks hold (a
    /// pair each), than the one that marks only the plain macro. The
    /// records are in no object and no table, so nothing but the macro keeps
    /// them.
    #[test]
    fn a_macros_relinks_are_charged_and_counted_live() {
        use crate::binding_record::{BindingCell, BindingLink, CarriedRelink, Record};
        use crate::compiled_macro::CompiledMacro;
        use crate::heap::trace_sentinels::collect_from;
        use crate::scope::{ScopeId, ScopeSet};
        use std::collections::{HashMap, HashSet};

        let compiled = || {
            Rc::new(CompiledMacro {
                written_by: None,
                name: Rc::from("m"),
                rules: vec![],
                max_pvars: 0,
                definition_scopes: ScopeSet::new(),
                template_symbols: HashSet::new(),
                inherited_identifiers: HashMap::new(),
                definition_env: None,
                foreign_expansions: vec![],
            })
        };
        let relink = |heap: &mut Heap| {
            let cell = BindingCell::free(heap, TaggedValue::fixnum(1));
            let record = Record::new(heap, cell);
            CarriedRelink::new(
                Rc::from("secret.1"),
                ScopeId(1),
                Rc::from("secret"),
                BindingLink::new(record),
            )
        };
        let relink_bytes = size_of::<CarriedRelink>();

        let mut heap = Heap::new();
        let relinks = vec![relink(&mut heap), relink(&mut heap)];
        // What an allocation charged, less the host payload slab's growth,
        // which its first registrations make, and the macro body's external
        // bytes (#1026).
        let payloads = |heap: &Heap| {
            let table = heap.handles.payloads();
            table.capacity_bytes() + table.macro_bytes()
        };
        let charged = |heap: &mut Heap, alloc: &mut dyn FnMut(&mut Heap) -> TaggedValue| {
            let (before, held) = (heap.bytes_allocated(), payloads(heap));
            let object = alloc(heap);
            let grown = payloads(heap) - held;
            (object, heap.bytes_allocated() - before - grown as u64)
        };
        let (plain, plain_bytes) = charged(&mut heap, &mut |h| h.alloc_macro(compiled(), vec![]));
        let macro_bytes = crate::heap::block_macros::MACRO_BYTES;
        assert_eq!(plain_bytes, macro_bytes as u64, "its words and no more");
        let mut relinks = Some(relinks);
        let (carrying, carrying_bytes) = charged(&mut heap, &mut |h| {
            h.alloc_macro_with_relinks(compiled(), vec![], relinks.take().unwrap())
        });
        assert_eq!(
            carrying_bytes,
            plain_bytes + 2 * relink_bytes as u64,
            "each relink is charged its size"
        );

        collect_from(&mut heap, &[plain, carrying]);
        let both = heap.live_bytes();
        let bodies = heap.handles.payloads().macro_bytes();
        collect_from(&mut heap, &[plain]);
        let body = bodies - heap.handles.payloads().macro_bytes();
        assert_eq!(
            both - heap.live_bytes(),
            macro_bytes + 2 * relink_bytes + 4 * crate::heap::block_records::RECORD_BYTES + body,
            "the macro, its relinks, their two records and two cells, and its body's \
             external bytes (#1026)"
        );
    }

    /// A macro's body is charged as external bytes, what its payload
    /// measured, while the macro lives, and given back when classification
    /// queues its payload, before the drain drops it (#1026; PRD §15; Q4
    /// (a), the owner's ruling of 2026-12-04).
    #[test]
    fn a_macros_body_is_charged_as_external_bytes_until_classification() {
        use crate::compiled_macro::CompiledMacro;
        use crate::heap::trace_sentinels::collect_from;
        use crate::scope::ScopeSet;
        use std::collections::{HashMap, HashSet};

        let body = Rc::new(CompiledMacro {
            written_by: None,
            name: Rc::from("m"),
            rules: vec![],
            max_pvars: 0,
            definition_scopes: ScopeSet::new(),
            template_symbols: HashSet::new(),
            inherited_identifiers: HashMap::new(),
            definition_env: None,
            foreign_expansions: vec![],
        });
        let measured = crate::environment::RC_COUNTS
            + size_of::<crate::heap::host_payloads::MacroPayload>()
            + body.heap_bytes();
        assert!(body.heap_bytes() >= size_of::<CompiledMacro>());
        let mut heap = Heap::new();
        let slab = |heap: &Heap| heap.handles.payloads().capacity_bytes();
        let (external, held) = (heap.external_bytes(), slab(&heap));
        let mac = heap.alloc_macro(body, vec![]);
        assert_eq!(heap.handles.payloads().macro_bytes(), measured);
        assert_eq!(
            heap.external_bytes() - external,
            measured + slab(&heap) - held,
            "the body and the slab's growth"
        );
        collect_from(&mut heap, &[mac]);
        assert_eq!(
            heap.handles.payloads().macro_bytes(),
            measured,
            "live, still charged"
        );
        let (external, held) = (heap.external_bytes(), slab(&heap));
        collect_from(&mut heap, &[]);
        assert_eq!(heap.handles.payloads().macro_bytes(), 0);
        assert_eq!(
            external - heap.external_bytes(),
            measured + held - slab(&heap),
            "given back at classification, the drain not yet run"
        );
        heap.finalize_queued();
        assert_eq!(heap.handles.payloads().macro_bytes(), 0);
    }

    /// The per-owner counts (#834) move only with the events that name
    /// them, through a handle and with no heap borrow, and a namespace's
    /// drop gives back what it holds.
    #[test]
    fn the_namespace_counts_move_with_their_events() {
        let heap = Heap::new();
        let counts = || (heap.namespaces(), heap.binding_records(), heap.cells());
        assert_eq!(counts(), (0, 0, 0));
        let handle = heap.external_bytes_handle();
        handle.namespace_made();
        handle.namespace_made();
        handle.records_made(3);
        handle.cells_made(2);
        assert_eq!(counts(), (2, 3, 2));
        handle.cells_let_go(1);
        assert_eq!(counts(), (2, 3, 1));
        handle.namespace_dropped(2, 1);
        assert_eq!(counts(), (1, 1, 0));
        handle.namespace_dropped(1, 0);
        assert_eq!(counts(), (0, 0, 0));
    }

    /// The code units' count is what the VM last wrote, 0 on a heap no VM
    /// runs on (#836).
    #[test]
    fn the_code_units_count_is_what_was_last_written() {
        let heap = Heap::new();
        assert_eq!(heap.code_units(), 0);
        heap.set_code_units(3);
        assert_eq!(heap.code_units(), 3);
        heap.set_code_units(1);
        assert_eq!(heap.code_units(), 1);
    }

    /// Letting go of more than is counted is a bug in the counting.
    #[test]
    #[cfg_attr(not(debug_assertions), ignore = "a debug assertion")]
    #[should_panic(expected = "2 cells let go, but only 1 are counted")]
    fn letting_go_of_more_cells_than_are_counted_is_refused() {
        let heap = Heap::new();
        let handle = heap.external_bytes_handle();
        handle.cells_made(1);
        handle.cells_let_go(2);
    }
}
