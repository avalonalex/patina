//! The small-object space (5a.5, #1053; `PRD/GC_PRD.md` §7, §8): objects up
//! to 8 KiB, bump-allocated into the holes of 32 KiB blocks, those over
//! 256 B through an overflow allocator that uses empty blocks only.
//!
//! **Buffers.** A mutator allocates through a [`BumpBuffer`], the two words
//! compiled code keeps in registers (`Mutator` offsets 0 and 8, §14), and a
//! [`LocalAllocator`], what only Rust reads: the block it allocates in, the
//! cursor past the current hole, the overflow buffer and its block, and the
//! bytes handed out at refills (decision D2 on #1053). The current hole's
//! real end is the block's address plus the cursor, derived rather than
//! stored, so a lowered limit (ruling T1-5 on #1052: the stress and census
//! lanes force the slow path) never loses it.
//!
//! **The slow path** never collects and never runs Scheme (§8). It takes,
//! in order: over 8 KiB, the large-object space ([`super::los`]); over
//! 256 B, the overflow allocator; otherwise the next hole of the current
//! block (step 3), then a recyclable block, then an empty one, then a fresh
//! block from the frontier (step 4), and then it stops the process. No
//! object crosses a block.
//!
//! **The lazy sweep** (§8 step 3, §9.3) runs per block, on demand, from the
//! block's cursor, at most once a cycle, and reads only metadata
//! (`next_hole`). A granule whose `STATE` is the current epoch starts a
//! live object, which it skips to the first `END` at or after it; any other
//! run is a hole. That `END` is the object's own because allocation writes
//! no metadata: every byte an object was allocated over was zeroed, on a
//! fresh page, on an empty block's take or by the sweep. The sweep zeroes
//! every hole it passes, one too small for the request too, which it skips
//! (decision D7 on #1053), so a block the lazy sweep took to its end holds
//! no stale byte. A block the catch-up sweep stamped (below) has only its
//! earlier epochs' `STATE`s cleared: a dead object's other bits stay until
//! a lazy sweep zeroes its hole, which it does before anything is allocated
//! there, since an allocation takes a block's holes only from its sweep.
//!
//! **Classification** (§8 step 4; DESIGN H.2, step 8) has one rule and one
//! cursor, the pool's scan, which each block claimed before the last flip
//! passes once a cycle (decision D6). A small-object block marking did not
//! count this major (a stale `counted_epoch`) is empty and goes on the free
//! list, its metadata cleared when it is taken; one with at least 512 of
//! 2048 granules free is recyclable; the rest are full. Step 4 classifies
//! lazily, until it finds what it wants; [`Spaces::sweep_slice`] takes the
//! scan on a slice at a time, after the pause (5e.5, #1057). A block
//! taken this cycle, which the overflow allocator can take off the free
//! list before the scan reaches it, is skipped, so a block in use is never
//! classified (H.2's "the slices skip blocks stamped this cycle").
//!
//! **Stamps.** A block taken empty or fresh is stamped with the current
//! major in `counted_epoch` and `swept_epoch`; one swept to its end, in
//! `swept_epoch`. One that no more allocation goes to this cycle is
//! `FULL`, whatever tail it has left: less than the request that missed it,
//! up to 8 KiB less 16 B for an overflow block. The tail is free again at
//! the next cycle. A block a retired buffer leaves partly swept stays
//! unstamped.
//!
//! **The catch-up sweep** (5a.6; DESIGN H.2, step 7). The epochs rotate
//! through three values, so a start byte a major marked reads as live again
//! three flips later, unless a sweep has cleared it since. Only a sweep to a
//! block's end stamps it, and classification sweeps nothing: a block left
//! full, recyclable and never taken, or retired partly swept keeps the start
//! bytes of objects that have died since. So before each flip the earlier
//! epochs' start bytes of every small-object block not swept to its end in
//! this major or the one before are cleared (decision 9 of 5a.6's plan on
//! #1053), and the block stamped with this major.
//!
//! **After the pause** (5e.5, #1057; `PRD/GC_PRD.md` §9.1). Both walks go
//! over every block the heap has claimed, live or not, so in the pause they
//! kept a dropped peak's cost in every later one (#616). They run in slices
//! once the program has resumed ([`Spaces::sweep_slice`]), the
//! classification first, then the catch-up sweep, whose stamp the
//! classification would take for an allocation's. An allocation goes on with
//! the classification itself where it wants a block, and a major that comes
//! before the slices are through finishes both as it starts
//! ([`Spaces::begin_major`]), since the flip must find no epoch it is about
//! to use again. Until its block is caught up, a dead object keeps a `STATE`
//! no reader takes for live: they all compare with the current epoch.
//!
//! **The decommit** (5e.5, #1057; `PRD/GC_PRD.md` §7) is what the slices do
//! last. A free block that two majors running found empty
//! ([`DECOMMIT_AFTER`](super::blocks::DECOMMIT_AFTER)) gives its memory back
//! to the system, but for as many empty blocks as the embedder asks to keep:
//! what the program will want before the next major, and a reserve. A slice
//! gives back one run of [`RUN_BLOCKS`] blocks at most, or 16 stretches of
//! blocks inside one, from the top of the heap down. A program that soon
//! wants back what went is left alone for longer each time ([`Returns`]).
//! None of it runs in a pause: a major that comes first drops what is left, whose blocks the next
//! classification finds a major more empty. A check build poisons a
//! decommitted block as it is taken, as it does a fresh one.
//!
//! **The non-moving and immortal spaces** (5c.1, #1055; §7). An object
//! allocated old ([`Spaces::alloc_old`]) goes to the non-moving space,
//! through the old allocator's buffer and a lane of its own in the
//! [`LocalAllocator`], by the steps above over the non-moving space's own
//! blocks and recyclable list; its blocks are marked, swept, classified
//! and caught up as the small-object space's (`space_id::is_swept`), and
//! an empty one goes on the one free list, for either space. Code
//! descriptors have a class of their own in it ([`Spaces::alloc_code`];
//! 5c.6, #1055): the same steps over blocks, a buffer, a lane and a
//! recyclable list that no other kind uses. The immortal
//! space ([`Spaces::alloc_immortal`]) is one append-only buffer of the
//! heap's, never retired: no major classifies, sweeps or frees its blocks,
//! and none marks or scans its objects, which reference nothing mortal.
//!
//! **Check builds** (debug and `gc-check`; 5b.1, #1054; `PRD/GC_PRD.md`
//! §16) add three detectors at the end of each major's pause. The
//! quarantine ([`Spaces::quarantine`]) holds every granule the major freed
//! out of reuse for two collections, in the `STATE`s 6 and 7 that release
//! builds never write: the lazy sweep passes such a granule without taking
//! or zeroing it, and classification counts it as occupied. The poisoning
//! sweep ([`Spaces::poison_free`]) fills every free granule with
//! `GC_POISON`. Where the heap asks for it ([`Spaces::set_protect_free_runs`]),
//! every run of [`RUN_BLOCKS`] blocks that are all free is protected
//! `PROT_NONE` ([`Spaces::protect_free_runs`]), and the take of a block of
//! it lifts the protection first.

#[cfg(any(debug_assertions, feature = "gc-check"))]
use crate::cells::Bool;
use crate::cells::{Guarded, U16, U32, Usize};
use crate::layout::GRANULE;
use crate::meta::{
    END, Epoch, LOG, MetaByte, STATE, STATE_FREE, STATE_QUARANTINED, STATE_QUARANTINED_OLD,
};
use crate::mutator::Mutator;
use crate::reservation::Reservation;
#[cfg(any(debug_assertions, feature = "gc-check"))]
use crate::space::blocks::block_flags;
use crate::space::blocks::{
    BLOCK, BlockIndex, BlockPool, DECOMMIT_AFTER, GRANULES_PER_BLOCK, MEDIUM_MAX,
    RECYCLABLE_MIN_FREE, RUN_BLOCKS, Regions, SMALL_MAX, block_state, space_id,
};
use crate::space::log::StoreLog;
use crate::space::los::LargeSpace;
use crate::word::Address;
#[cfg(any(debug_assertions, feature = "gc-check"))]
use crate::word::{GC_POISON, Word};
use std::ptr::NonNull;

/// A hole of a block, in granules: `start..end`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hole {
    pub(crate) start: u16,
    pub(crate) end: u16,
}

/// The lazy sweep of one block's metadata from granule `from`: the first
/// hole of at least `min` granules, and the cursor after it, 2048 where
/// the block has no more. A granule whose `STATE` is `epoch` starts a live
/// object, skipped to the first `END` at or after it; any other run is a
/// hole, and every hole passed is zeroed, one shorter than `min` too
/// (decision D7 on #1053). In check builds a granule in quarantine
/// ([`STATE_QUARANTINED`], [`STATE_QUARANTINED_OLD`]) is neither: it is
/// passed, kept, and ends the hole before it (5b.1, #1054). It reads
/// nothing but `meta`.
///
/// # Panics
///
/// In check builds, if a live object has no `END` before the block's end;
/// in others the rest of the block is taken as live.
pub(crate) fn next_hole(
    meta: &[MetaByte],
    from: u16,
    epoch: Epoch,
    min: u16,
) -> (Option<Hole>, u16) {
    debug_assert_eq!(meta.len(), GRANULES_PER_BLOCK);
    let n = meta.len();
    let live = |i: usize| meta[i].load() & STATE == epoch.get();
    // Only a check build writes either quarantine state, so a release
    // build's sweep has no test to make.
    let held = |i: usize| {
        cfg!(any(debug_assertions, feature = "gc-check"))
            && matches!(
                meta[i].load() & STATE,
                STATE_QUARANTINED | STATE_QUARANTINED_OLD
            )
    };
    let mut i = from as usize;
    while i < n {
        if held(i) {
            i += 1;
            continue;
        }
        let byte = meta[i].load();
        if byte & STATE == epoch.get() {
            // A one-granule object, its `END` on its start byte: a pair,
            // most of what a block holds since 5b.5 (#1054), skipped with
            // the one read.
            if byte & END != 0 {
                i += 1;
                continue;
            }
            match meta[i..].iter().position(|m| m.load() & END != 0) {
                Some(k) => i += k + 1,
                None => {
                    if cfg!(any(debug_assertions, feature = "gc-check")) {
                        panic!("a live object at granule {i} with no END in its block");
                    }
                    i = n;
                }
            }
            continue;
        }
        let start = i;
        while i < n && !live(i) && !held(i) {
            meta[i].store(0);
            i += 1;
        }
        if i - start >= min as usize {
            let hole = Hole {
                start: start as u16,
                end: i as u16,
            };
            return (Some(hole), i as u16);
        }
    }
    (None, n as u16)
}

/// The live granules from which a block is no longer sparse
/// ([`Spaces::sparse_bytes`]): a quarter of it.
const SPARSE: u16 = (GRANULES_PER_BLOCK / 4) as u16;

/// What one slice of the work after the pause may do ([`Spaces::sweep_slice`]),
/// in blocks read: 32 MiB of heap, whose entries are 16 KiB.
const SLICE: u32 = 1024;

/// What clearing one block's 2 KiB of metadata counts for in a slice, beside
/// the 1 of reading its entry: a slice clears at most 61 blocks.
const CLEAR: u32 = 16;

/// The calls of the system one slice may make for the blocks it gives back
/// inside a run that keeps others: about what one call for a whole run costs,
/// 15 µs (`scripts/gc_probes/decommit.c`: 0.8-1 µs for a lone block).
const DECOMMITS: u32 = 16;

/// The majors within which a block given back and taken again went too soon.
/// A MiB that goes and comes costs 32-61 µs (`scripts/gc_probes/cycle.c`),
/// so a program that swings more slowly than this pays under 8 µs a MiB for
/// each major.
const TOO_SOON: u32 = 8;
/// The most majors the decommit waits after it went too soon.
const LONGEST_WAIT: u32 = 64;

/// Whether the decommit runs after a major (5e.5, #1057). Two majors that
/// find a block empty show that one cycle had no use for it, and a program
/// whose cycles differ may want it in the next: `io-string`, whose strings
/// grow to 4 MiB and are dropped, gave back and took again 1 MiB at each of
/// 2,500 collections, for a fifth more instructions. So where some of what
/// went is taken again within [`TOO_SOON`] majors, the next return waits for
/// 2 majors more, then for 4, to [`LONGEST_WAIT`]; one that stands starts
/// the count again.
#[derive(Clone, Copy, Debug, Default)]
struct Returns {
    /// The majors since blocks last went, while they may still prove to have
    /// gone too soon.
    since: Option<u32>,
    /// The last wait, 0 for none since a return that stood.
    last_wait: u32,
    /// The majors still to wait.
    wait: u32,
}

impl Returns {
    /// Blocks went.
    fn went(&mut self) {
        self.since = Some(0);
    }

    /// A major came; `retaken` where the cycle before it took a decommitted
    /// block. Answers whether the slices after it may decommit.
    fn major(&mut self, retaken: bool) -> bool {
        self.wait = self.wait.saturating_sub(1);
        match self.since {
            Some(_) if retaken => {
                self.last_wait = (2 * self.last_wait).clamp(2, LONGEST_WAIT);
                self.wait = self.last_wait;
                self.since = None;
            }
            Some(majors) if majors + 1 < TOO_SOON => self.since = Some(majors + 1),
            Some(_) => (self.since, self.last_wait) = (None, 0),
            None => {}
        }
        self.wait == 0
    }
}

/// The catch-up sweep's clear of one block's metadata: every byte whose
/// `STATE` is an epoch other than `live` (1 to 3) gets `STATE_FREE`, its
/// other bits kept. The plain build reads and tests eight bytes at a time
/// and writes back only a word with a byte to clear: byte by byte, the
/// sweep of the full blocks cost `eqtable` about 6 instructions a granule
/// every other major (5b.5, #1054). The threaded build's atomics go byte
/// by byte.
fn clear_stale_states(meta: &[MetaByte], live: u8) {
    #[cfg(not(feature = "threaded"))]
    {
        const ONES: u64 = 0x0101_0101_0101_0101;
        const LOW7: u64 = 0x7F7F_7F7F_7F7F_7F7F;
        const HIGH: u64 = 0x8080_8080_8080_8080;
        // Each byte of `x` that is zero, exactly, as its high bit.
        let zero_bytes = |x: u64| !(((x & LOW7) + LOW7) | x) & HIGH;
        let states = ONES * u64::from(STATE);
        let lives = ONES * u64::from(live);
        let (chunks, rest) = meta.as_chunks::<8>();
        for chunk in chunks {
            let word = u64::from_le_bytes(std::array::from_fn(|j| chunk[j].load()));
            let state = word & states;
            // Kept: free, live, or not an epoch (bit 2 set: 4 to 7).
            let keep = zero_bytes(state) | zero_bytes(state ^ lives) | (state & (ONES * 4)) << 5;
            let clear = !keep & HIGH;
            if clear != 0 {
                let new = word & !((clear >> 7) * u64::from(STATE));
                for (byte, value) in chunk.iter().zip(new.to_le_bytes()) {
                    byte.store(value);
                }
            }
        }
        clear_stale_states_bytewise(rest, live);
    }
    #[cfg(feature = "threaded")]
    clear_stale_states_bytewise(meta, live);
}

/// [`clear_stale_states`] a byte at a time.
fn clear_stale_states_bytewise(meta: &[MetaByte], live: u8) {
    for meta in meta {
        let state = meta.load() & STATE;
        if state != STATE_FREE && state != live && state <= 3 {
            meta.set_state(STATE_FREE);
        }
    }
}

/// A block's words of [`GC_POISON`], the poisoning sweep's source.
#[cfg(any(debug_assertions, feature = "gc-check"))]
static POISON_BLOCK: [Word; BLOCK / 8] = [GC_POISON; BLOCK / 8];

/// What the classifier found a block to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Class {
    /// A small-object block with nothing live: for the free list.
    Empty,
    /// A small-object block with at least 512 granules free.
    Recyclable,
    /// A small-object block with fewer free.
    Full,
    /// Already on the free list, a major more empty.
    Free,
    /// Taken this cycle, so in use or finished since: not classified.
    Taken,
    /// Another space's.
    Other,
}

/// An allocation buffer: the next free byte and the end of the bytes a
/// mutator may bump into. `(0, 0)`, the value it starts with, is retired:
/// every request misses it. `repr(C)`, 16 B, so a [`Mutator`](crate::Mutator)
/// embeds it at its offsets 0 and 8 (§14), where the inline fast path reads
/// it ([`Mutator::buffer`](crate::Mutator::buffer)).
#[repr(C)]
#[derive(Debug, Default)]
pub struct BumpBuffer {
    ap: Usize,
    limit: Usize,
}

const _: () = {
    assert!(size_of::<BumpBuffer>() == 16);
    assert!(std::mem::offset_of!(BumpBuffer, ap) == 0);
    assert!(std::mem::offset_of!(BumpBuffer, limit) == 8);
};

impl BumpBuffer {
    /// A retired buffer, `(0, 0)`.
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    /// The next free byte, 0 where the buffer is retired.
    #[inline(always)]
    pub fn ap(&self) -> usize {
        self.ap.get()
    }

    /// The end of the bytes the fast path bumps into.
    #[inline(always)]
    pub fn limit(&self) -> usize {
        self.limit.get()
    }

    /// Lower the limit to `limit`, so that every request past it takes the
    /// slow path, which still bumps into the hole (ruling T1-5 on #1052). A
    /// lowered buffer stays lowered as the slow path bumps it, until the
    /// hole runs out and a refill sets the limit to the next hole's end.
    ///
    /// # Panics
    ///
    /// Unless `ap ≤ limit ≤` the limit now.
    pub fn lower_limit(&self, limit: usize) {
        assert!(
            self.ap() <= limit && limit <= self.limit(),
            "a limit of {limit:#x}, outside {:#x}..={:#x}",
            self.ap(),
            self.limit()
        );
        self.limit.set(limit);
    }

    #[inline(always)]
    fn set(&self, ap: usize, limit: usize) {
        self.ap.set(ap);
        self.limit.set(limit);
    }
}

/// One swept space's part of a [`LocalAllocator`]: the block it bumps
/// objects up to 256 B into and the cursor past its current hole, and its
/// overflow buffer and block, for those over 256 B.
#[derive(Debug, Default)]
struct Lane {
    /// The block objects go to, as its index plus one; 0 for none.
    block: U32,
    /// The granule the current hole ends at, from which the next hole is
    /// looked for; 2048 once the block has no more.
    cursor: U16,
    /// The overflow allocator's buffer, over `over_block`.
    over: BumpBuffer,
    /// The overflow allocator's block, as its index plus one; 0 for none.
    over_block: U32,
}

/// What only Rust reads of a mutator's allocation state: its lane in the
/// small-object space, beside the [`BumpBuffer`] the fast path bumps,
/// which the `Mutator` holds; its apart lane there, a buffer and a block
/// for objects that die young ([`Spaces::alloc_apart`]; 5c.4, #1055); its
/// old allocator, a buffer and a lane in the non-moving space (5c.1,
/// #1055); and the bytes its refills handed out. It is used with one
/// [`Spaces`].
#[derive(Debug, Default)]
pub struct LocalAllocator {
    /// The small-object space's lane.
    small: Lane,
    /// The apart lane's buffer, over `apart.block`: no compiled code reads
    /// it, so it lives here, not in the `Mutator`.
    apart_buf: BumpBuffer,
    /// The apart lane, of the small-object space: its overflow buffer is
    /// never used, since an object over 256 B goes to `small`'s.
    apart: Lane,
    /// The old allocator's buffer, over `old.block`: no compiled code reads
    /// it, so it lives here, not in the `Mutator`.
    old_buf: BumpBuffer,
    /// The non-moving space's lane.
    old: Lane,
    /// The descriptors' buffer, over `code.block` (5c.6, #1055).
    code_buf: BumpBuffer,
    /// The lane of the descriptors' class of the non-moving space.
    code: Lane,
    /// The bytes handed out to every buffer, less the tails given back
    /// unused ([`Self::refilled`]).
    refilled: Usize,
    /// The write barrier's store buffer ([`super::log`], 7a): empty on a heap
    /// that is not generational. Here and not at the `Mutator`'s words for it
    /// until compiled code logs too.
    pub(super) log: Guarded<StoreLog>,
}

impl LocalAllocator {
    /// The block small objects go to, if any.
    #[inline]
    pub fn block(&self) -> Option<BlockIndex> {
        index(self.small.block.get())
    }

    /// The overflow allocator's block, if any.
    #[inline]
    pub fn overflow_block(&self) -> Option<BlockIndex> {
        index(self.small.over_block.get())
    }

    /// The block the apart lane bumps into, if any.
    #[inline]
    pub fn apart_block(&self) -> Option<BlockIndex> {
        index(self.apart.block.get())
    }

    /// The block the old allocator bumps objects up to 256 B into, if any.
    #[inline]
    pub fn old_block(&self) -> Option<BlockIndex> {
        index(self.old.block.get())
    }

    /// The old allocator's overflow block, if any.
    #[inline]
    pub fn old_overflow_block(&self) -> Option<BlockIndex> {
        index(self.old.over_block.get())
    }

    /// The block descriptors up to 256 B are bumped into, if any.
    #[inline]
    pub fn code_block(&self) -> Option<BlockIndex> {
        index(self.code.block.get())
    }

    /// The descriptors' overflow block, if any.
    #[inline]
    pub fn code_overflow_block(&self) -> Option<BlockIndex> {
        index(self.code.over_block.get())
    }

    /// The bytes handed out so far: each hole and block a refill gave a
    /// buffer, less what of the one before it was never used, and each large
    /// object's own (§8 step 5). It moves only at a refill, a large
    /// allocation and a retire, so an allocation counts nothing (5e.4,
    /// #1057); less the room the buffers have left ([`Spaces::room`]), it is
    /// the bytes allocated, exactly.
    #[inline]
    pub fn refilled(&self) -> usize {
        self.refilled.get()
    }

    /// Add `bytes` to [`Self::refilled`]: a hole's or a block's, as it goes
    /// to a buffer, or a large object's own (§8 step 5; 5d.1, #1056).
    pub(crate) fn charge(&self, bytes: usize) {
        self.refilled.set(self.refilled.get() + bytes);
    }

    /// Take a tail that nothing was allocated in off [`Self::refilled`].
    fn give_back(&self, bytes: usize) {
        self.refilled.set(self.refilled.get() - bytes);
    }
}

/// A carrier's record in one [`Spaces`], which its `Mutator`'s word at
/// 0x50 points to while it is bound (Q-N2 (b) on #1053): the spaces it
/// belongs to, and what only Rust reads of its allocation state. The
/// buffer the fast path bumps stays in the `Mutator`, at 0x00.
#[derive(Debug)]
struct MutatorRecord {
    /// The [`Spaces::id`] it was bound by.
    owner: u64,
    local: LocalAllocator,
}

/// Free a record [`Spaces::bind`] made: [`Spaces::unbind`]'s, and the
/// drop's of a carrier still bound (`Mutator`'s drop, 5b.5).
///
/// # Safety
///
/// `record` is a carrier's word at 0x50, non-null, which nothing has freed
/// and nothing reads again.
pub(crate) unsafe fn free_record(record: *const ()) {
    // SAFETY: the caller's: a record `bind` made from `Box::into_raw`,
    // freed once.
    drop(unsafe { Box::from_raw(record.cast::<MutatorRecord>().cast_mut()) });
}

/// The next [`Spaces::id`]: an id is never reused, as a reservation's
/// address may be once its heap is gone.
static NEXT_SPACES_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn index(plus_one: u32) -> Option<BlockIndex> {
    plus_one.checked_sub(1).map(BlockIndex::new)
}

/// The checks every request of the slow paths makes.
///
/// # Panics
///
/// If `bytes` is 0, not a multiple of 16, or over 8 KiB: the small-object
/// space's callers send those to the large-object space first, and the
/// non-moving and immortal spaces hold none.
#[track_caller]
fn check_request(bytes: usize) {
    assert!(
        bytes != 0 && bytes.is_multiple_of(GRANULE),
        "an allocation of {bytes} B, not a whole number of granules"
    );
    assert!(
        bytes <= SMALL_MAX,
        "an allocation of {bytes} B, over 8 KiB, in a space of small objects"
    );
}

/// A swept space as the allocator takes blocks for it: its id, and the
/// state a block an allocator bumps into has.
#[derive(Clone, Copy, Debug)]
struct Swept {
    space: u8,
    active: u8,
}

/// The small-object space.
const SOS: Swept = Swept {
    space: space_id::SOS,
    active: block_state::SOS_ACTIVE,
};

/// The non-moving space (5c.1, #1055).
const NMS: Swept = Swept {
    space: space_id::NMS,
    active: block_state::NMS_ACTIVE,
};

/// The non-moving space's class for code descriptors (5c.6, #1055).
const CODE: Swept = Swept {
    space: space_id::CODE,
    active: block_state::NMS_ACTIVE,
};

/// A heap's spaces over its reservation: the small-object, non-moving and
/// immortal spaces (5c.1, #1055), the large-object space (5d.1, #1056) and
/// the block pool they take from.
#[derive(Debug)]
pub struct Spaces {
    pool: BlockPool,
    /// The large-object space's runs ([`super::los`]).
    pub(super) large: Guarded<LargeSpace>,
    /// The immortal space's buffer: the heap's one, never retired, since a
    /// major neither sweeps nor classifies an immortal block (5c.1).
    immortal: BumpBuffer,
    /// The immortal block `immortal` bumps into, as its index plus one; 0
    /// for none.
    immortal_block: U32,
    /// The immortal space's blocks, all of which it keeps.
    immortal_blocks: U32,
    /// The mark epoch: a granule whose `STATE` holds it starts an object
    /// the last major marked.
    epoch: Epoch,
    /// The majors completed, mod 256: what a block's stamps are compared
    /// with.
    major: u8,
    /// This heap's own, of every heap the process has made: what a
    /// carrier's record names, so a carrier bound to another heap is
    /// refused.
    id: u64,
    /// The next block the catch-up sweep reads this cycle.
    caught_up: U32,
    /// The runs, from the first, that the decommit has yet to look at this
    /// cycle: it goes from the last down.
    undecommitted: U32,
    /// The blocks decommitted since the heap was made
    /// ([`Spaces::bytes_decommitted`]).
    decommitted: Usize,
    /// Whether what went stood.
    returns: Guarded<Returns>,
    /// The carriers bound and not yet unbound.
    bound: Usize,
    /// What a mark writes in an object's start byte: the epoch, and `LOG` on a
    /// generational heap (`PRD/GC_PRD.md` §9), which arms what a major marks
    /// for the write barrier ([`super::log`], 7a).
    marks: u8,
    /// Whether each major ends by protecting the runs whose blocks are all
    /// free ([`Self::protect_free_runs`]): set by the heap, in check builds
    /// only.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    protect_free: Bool,
    /// Whether a major's pause is on, in which nothing is decommitted.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    paused: Bool,
}

/// What [`Spaces::quarantine`] did at one major, in granules.
#[cfg(any(debug_assertions, feature = "gc-check"))]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Quarantined {
    /// Freed by this major, now held: [`STATE_QUARANTINED`].
    pub(crate) entered: u64,
    /// Freed by the major before, still held: [`STATE_QUARANTINED_OLD`].
    pub(crate) aged: u64,
    /// Freed two majors ago, given back to the lazy sweep.
    pub(crate) released: u64,
}

impl Spaces {
    /// The spaces over `reservation`, carved, with no block claimed; `None`
    /// where it is too small for one block.
    pub fn new(reservation: Reservation) -> Option<Self> {
        Some(Self {
            pool: BlockPool::new(reservation)?,
            large: Guarded::new(LargeSpace::default()),
            immortal: BumpBuffer::new(),
            immortal_block: U32::default(),
            immortal_blocks: U32::default(),
            epoch: Epoch::FIRST,
            major: 0,
            id: NEXT_SPACES_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            caught_up: U32::default(),
            undecommitted: U32::default(),
            decommitted: Usize::default(),
            returns: Guarded::new(Returns::default()),
            bound: Usize::default(),
            marks: Epoch::FIRST.get(),
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            protect_free: Bool::default(),
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            paused: Bool::default(),
        })
    }

    /// This heap's id, which no other heap of the process has.
    #[inline]
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Bind `mutator` to these spaces (Q-N2 (b) on #1053): make its record,
    /// an empty allocator, and write its word at 0x50, its buffer retired.
    /// Through `&mut`, on a carrier not yet shared (D7 (a)); then it
    /// allocates through [`Self::local`] and is retired by a major from
    /// the [`MutatorSet`](crate::MutatorSet) it is registered with.
    ///
    /// # Panics
    ///
    /// If `mutator` is bound already, to these spaces or others.
    pub fn bind(&self, mutator: &mut Mutator) {
        assert!(
            mutator.record().is_null(),
            "a carrier bound twice: unbind it from its collector first"
        );
        mutator.buffer().set(0, 0);
        let record = Box::new(MutatorRecord {
            owner: self.id,
            local: LocalAllocator::default(),
        });
        mutator.set_record(Box::into_raw(record).cast_const().cast());
        self.bound.set(self.bound.get() + 1);
    }

    /// Unbind `mutator`: retire its buffers, so the blocks they held go
    /// back to the cycle as `FULL` ones do, free its record and clear its
    /// word at 0x50. It may be bound again, here or elsewhere, afterwards.
    /// Through `&mut`, so nothing else is reading the carrier: unregister
    /// it from its `MutatorSet` first.
    ///
    /// # Panics
    ///
    /// If `mutator` is not bound to these spaces.
    pub fn unbind(&self, mutator: &mut Mutator) {
        let (buf, l) = self.local(mutator);
        self.retire(buf, l);
        let record = mutator.record();
        mutator.set_record(std::ptr::null());
        // SAFETY: `local` checked the record is one `bind` made here, and
        // only `unbind` or the carrier's drop frees it, once: the word is
        // cleared above, and `&mut` excludes another reader.
        unsafe { free_record(record) };
        self.bound.set(self.bound.get() - 1);
    }

    /// Whether the heap is generational: fixed before a carrier is bound.
    #[inline(always)]
    pub fn generational(&self) -> bool {
        self.marks & LOG != 0
    }

    /// Make the heap generational, or not.
    ///
    /// # Panics
    ///
    /// If a carrier is bound: the policy is a heap's for its life.
    pub fn set_generational(&mut self, on: bool) {
        assert!(self.bound() == 0, "a heap's policy set once it is in use");
        self.marks = self.epoch.get() | if on { LOG } else { 0 };
    }

    /// The carriers bound to these spaces and not yet unbound.
    #[inline]
    pub fn bound(&self) -> usize {
        self.bound.get()
    }

    /// [`Self::local`] without its checks, for a carrier its caller knows
    /// is bound to this collector (5b.5, #1054: the checks were a tenth of
    /// `cons`).
    ///
    /// # Safety
    ///
    /// `mutator` is bound to this collector ([`Self::bind`]), and stays
    /// bound while the answer is borrowed.
    #[inline(always)]
    pub unsafe fn local_bound<'m>(
        &self,
        mutator: &'m Mutator,
    ) -> (&'m BumpBuffer, &'m LocalAllocator) {
        let record = mutator.record().cast::<MutatorRecord>();
        debug_assert!(!record.is_null(), "a carrier not bound to a collector");
        // SAFETY: the caller's: the word at 0x50 is a record `bind` made
        // for this collector, which lives while `mutator` is borrowed bound,
        // as in `local`.
        let record = unsafe { &*record };
        debug_assert_eq!(
            record.owner, self.id,
            "a carrier bound to another heap's collector"
        );
        (mutator.buffer(), &record.local)
    }

    /// `mutator`'s buffer and allocator, as [`Self::alloc_small`] and
    /// [`Self::retire`] take them.
    ///
    /// # Panics
    ///
    /// If `mutator` is not bound to these spaces.
    #[inline]
    pub fn local<'m>(&self, mutator: &'m Mutator) -> (&'m BumpBuffer, &'m LocalAllocator) {
        let record = mutator.record().cast::<MutatorRecord>();
        assert!(!record.is_null(), "a carrier not bound to a collector");
        // SAFETY: a non-null word at 0x50 is a record `bind` made from
        // `Box::into_raw` (only `bind` and `unbind` write it, `pub(crate)`),
        // which `unbind` alone frees, through `&mut Mutator`: so it lives
        // while `mutator` is borrowed, and is read only through `&`, its
        // words being cells.
        let record = unsafe { &*record };
        assert_eq!(
            record.owner, self.id,
            "a carrier bound to another heap's collector"
        );
        (mutator.buffer(), &record.local)
    }

    /// The mark epoch.
    #[inline]
    pub fn epoch(&self) -> Epoch {
        self.epoch
    }

    /// The block pool.
    #[inline]
    pub fn pool(&self) -> &BlockPool {
        &self.pool
    }

    /// The carved reservation.
    #[inline]
    pub fn regions(&self) -> &Regions {
        self.pool.regions()
    }

    /// The majors completed, mod 256.
    #[inline]
    pub fn major(&self) -> u8 {
        self.major
    }

    /// The `metadata-bytes` key: the claimed blocks' metadata and entries.
    pub fn metadata_bytes(&self) -> usize {
        self.pool.metadata_bytes()
    }

    /// The `sparse-bytes` key (`PRD/GC_PRD.md` §17.1; 5e.5, #1057): the bytes
    /// of the blocks in which the last major marked something, and less than
    /// a quarter of the block. A heap that moves nothing cannot give them
    /// back. A block taken since that major is not among them, nor one of
    /// the large-object space, whose free pages are the recycle cache's.
    pub fn sparse_bytes(&self) -> usize {
        let regions = self.regions();
        (0..self.pool.claimed_blocks())
            .map(|k| regions.entry(BlockIndex::new(k)))
            .filter(|e| {
                space_id::is_swept(e.space())
                    && e.counted_epoch() == self.major
                    && (1..SPARSE).contains(&e.live_granules())
            })
            .count()
            * BLOCK
    }

    /// Start a major (§9.1), in the order its steps need: every mutator's
    /// buffers retired ([`Self::retire`]), since a buffer still live would
    /// allocate into a block the scan may classify; then what the slices
    /// since the last major left of its sweep ([`Self::sweep_slice`]), which
    /// reads the epoch before the flip; then the flip ([`Self::flip`]).
    ///
    /// The last major marked everything live: that sweep frees what it did
    /// not mark. A marking given up half way, as a panic gives one up,
    /// leaves a heap that no other major may run on (core drops it).
    ///
    /// Answers the block entries that sweep still had to read: 0 where the
    /// slices were through, and then nothing here grows with the heap.
    pub fn begin_major(&mut self, buffers: &[(&BumpBuffer, &LocalAllocator)]) -> u32 {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        self.paused.set(true);
        for &(buf, l) in buffers {
            self.retire(buf, l);
            // What was logged is dropped: this major derives it all again.
            l.log.with(StoreLog::restart);
        }
        let left = self.finish_sweep();
        self.flip();
        left
    }

    /// One slice of the last major's sweep, after its pause (5e.5, #1057):
    /// blocks classified, then blocks caught up, [`SLICE`]'s worth of either;
    /// then free blocks decommitted, while more than `keep` bytes of empty
    /// blocks hold memory. Answers whether there is more. Called between two
    /// allocations, any number of times: it moves nothing and frees nothing
    /// a program can reach, so any poll may run it, beneath a `NoGcScope`
    /// too. Never in a pause.
    pub fn sweep_slice(&self, keep: usize) -> bool {
        self.sweep_some(SLICE, keep, DECOMMIT_AFTER)
    }

    /// All that is left of the last major's sweep, at once: an idle
    /// collection's, before the wait that brought it (5e.6, #1057). Every
    /// empty block but `keep` bytes of them gives its memory back, though
    /// that major alone found it empty: no cycle follows that might want it
    /// soon. Where some went, [`Returns`] judges the last paced decommit no
    /// more: what is taken again may be either's.
    pub fn sweep_now(&self, keep: usize) {
        let runs = self.pool.cycle_blocks().div_ceil(RUN_BLOCKS);
        self.undecommitted.set(runs);
        let before = self.decommitted.get();
        while self.sweep_some(SLICE, keep, 1) {}
        if self.decommitted.get() != before {
            self.returns.with(|returns| returns.since = None);
        }
    }

    /// [`Self::sweep_slice`], of `left` block entries' worth, whose decommit
    /// takes the blocks that `after` majors running have found empty.
    fn sweep_some(&self, mut left: u32, keep: usize, after: u8) -> bool {
        while left != 0 {
            let Some(block) = self.pool.next_unclassified() else {
                break;
            };
            self.file(block, self.classify(block));
            left -= 1;
        }
        // With work left, the classification is through.
        self.catch_up(&mut left);
        // And with some left still, every block is caught up.
        self.decommit(&mut left, keep, after);
        let more = left == 0;
        // Last, so that every block is on its list.
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        if !more {
            self.protect_free_runs();
        }
        more
    }

    /// Every slice left of the last major's sweep, for a major that starts
    /// and for the tests, but the decommit, which is dropped. Answers the
    /// block entries it read, one in each walk.
    pub fn finish_sweep(&self) -> u32 {
        let left = self.pool.unclassified() + self.pool.cycle_blocks() - self.caught_up.get();
        while self.sweep_slice(usize::MAX) {}
        left
    }

    /// The empty blocks that hold memory, once every slice left of the last
    /// major's sweep has run but the decommit: what is allocated in before
    /// another block is taken.
    pub fn empty_blocks(&self) -> u32 {
        self.finish_sweep();
        self.pool.free_blocks() + self.large_cached_blocks()
    }

    /// Give back the memory of free blocks, from the highest run down, while
    /// `left` lasts and more than `keep` bytes of empty blocks hold some, the
    /// large-object space's cached pages among them: from one run at most
    /// ([`BlockPool::decommit_run`]), after which nothing is left. A block
    /// goes once `after` majors running have found it empty.
    ///
    /// # Panics
    ///
    /// In check builds, in a major's pause.
    fn decommit(&self, left: &mut u32, keep: usize, after: u8) {
        while *left != 0 && self.undecommitted.get() != 0 {
            let keep = u32::try_from(keep.div_ceil(BLOCK)).unwrap_or(u32::MAX);
            let empty = self.pool.free_blocks() + self.large_cached_blocks();
            let spare = empty.saturating_sub(keep);
            if spare == 0 {
                self.undecommitted.set(0);
                return;
            }
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            assert!(!self.paused.get(), "a decommit in a major's pause");
            self.return_idle_blocks(spare, after);
            let run = self.undecommitted.get() - 1;
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            self.unprotect_run_of(BlockIndex::new(run * RUN_BLOCKS));
            let (went, through) = self.pool.decommit_run(run, spare, DECOMMITS, after);
            if through {
                self.undecommitted.set(run);
            }
            if went != 0 {
                self.decommitted.set(self.decommitted.get() + went as usize);
                if after == DECOMMIT_AFTER {
                    self.returns.with(Returns::went);
                }
            }
            *left = if went == 0 {
                left.saturating_sub(RUN_BLOCKS)
            } else {
                0
            };
        }
    }

    /// The bytes of the blocks that the slices have given back to the system
    /// since the heap was made, a block counted each time it went: the
    /// `bytes-decommitted` key (5e.5, #1057).
    pub fn bytes_decommitted(&self) -> u64 {
        self.decommitted.get() as u64 * BLOCK as u64
    }

    /// The world runs again: the major that [`Self::begin_major`] started is
    /// over, and its slices may decommit.
    pub(crate) fn end_major(&self) {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        self.paused.set(false);
    }

    /// The next mark epoch, the major count up one, and the pool's cycle
    /// restarted, so every block claimed so far is classified again. A
    /// collector calls [`Self::begin_major`], which runs it after the
    /// retires and the sweep that must come first; the tests call it alone.
    pub(crate) fn flip(&mut self) {
        self.epoch = self.epoch.next();
        self.marks = self.marks & !STATE | self.epoch.get();
        self.major = self.major.wrapping_add(1);
        self.pool.begin_cycle();
        self.caught_up.set(0);
        let retaken = self.pool.retaken() != 0;
        let decommits = self.returns.with(|returns| returns.major(retaken));
        let runs = self.pool.cycle_blocks().div_ceil(RUN_BLOCKS);
        (self.undecommitted).set(if decommits { runs } else { 0 });
    }

    /// Retire a mutator's buffers (§9.1): `buf`, the apart lane's, the old
    /// allocator's, the descriptors' and the overflow buffers to `(0, 0)`,
    /// and the blocks they
    /// held `FULL`, the rest of each left for the next cycle. A block left
    /// partly swept stays unstamped.
    ///
    /// The room they had left goes back off [`LocalAllocator::refilled`].
    pub fn retire(&self, buf: &BumpBuffer, l: &LocalAllocator) {
        l.give_back(self.room(buf, l));
        buf.set(0, 0);
        self.retire_lane(&l.small);
        l.apart_buf.set(0, 0);
        self.retire_lane(&l.apart);
        l.old_buf.set(0, 0);
        self.retire_lane(&l.old);
        l.code_buf.set(0, 0);
        self.retire_lane(&l.code);
    }

    /// The bytes handed out to `l`'s buffers, `buf` among them, that nothing
    /// is allocated in yet.
    pub fn room(&self, buf: &BumpBuffer, l: &LocalAllocator) -> usize {
        [
            (buf, &l.small),
            (&l.apart_buf, &l.apart),
            (&l.old_buf, &l.old),
            (&l.code_buf, &l.code),
        ]
        .into_iter()
        .map(|(buf, lane)| self.hole_room(buf, lane) + (lane.over.limit() - lane.over.ap()))
        .sum()
    }

    /// The bytes left of the hole `buf` bumps into, in `lane`'s block: to
    /// the hole's end, which a lowered limit is short of.
    #[inline]
    fn hole_room(&self, buf: &BumpBuffer, lane: &Lane) -> usize {
        match (buf.ap(), index(lane.block.get())) {
            (0, _) | (_, None) => 0,
            (ap, Some(block)) => {
                let base = self.regions().block_addr(block).get();
                base + lane.cursor.get() as usize * GRANULE - ap
            }
        }
    }

    /// Give up what is left of the hole `buf` bumps into, which the request
    /// at hand did not fit: the next refill looks past it.
    fn give_up(&self, buf: &BumpBuffer, lane: &Lane, l: &LocalAllocator) {
        l.give_back(self.hole_room(buf, lane));
        buf.set(0, 0);
    }

    /// [`Self::retire`] for one space's lane.
    fn retire_lane(&self, lane: &Lane) {
        if let Some(block) = index(lane.block.get()) {
            self.regions().entry(block).set_state(block_state::FULL);
            lane.block.set(0);
            lane.cursor.set(0);
        }
        if let Some(block) = index(lane.over_block.get()) {
            self.regions().entry(block).set_state(block_state::FULL);
            lane.over_block.set(0);
        }
        lane.over.set(0, 0);
    }

    /// Clear the start bytes of earlier epochs in every small-object block
    /// that no sweep has taken to its end in this major or the one before,
    /// and stamp it swept in this major (decision 9 of 5a.6's plan on
    /// #1053), while `left` lasts, from where the last call stopped. Run
    /// between two flips, at the epoch the last major marked: a start byte
    /// of either other epoch is an object that has died since, and one of
    /// them is the epoch the next flip brings.
    ///
    /// A block allocation is sweeping is cleared as any other: a hole before
    /// its cursor holds no epoch, and one after it stays a hole, whose bytes
    /// the lazy sweep has yet to zero.
    ///
    /// It clears only `STATE`, and only where it holds an epoch, so an
    /// object allocated since the last major, whose start byte's `STATE` is
    /// 0, keeps its other bits (`HASHED`, #1055). The rest of a dead
    /// object's bytes, its `END` among them, wait for the lazy sweep, which
    /// zeroes a hole before anything is allocated in it. The stamp is the
    /// one a sweep to the end would have left, so classification after the
    /// flip files the block: its `swept_epoch` is not the new major's. It is
    /// this major's, which this cycle's classification takes for a block
    /// allocated into, so it must have passed the block already.
    fn catch_up(&self, left: &mut u32) {
        let regions = self.regions();
        let live = self.epoch.get();
        // One claimed since the flip was stamped as it was taken.
        let end = self.pool.cycle_blocks();
        while *left != 0 && self.caught_up.get() < end {
            let block = BlockIndex::new(self.caught_up.get());
            self.caught_up.set(block.get() + 1);
            *left -= 1;
            let entry = regions.entry(block);
            if !space_id::is_swept(entry.space())
                || self.major.wrapping_sub(entry.swept_epoch()) < 2
            {
                continue;
            }
            clear_stale_states(regions.block_meta(block), live);
            entry.set_swept_epoch(self.major);
            *left = left.saturating_sub(CLEAR);
        }
    }

    /// The whole catch-up sweep, without the classification before it.
    #[cfg(test)]
    fn catch_up_sweep(&self) {
        self.catch_up(&mut u32::MAX.clone());
    }

    /// The poisoning sweep (`PRD/GC_PRD.md` §16, "Poison under lazy
    /// sweep"; 5b.1, #1054): every granule of the committed blocks that no
    /// live object covers is filled with [`GC_POISON`], so that a stale
    /// reference reads poison, which the marker and the verifier refuse,
    /// where the lazy sweep would have left a dead object's words readable
    /// until its hole is reused. Run at the end of a major's pause, in check
    /// builds, before anything is allocated.
    ///
    /// It reads liveness by the lazy sweep's rule ([`next_hole`]): a
    /// granule whose `STATE` is the epoch starts a live object, which runs
    /// to the first `END` at or after it (where there is none, the rest of
    /// the block is taken as live, which the verifier reports as
    /// `MissingEnd`). Every other granule of a small-object block, and every
    /// granule of a free one, is poisoned. Two facts make that sound at the
    /// end of the pause: the marking has stamped every live object with the
    /// epoch, and [`Self::begin_major`] retired every buffer, so no hole is
    /// being allocated into. It writes only data: the metadata, which the
    /// lazy sweep and the allocator read, is left as it is, and nothing an
    /// allocation reads was in the poisoned words (an allocation writes
    /// every word of its object).
    ///
    /// Answers the granules it poisoned.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) fn poison_free(&self) -> u64 {
        let regions = self.regions();
        let epoch = self.epoch.get();
        let mut poisoned = 0;
        // A run of free granules from `g`, poisoned with one copy: granule
        // by granule, two checked stores each, a major's sweep of a heap's
        // blocks cost a core test under Miri seconds (5b.5, #1054).
        let mut poison = |base: usize, g: usize, run: usize| {
            debug_assert!(g + run <= GRANULES_PER_BLOCK);
            let at = Address::new(base + g * GRANULE);
            debug_assert!(regions.block_of(at).is_some());
            // SAFETY: `run` granules of one block of the data from `at`,
            // inside the reservation, written through its base's
            // provenance (`ptr_in_data`), from a static of as many words or
            // more. The world is stopped (the pause), and no reference to
            // a granule no live object covers is held across the sweep:
            // every access to the words is through a `HeapSlot` made anew
            // from the base, or a raw pointer from it (`HeapSlot::at`'s
            // contract).
            unsafe {
                std::ptr::copy_nonoverlapping(
                    POISON_BLOCK.as_ptr(),
                    regions.ptr_in_data(at).cast::<Word>().as_ptr(),
                    2 * run,
                );
            }
            poisoned += run as u64;
        };
        for k in 0..self.pool.claimed_blocks() {
            let block = BlockIndex::new(k);
            let base = regions.block_addr(block).get();
            match regions.entry(block).space() {
                space if space_id::is_swept(space) => {
                    let meta = regions.block_meta(block);
                    let mut g = 0;
                    while g < GRANULES_PER_BLOCK {
                        if meta[g].load() & STATE == epoch {
                            match meta[g..].iter().position(|m| m.load() & END != 0) {
                                Some(n) => g += n + 1,
                                None => break,
                            }
                        } else {
                            let run = meta[g..]
                                .iter()
                                .position(|m| m.load() & STATE == epoch)
                                .unwrap_or(GRANULES_PER_BLOCK - g);
                            poison(base, g, run);
                            g += run;
                        }
                    }
                }
                // A protected run's blocks were poisoned before it was
                // protected, and a write would fault; one to a decommitted
                // block would take its memory again.
                space_id::NONE
                    if regions.entry(block).flags() & block_flags::PROTECTED != 0
                        || block_state::is_gone(regions.entry(block).state()) => {}
                space_id::NONE => poison(base, 0, GRANULES_PER_BLOCK),
                _ => {}
            }
        }
        poisoned
    }

    /// The quarantine of freed holes (`PRD/GC_PRD.md` §16; 5b.1, #1054): a
    /// granule this major freed is held out of reuse for two collections,
    /// so that a stale reference to the object that was there reads the
    /// poison the sweep leaves rather than an object allocated over it.
    /// Run in the pause, in check builds, after marking and before
    /// classification and the poisoning sweep.
    ///
    /// It walks each small-object block by the lazy sweep's rule (a start
    /// granule of the epoch runs to its first `END`), and changes only the
    /// `STATE` of the granules no live object covers, clearing their other
    /// bits:
    /// - one in [`STATE_QUARANTINED_OLD`] is released, to 0, which the lazy
    ///   sweep takes as a hole: two majors have passed since it was freed;
    /// - one in [`STATE_QUARANTINED`] becomes [`STATE_QUARANTINED_OLD`];
    /// - any other whose two words are not both `GC_POISON` held an object
    ///   that this major freed, and enters, as [`STATE_QUARANTINED`]. A
    ///   granule the poisoning sweep filled at an earlier major, and that
    ///   nothing was allocated over since, is free already and stays as it
    ///   is: an allocation writes every word of its object, and
    ///   `check_storable` refuses to store the poison.
    ///
    /// A granule that enters moves to its next generation
    /// ([`Regions::next_generation`]; 5b.1 PR 3): every reference stamped
    /// while its object lived is stale from here on, and the marker, the
    /// verifier and the accessors' [`Regions::check_stamp`] refuse it
    /// whatever is allocated there after the quarantine. The quarantine and
    /// the poison cover two collections; the stamp covers 65,535 reuses,
    /// stress interval 1 included, where two collections are two
    /// allocations.
    ///
    /// The lazy sweep passes a held granule without taking or zeroing it,
    /// and classification counts it as occupied, so a block of nothing but
    /// garbage goes to the free list two majors after its objects died.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) fn quarantine(&self) -> Quarantined {
        let regions = self.regions();
        let epoch = self.epoch.get();
        let mut done = Quarantined::default();
        for k in 0..self.pool.claimed_blocks() {
            let block = BlockIndex::new(k);
            if !space_id::is_swept(regions.entry(block).space()) {
                continue;
            }
            let base = regions.block_addr(block).get();
            let meta = regions.block_meta(block);
            // SAFETY: the block's first byte, in the data; the words read
            // through it below are the block's, inside it. The pause has
            // the world stopped, and nothing writes them meanwhile.
            let words = unsafe { regions.ptr_in_data(Address::new(base)) }.cast::<Word>();
            let mut g = 0;
            while g < GRANULES_PER_BLOCK {
                let state = meta[g].load() & STATE;
                if state == epoch {
                    match meta[g..].iter().position(|m| m.load() & END != 0) {
                        Some(n) => g += n + 1,
                        None => break,
                    }
                    continue;
                }
                match state {
                    STATE_QUARANTINED_OLD => {
                        meta[g].store(0);
                        done.released += 1;
                    }
                    STATE_QUARANTINED => {
                        meta[g].store(STATE_QUARANTINED_OLD);
                        done.aged += 1;
                    }
                    _ => {
                        // Read through the block's pointer: through a
                        // checked slot each, the words cost a core test
                        // under Miri seconds a major (5b.5, #1054).
                        // SAFETY: granule `g`'s two words, inside the block,
                        // aligned (the base is the block's); a raw read, as
                        // `HeapSlot::at`'s contract allows beside slots.
                        let (car, cdr) =
                            unsafe { (words.add(2 * g).read(), words.add(2 * g + 1).read()) };
                        if !(car == GC_POISON && cdr == GC_POISON) {
                            let at = base + g * GRANULE;
                            meta[g].store(STATE_QUARANTINED);
                            regions.next_generation(Address::new(at));
                            done.entered += 1;
                        }
                    }
                }
                g += 1;
            }
        }
        done
    }

    /// Whether each major's sweep ends by protecting every run whose blocks
    /// are all free ([`Self::protect_free_runs`]). A heap whose memory cannot
    /// protect ([`crate::vm::VecBacked`]) must leave it off: the first run
    /// to protect would panic. Off unless set.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub fn set_protect_free_runs(&self, on: bool) {
        self.protect_free.set(on);
    }

    /// Protect `PROT_NONE` the data of every run of [`RUN_BLOCKS`] blocks,
    /// counted from the first, whose blocks are all free and that is not
    /// protected already, and flag its blocks [`block_flags::PROTECTED`]
    /// (`PRD/GC_PRD.md` §16; 5b.1, #1054): a stale reference into one then
    /// faults where it is read, at once. Run at the end of a major's sweep
    /// ([`Self::sweep_slice`]), once every block is on its list, and so
    /// after the pause's poisoning sweep, which skips a protected run, where
    /// [`Self::set_protect_free_runs`] asked for it; the take of any block
    /// of a run lifts the protection of all ([`Self::take_empty`]). Only
    /// data is protected: the metadata and the entries stay readable.
    /// Answers the runs it protected.
    ///
    /// # Panics
    ///
    /// Where the system refuses the protection.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) fn protect_free_runs(&self) -> u32 {
        if !self.protect_free.get() {
            return 0;
        }
        let regions = self.regions();
        let mut protected = 0;
        for run in 0..self.pool.claimed_blocks() / RUN_BLOCKS {
            let blocks = (run * RUN_BLOCKS..(run + 1) * RUN_BLOCKS).map(BlockIndex::new);
            let entries = || blocks.clone().map(|block| regions.entry(block));
            if !entries().all(|e| e.space() == space_id::NONE)
                || entries().all(|e| e.flags() & block_flags::PROTECTED != 0)
            {
                continue;
            }
            // SAFETY: every block of the run is free, so no object is in
            // its data, no buffer bumps into it, whose block has its space,
            // and no reference into it is live; an allocation takes a
            // block only through `clear_taken`, which lifts the protection
            // first. Nothing else reads a free block's data but the
            // poisoning sweep, which skips the flag set below.
            let status = unsafe { regions.reservation().protect(regions.run_range(run), false) };
            if let Err(error) = status {
                panic!("PROT_NONE on run {run} of the heap's blocks: {error}");
            }
            entries().for_each(|e| e.set_flags(e.flags() | block_flags::PROTECTED));
            protected += 1;
        }
        protected
    }

    /// Lift the protection of `block`'s run, if [`Self::protect_free_runs`]
    /// set it, before the block is handed to allocation.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn unprotect_run_of(&self, block: BlockIndex) {
        let regions = self.regions();
        if regions.entry(block).flags() & block_flags::PROTECTED == 0 {
            return;
        }
        let run = block.get() / RUN_BLOCKS;
        // SAFETY: making pages accessible again breaks no reference.
        let status = unsafe { regions.reservation().protect(regions.run_range(run), true) };
        if let Err(error) = status {
            panic!("lifting PROT_NONE from run {run} of the heap's blocks: {error}");
        }
        for b in run * RUN_BLOCKS..(run + 1) * RUN_BLOCKS {
            let entry = regions.entry(BlockIndex::new(b));
            entry.set_flags(entry.flags() & !block_flags::PROTECTED);
        }
    }

    /// Classify every block the cycle's scan has not reached (decision D6).
    pub fn classify_rest(&self) {
        while let Some(block) = self.pool.next_unclassified() {
            self.file(block, self.classify(block));
        }
    }

    /// The first byte of `bytes` new bytes for a small object, bumped from
    /// `buf` or, where it has no room, from [`Self::alloc_slow`]. Its words
    /// are not initialized: the caller writes every one (§8). It never
    /// collects.
    ///
    /// `bytes` is a multiple of 16, at most 256: a larger object goes to
    /// [`Self::alloc_slow`] directly.
    ///
    /// # Panics
    ///
    /// Where every block is claimed, the process stops (ruling T2-5 (a) on
    /// #1052).
    #[inline(always)]
    pub fn alloc_small(&self, buf: &BumpBuffer, l: &LocalAllocator, bytes: usize) -> NonNull<u8> {
        match self.bump_small(buf, bytes) {
            Some(start) => start,
            None => self.alloc_slow(buf, l, bytes),
        }
    }

    /// [`Self::alloc_small`]'s fast path alone: `None` where `buf` has no
    /// room, for a caller with something of its own to do at a refill, as
    /// core charges the bytes one hands out (5e.4, #1057).
    #[inline(always)]
    pub fn bump_small(&self, buf: &BumpBuffer, bytes: usize) -> Option<NonNull<u8>> {
        debug_assert!(
            bytes != 0 && bytes.is_multiple_of(GRANULE) && bytes <= MEDIUM_MAX,
            "a small allocation of {bytes} B"
        );
        let ap = buf.ap();
        // A retired buffer, `(0, 0)`, always misses: `bytes` is not 0.
        if let Some(end) = ap.checked_add(bytes)
            && end <= buf.limit()
        {
            buf.ap.set(end);
            let regions = self.regions();
            debug_assert!(
                regions.block_of(Address::new(ap)).is_some(),
                "a buffer outside the data"
            );
            // SAFETY: a buffer is set only by a refill, to a hole of a block
            // of the data (`refill`, `alloc_slow`), and a retired one never
            // gets here: so `ap` is in the data, inside the reservation.
            // Its range check was a tenth of `cons` (5b.5, #1054).
            return Some(unsafe { regions.ptr_in_data(Address::new(ap)) });
        }
        None
    }

    /// The first byte of `bytes` new bytes, where the fast path had no room
    /// or the object is over 256 B (§8's steps 2 to 4). It refills `buf`
    /// from the current block's next hole, then from a recyclable block
    /// swept from its start, then from an empty block (off the free list,
    /// or the scan's next empty one), then from a fresh block; the cycle's
    /// scan classifies and files each block it passes on the way. An object
    /// over 256 B goes to the overflow allocator instead, and one over 8 KiB
    /// to the large-object space ([`Self::alloc_large`]; 5d.1, #1056). It
    /// never collects and never runs Scheme.
    ///
    /// # Panics
    ///
    /// If `bytes` is 0 or not a multiple of 16. Where every block is
    /// claimed, the process stops (ruling T2-5 (a) on #1052).
    #[cold]
    #[inline(never)]
    pub fn alloc_slow(&self, buf: &BumpBuffer, l: &LocalAllocator, bytes: usize) -> NonNull<u8> {
        if bytes > SMALL_MAX {
            return self.alloc_large(l, bytes);
        }
        self.slow(SOS, buf, &l.small, l, bytes)
    }

    /// The first byte of `bytes` new bytes in the small-object space, for an
    /// object that mostly dies before the next major (5c.4, #1055): core's
    /// VM closures. They are bumped into blocks of their own, so that their
    /// garbage leaves no holes among the objects the main lane lays out,
    /// which a program keeps: with closures in the main lane, `earley`,
    /// which keeps a million pairs and makes closures by the million,
    /// marked four times slower at its peak, its pairs spread over 104 MB
    /// where they had filled 66. Its words are not initialized: the caller
    /// writes every one (§8). It never collects and never runs Scheme.
    ///
    /// # Panics
    ///
    /// As [`Self::alloc_slow`], for `bytes`.
    #[inline(always)]
    pub fn alloc_apart(&self, l: &LocalAllocator, bytes: usize) -> NonNull<u8> {
        match self.bump_apart(l, bytes) {
            Some(start) => start,
            None => self.apart_slow(l, bytes),
        }
    }

    /// [`Self::alloc_apart`]'s fast path alone, as [`Self::bump_small`].
    #[inline(always)]
    pub fn bump_apart(&self, l: &LocalAllocator, bytes: usize) -> Option<NonNull<u8>> {
        let buf = &l.apart_buf;
        let ap = buf.ap();
        // A retired buffer, `(0, 0)`, misses any request.
        let end = ap + bytes;
        if end <= buf.limit() && bytes <= MEDIUM_MAX {
            buf.ap.set(end);
            return Some(self.regions().ptr(Address::new(ap)));
        }
        None
    }

    /// [`Self::alloc_apart`] past its buffer: the next hole of its block,
    /// then an empty block, off the free list or the scan's next one, then
    /// the holes of recyclable blocks, then a fresh block; over 256 B, the
    /// main lane's overflow allocator, and over 8 KiB the large-object
    /// space. Empty blocks come first, the reverse
    /// of [`Self::alloc_slow`]'s order, so that its objects stay among their
    /// own; a fresh block comes last in both, so the lane commits memory
    /// only where the main lane would: a program whose closures leave one
    /// survivor in every block fills their holes before it grows.
    #[inline(never)]
    pub(crate) fn apart_slow(&self, l: &LocalAllocator, bytes: usize) -> NonNull<u8> {
        if bytes > SMALL_MAX {
            return self.alloc_large(l, bytes);
        }
        check_request(bytes);
        if bytes > MEDIUM_MAX {
            return self.overflow(SOS, &l.small, l, bytes);
        }
        let (buf, lane) = (&l.apart_buf, &l.apart);
        self.give_up(buf, lane, l);
        if let Some(block) = index(lane.block.get()) {
            if let Some(start) = self.refill(block, buf, lane, l, bytes) {
                return start;
            }
            self.finish(block);
            lane.block.set(0);
        }
        if let Some(block) = self.take_free(SOS.space, SOS.active) {
            return self.bump_whole(block, buf, lane, l, bytes);
        }
        while let Some(block) = self.take_recyclable(SOS) {
            lane.block.set(block.get() + 1);
            lane.cursor.set(0);
            if let Some(start) = self.refill(block, buf, lane, l, bytes) {
                return start;
            }
            self.finish(block);
            lane.block.set(0);
        }
        let block = self.take_fresh(SOS.space, SOS.active);
        self.bump_whole(block, buf, lane, l, bytes)
    }

    /// The first byte of `bytes` new bytes in the non-moving space, for an
    /// object allocated old (§7, §8; 5c.1, #1055): bumped from the old
    /// allocator's buffer, or from its slow path, which takes the non-moving
    /// space's holes and blocks by the small-object space's steps. Its words
    /// are not initialized: the caller writes every one (§8). It never
    /// collects and never runs Scheme. Before stage 7 an object allocated
    /// old is an object of the non-moving space and no more: every
    /// collection is a major, and the remember-whole list has nothing to do.
    ///
    /// # Panics
    ///
    /// As [`Self::alloc_slow`], for `bytes`, and where `bytes` is over
    /// 8 KiB: no kind is allocated old at that size, and one that must not
    /// move has the large-object space.
    #[inline]
    pub fn alloc_old(&self, l: &LocalAllocator, bytes: usize) -> NonNull<u8> {
        self.old_in(NMS, &l.old_buf, &l.old, l, bytes)
    }

    /// [`Self::alloc_old`] for a code descriptor (5c.6, #1055): a block of
    /// the descriptors' own class of the non-moving space, whose holes no
    /// other kind's object is allocated in, nor a descriptor in another's.
    /// Only a block the major found empty passes between the classes, over
    /// the one free list.
    ///
    /// # Panics
    ///
    /// As [`Self::alloc_old`], for `bytes`.
    #[inline]
    pub fn alloc_code(&self, l: &LocalAllocator, bytes: usize) -> NonNull<u8> {
        self.old_in(CODE, &l.code_buf, &l.code, l, bytes)
    }

    /// `bytes` new bytes of `space`, a class of the non-moving space, from
    /// its buffer and lane in `l`.
    #[inline(always)]
    fn old_in(
        &self,
        space: Swept,
        buf: &BumpBuffer,
        lane: &Lane,
        l: &LocalAllocator,
        bytes: usize,
    ) -> NonNull<u8> {
        let ap = buf.ap();
        if bytes != 0
            && bytes <= MEDIUM_MAX
            && let Some(end) = ap.checked_add(bytes)
            && end <= buf.limit()
        {
            debug_assert!(bytes.is_multiple_of(GRANULE), "an allocation of {bytes} B");
            buf.ap.set(end);
            return self.regions().ptr(Address::new(ap));
        }
        self.slow(space, buf, lane, l, bytes)
    }

    /// The first byte of `bytes` new bytes in the immortal space (§7; 5c.1,
    /// #1055), bumped into its current block, or into a block taken empty
    /// where it does not fit, the old block's tail left unused for good: the
    /// space is append-only, never swept, never scanned, and holds only
    /// what the binary and the program text bound (M1), which references
    /// nothing mortal. The object's last granule gets `END` and its block's
    /// live count its granules, so a check build can walk the block. Its
    /// words are not initialized: the caller writes every one. It never
    /// collects.
    ///
    /// # Panics
    ///
    /// As [`Self::alloc_old`], for `bytes`.
    pub fn alloc_immortal(&self, bytes: usize) -> NonNull<u8> {
        check_request(bytes);
        let buf = &self.immortal;
        let ap = buf.ap();
        let start = match ap.checked_add(bytes) {
            Some(end) if ap != 0 && end <= buf.limit() => {
                buf.ap.set(end);
                ap
            }
            _ => {
                let block = self.take_empty(space_id::IMMORTAL, block_state::IMMORTAL);
                self.immortal_block.set(block.get() + 1);
                self.immortal_blocks.set(self.immortal_blocks.get() + 1);
                let start = self.regions().block_addr(block).get();
                buf.set(start + bytes, start + BLOCK);
                start
            }
        };
        let regions = self.regions();
        let granules = (bytes / GRANULE) as u16;
        regions
            .meta(Address::new(start + bytes - GRANULE))
            .fetch_or(END);
        let block = index(self.immortal_block.get()).expect("the immortal block");
        let entry = regions.entry(block);
        entry.set_live_granules(entry.live_granules() + granules);
        regions.ptr(Address::new(start))
    }

    /// The immortal space's blocks, all claimed for good, in bytes.
    pub fn immortal_bytes(&self) -> usize {
        self.immortal_blocks.get() as usize * BLOCK
    }

    /// The slow path of one swept space (§8's steps 2 to 4), for
    /// [`Self::alloc_slow`] and [`Self::alloc_old`]: `buf` and `lane` are
    /// that space's in `l`. It refills `buf` from the lane's block's next
    /// hole, then from a recyclable block of the space swept from its
    /// start, then from an empty block (off the free list, or the scan's
    /// next empty one), then from a fresh block; the cycle's scan classifies
    /// and files each block it passes on the way. An object over 256 B goes
    /// to the lane's overflow allocator instead.
    fn slow(
        &self,
        space: Swept,
        buf: &BumpBuffer,
        lane: &Lane,
        l: &LocalAllocator,
        bytes: usize,
    ) -> NonNull<u8> {
        check_request(bytes);
        if bytes > MEDIUM_MAX {
            return self.overflow(space, lane, l, bytes);
        }
        let regions = self.regions();
        let ap = buf.ap();
        if let Some(block) = index(lane.block.get()) {
            // A lowered limit: the hole still has room, so bump into it and
            // leave the buffer lowered.
            let hole_end = regions.block_addr(block).get() + lane.cursor.get() as usize * GRANULE;
            if ap != 0 {
                if ap + bytes <= hole_end {
                    buf.set(ap + bytes, ap + bytes);
                    return regions.ptr(Address::new(ap));
                }
                // [`Self::give_up`], its room read already: a heap whose
                // holes are an object long comes here at every allocation.
                l.give_back(hole_end - ap);
                buf.set(0, 0);
            }
            // §8 step 3: the next hole of the current block.
            if let Some(start) = self.refill(block, buf, lane, l, bytes) {
                return start;
            }
            self.finish(block);
            lane.block.set(0);
        }
        // §8 step 4: a recyclable block, swept from its start; a block with
        // no hole that fits is finished, and the next one tried.
        while let Some(block) = self.take_recyclable(space) {
            lane.block.set(block.get() + 1);
            lane.cursor.set(0);
            if let Some(start) = self.refill(block, buf, lane, l, bytes) {
                return start;
            }
            self.finish(block);
            lane.block.set(0);
        }
        // Then an empty block, or a fresh one: either is one hole.
        let block = self.take_empty(space.space, space.active);
        self.bump_whole(block, buf, lane, l, bytes)
    }

    /// The first byte of `bytes` new bytes at the start of `block`, an
    /// empty block taken for `lane`: one hole, which `buf` bumps from now
    /// on.
    fn bump_whole(
        &self,
        block: BlockIndex,
        buf: &BumpBuffer,
        lane: &Lane,
        l: &LocalAllocator,
        bytes: usize,
    ) -> NonNull<u8> {
        let regions = self.regions();
        let start = regions.block_addr(block).get();
        lane.block.set(block.get() + 1);
        lane.cursor.set(GRANULES_PER_BLOCK as u16);
        l.charge(BLOCK);
        buf.set(start + bytes, start + BLOCK);
        regions.ptr(Address::new(start))
    }

    /// Refill `buf` from the next hole of `block` at least `bytes` long,
    /// sweeping from `lane`'s cursor, and answer the request's first byte;
    /// or `None` where the block has no such hole. A block swept to its end
    /// is stamped swept.
    fn refill(
        &self,
        block: BlockIndex,
        buf: &BumpBuffer,
        lane: &Lane,
        l: &LocalAllocator,
        bytes: usize,
    ) -> Option<NonNull<u8>> {
        let regions = self.regions();
        let min = (bytes / GRANULE) as u16;
        let (hole, cursor) = next_hole(
            regions.block_meta(block),
            lane.cursor.get(),
            self.epoch,
            min,
        );
        lane.cursor.set(cursor);
        if cursor as usize == GRANULES_PER_BLOCK {
            regions.entry(block).set_swept_epoch(self.major);
        }
        let hole = hole?;
        let base = regions.block_addr(block).get();
        let (start, end) = (
            base + hole.start as usize * GRANULE,
            base + hole.end as usize * GRANULE,
        );
        l.charge(end - start);
        buf.set(start + bytes, end);
        Some(regions.ptr(Address::new(start)))
    }

    /// A recyclable block of `space` for a mutator, in the space's active
    /// state: off the space's recyclable list, or the first the cycle's
    /// scan finds, the blocks it passes on the way filed.
    fn take_recyclable(&self, space: Swept) -> Option<BlockIndex> {
        let block = self
            .pool
            .pop_recyclable(space.space)
            .or_else(|| self.scan_for(Class::Recyclable, space.space))?;
        self.regions().entry(block).set_state(space.active);
        Some(block)
    }

    /// Classify blocks of the cycle's scan until one is `want`, of `space`
    /// where it is recyclable (an empty block is any space's), filing the
    /// others ([`Self::file`]), and answer it unfiled; `None` once the scan
    /// is through.
    fn scan_for(&self, want: Class, space: u8) -> Option<BlockIndex> {
        while let Some(block) = self.pool.next_unclassified() {
            let class = self.classify(block);
            if class == want
                && (class != Class::Recyclable || self.regions().entry(block).space() == space)
            {
                return Some(block);
            }
            self.file(block, class);
        }
        None
    }

    /// Put a classified block on its list: an empty one on the free list, a
    /// recyclable one on its space's recyclable list. The rest stay where
    /// they are.
    fn file(&self, block: BlockIndex, class: Class) {
        match class {
            Class::Empty => self.pool.push_free(block),
            Class::Recyclable => self.pool.push_recyclable(block),
            Class::Full | Class::Free | Class::Taken | Class::Other => {}
        }
    }

    /// The one classification rule (decisions D6 and D8 on #1053), which
    /// also writes the entry: an empty block's state, live count and stamp,
    /// a full block's state, and the run of empty majors of every block it
    /// classifies (not one taken this cycle, nor an immortal one). It does
    /// not file the block: a recyclable one's state is set as it is filed
    /// or taken. A block of the non-moving space is classified by the
    /// small-object space's rule (5c.1, #1055), and an empty one goes on the
    /// one free list, for either space to take.
    fn classify(&self, block: BlockIndex) -> Class {
        let entry = self.regions().entry(block);
        match entry.space() {
            space if space_id::is_swept(space) => {}
            space_id::NONE => {
                // On the free list since an earlier cycle.
                entry.set_empty_majors(entry.empty_majors().saturating_add(1));
                return Class::Free;
            }
            _ => return Class::Other,
        }
        // Taken this cycle: stamped swept at its take, and swept by no
        // allocation since, since the scan has not reached it. Before the
        // scan, `swept_epoch` is an earlier major's (or one 256 majors old,
        // which skips the block for a cycle: it stays as it is).
        if entry.swept_epoch() == self.major {
            return Class::Taken;
        }
        debug_assert!(
            !matches!(
                entry.state(),
                block_state::SOS_ACTIVE | block_state::NMS_ACTIVE
            ),
            "block {} in use at its classification",
            block.get()
        );
        // In check builds the granules in quarantine are occupied (5b.1).
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        let held = self
            .regions()
            .block_meta(block)
            .iter()
            .filter(|m| matches!(m.load() & STATE, STATE_QUARANTINED | STATE_QUARANTINED_OLD))
            .count() as u16;
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        let held = 0;
        let counted = entry.counted_epoch() == self.major;
        if !counted && held == 0 {
            // Marking counted nothing in it: nothing is live. Re-stamped, so
            // its stamp never ages toward the wrap at 256.
            entry.set_state(block_state::FREE);
            entry.set_live_granules(0);
            entry.set_counted_epoch(self.major);
            entry.set_empty_majors(entry.empty_majors().saturating_add(1));
            return Class::Empty;
        }
        entry.set_empty_majors(0);
        // A count over 2048 is one aliased past the wrap: none free (D8).
        let live = if counted { entry.live_granules() } else { 0 };
        let occupied = live.saturating_add(held).min(GRANULES_PER_BLOCK as u16);
        if GRANULES_PER_BLOCK as u16 - occupied >= RECYCLABLE_MIN_FREE {
            Class::Recyclable
        } else {
            entry.set_state(block_state::FULL);
            Class::Full
        }
    }

    /// An object over 256 B, bumped into `lane`'s overflow block, or into a
    /// new empty block of `space` where it does not fit, the old one's tail
    /// left for the next cycle (§7: empty blocks only).
    fn overflow(&self, space: Swept, lane: &Lane, l: &LocalAllocator, bytes: usize) -> NonNull<u8> {
        let over = &lane.over;
        let ap = over.ap();
        if ap != 0 && ap + bytes <= over.limit() {
            over.ap.set(ap + bytes);
            return self.regions().ptr(Address::new(ap));
        }
        if let Some(block) = index(lane.over_block.get()) {
            self.finish(block);
        }
        let block = self.take_empty(space.space, space.active);
        let start = self.regions().block_addr(block).get();
        lane.over_block.set(block.get() + 1);
        l.give_back(over.limit() - ap);
        l.charge(BLOCK);
        over.set(start + bytes, start + BLOCK);
        self.regions().ptr(Address::new(start))
    }

    /// A block taken empty for `space`, in `state`: one that is empty
    /// already ([`Self::take_free`]), or a fresh one.
    fn take_empty(&self, space: u8, state: u8) -> BlockIndex {
        self.take_free(space, state)
            .unwrap_or_else(|| self.take_fresh(space, state))
    }

    /// An empty block taken for `space`, in `state`: off the free list, or
    /// the first empty block the cycle's scan finds, the recyclable ones it
    /// passes going on their space's recyclable list, or a decommitted one,
    /// with its 2048 metadata bytes cleared; `None` where there is none of
    /// them. Stamped as [`Self::stamp_taken`] says.
    fn take_free(&self, space: u8, state: u8) -> Option<BlockIndex> {
        let block = self
            .pool
            .pop_free()
            .or_else(|| self.scan_for(Class::Empty, space))
            .or_else(|| self.pool.pop_gone())?;
        self.clear_taken(block);
        self.stamp_taken(block, space, state);
        Some(block)
    }

    /// Ready a block taken off the free list: its run's protection lifted,
    /// where a check build set it, a decommitted one's data poisoned there,
    /// as a fresh one's is, and its metadata bytes cleared.
    fn clear_taken(&self, block: BlockIndex) {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            self.unprotect_run_of(block);
            if block_state::is_gone(self.regions().entry(block).state()) {
                self.poison_words(self.regions().block_addr(block), BLOCK / 8);
            }
        }
        // Per byte, through the cells (decision D10 on #1053).
        for meta in self.regions().block_meta(block) {
            meta.store(0);
        }
    }

    /// `blocks` contiguous blocks taken empty for `space`, in `state`, their
    /// metadata cleared: free ones, or fresh ones past the frontier
    /// ([`BlockPool::take_run`]; 5d.1, #1056). Where the pool has neither,
    /// the process stops, as [`Self::take_fresh`] does.
    ///
    /// The last major's classification is finished first where the free
    /// blocks found so far hold no such run: the heap does not grow while it
    /// may have the room (5e.5, #1057).
    pub(super) fn take_blocks(&self, blocks: u32, space: u8, state: u8) -> BlockIndex {
        if self.pool.unclassified() != 0 && !self.pool.has_free_run(blocks) {
            self.classify_rest();
        }
        let Some((first, fresh)) = self.pool.take_run(blocks) else {
            self.regions().exhausted_by(blocks as usize)
        };
        for block in (first.get()..first.get() + blocks).map(BlockIndex::new) {
            if block.get() < fresh {
                self.clear_taken(block);
            } else {
                #[cfg(any(debug_assertions, feature = "gc-check"))]
                self.poison_words(self.regions().block_addr(block), BLOCK / 8);
            }
            self.stamp_taken(block, space, state);
        }
        first
    }

    /// Give `block`, of the large-object space, back to the pool, all of it
    /// free, and found so by `majors` majors: in a pause not counting this
    /// one, whose scan is still to come.
    pub(super) fn return_block(&self, block: BlockIndex, majors: u8) {
        let entry = self.regions().entry(block);
        debug_assert_eq!(entry.space(), space_id::LOS);
        entry.set_flags(0);
        entry.set_empty_majors(majors);
        self.pool.push_free(block);
    }

    /// Fill `words` words of the data from `at`, all in one block, with
    /// [`GC_POISON`], in one copy: word by word through checked slots, a
    /// fresh block cost a core test under Miri three seconds (5b.5, #1054).
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(super) fn poison_words(&self, at: Address, words: usize) {
        let regions = self.regions();
        assert!(at.is_aligned(8) && regions.block_of(at).is_some());
        assert!(words * 8 <= regions.room_from(at));
        // SAFETY: `words` words of one block of the data from `at`, checked
        // above, inside the reservation, written through its base's
        // provenance from a static of as many or more. The callers fill
        // only bytes no live object covers: a block just claimed, which no
        // word names yet, and a freed run, in the pause. Every access to
        // them is through a `HeapSlot` made anew from the base, or a raw
        // pointer from it (`HeapSlot::at`'s contract).
        unsafe {
            std::ptr::copy_nonoverlapping(
                POISON_BLOCK.as_ptr(),
                regions.ptr_in_data(at).cast::<Word>().as_ptr(),
                words,
            );
        }
    }

    /// A block fresh from the frontier taken for `space`, in `state`, whose
    /// metadata bytes the reservation made zero. Where every block is
    /// claimed, the process stops (ruling T2-5 (a) on #1052). Stamped as
    /// [`Self::stamp_taken`] says.
    fn take_fresh(&self, space: u8, state: u8) -> BlockIndex {
        let regions = self.regions();
        let block = match self.pool.take_fresh() {
            // A check build poisons a fresh block, so that every free
            // granule reads as poison, as a freed one does, and the
            // quarantine takes only what an object held (5b.1).
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            Some(block) => {
                self.poison_words(regions.block_addr(block), BLOCK / 8);
                block
            }
            #[cfg(not(any(debug_assertions, feature = "gc-check")))]
            Some(block) => block,
            None => regions.exhausted(),
        };
        self.stamp_taken(block, space, state);
        block
    }

    /// The entry of a block taken empty for `space`, in `state`: stamped
    /// with this major, its live count, flags and run of empty majors reset;
    /// its pins are 0, since it holds no object.
    fn stamp_taken(&self, block: BlockIndex, space: u8, state: u8) {
        let entry = self.regions().entry(block);
        debug_assert_eq!(entry.pin_count(), 0, "an empty block with pins");
        entry.set_space(space);
        entry.set_state(state);
        entry.set_flags(0);
        entry.set_live_granules(0);
        entry.set_counted_epoch(self.major);
        entry.set_swept_epoch(self.major);
        entry.set_empty_majors(0);
    }

    /// A block no more allocation goes to this cycle: `FULL`, swept this
    /// major; its tail, if any, is left for the next cycle.
    fn finish(&self, block: BlockIndex) {
        let entry = self.regions().entry(block);
        entry.set_state(block_state::FULL);
        entry.set_swept_epoch(self.major);
    }

    /// Mark the object at `span` (§9.1), a span validation answered just
    /// now (`Regions::object_at`, `Regions::span_of`): its start byte's
    /// `STATE` the epoch, its other bits kept (`KEPT_BY_MARK`, and a
    /// one-granule object's own `END`); `END` on its last granule; and its
    /// granules added to its block's live count, which is zeroed and
    /// re-stamped first where it counts an earlier major. Answers the start
    /// byte's bits from before the mark (the marker reads their `KEYHINT`,
    /// 5a.7), or `None`, changing nothing, where the object was marked this
    /// major already.
    ///
    /// It reads neither the start byte nor the block again: validation read
    /// both, and the span carries them, so a mark and its validation load
    /// the start byte once between them, where they loaded it once each and
    /// found the block twice (Q-B1 (b) on #1053, the lever of (a) that
    /// costs no check; validation and the mark were 15% and 23% of a pairs
    /// major in #1113's profile).
    ///
    /// On a generational heap it arms the object for the write barrier too:
    /// `LOG` on each of its granules ([`super::log`], 7a).
    ///
    /// The span must be fresh: nothing may have written its start byte
    /// since validation read it. The marker keeps that by marking each span
    /// as soon as it is validated, on one thread, and a debug build asserts
    /// it. Under the `threaded` feature the epoch is set by `set_state`,
    /// which reads the byte again, as a parallel marker would have to.
    ///
    /// # Panics
    ///
    /// In debug builds, if the span is not in the data, the byte changed
    /// since validation, or the extent leaves its block or is empty:
    /// validation put it there, so release builds check it no more (5b.5).
    #[inline(always)]
    pub(crate) fn mark_span(&self, span: &crate::space::mark::ObjSpan) -> Option<u8> {
        let regions = self.regions();
        let marks = self.marks;
        let old = span.meta;
        if (old ^ marks) & STATE == 0 {
            return None;
        }
        // SAFETY: validation put the span in its block, in the data
        // (`Regions::object_at`, `span_of`).
        let start = unsafe { regions.meta_in_data(span.start) };
        debug_assert_eq!(start.load(), old, "a span marked after its byte changed");
        debug_assert!(
            span.granules >= 1
                && span.start.get() - regions.block_addr(span.block).get()
                    + span.granules as usize * GRANULE
                    <= BLOCK,
            "{} granules at {:?} leave their block",
            span.granules,
            span.start
        );
        #[cfg(not(feature = "threaded"))]
        if span.granules == 1 {
            // One granule, its last too: the mark and its `END` in one
            // store, as a pair is marked (5b.5, #1054).
            start.store(old & !STATE | marks | END);
        } else {
            start.store(old & !STATE | marks);
            if span.granules > 2 && marks & LOG != 0 {
                self.arm(span.start, u32::from(span.granules));
            }
            let last = Address::new(span.start.get() + (span.granules as usize - 1) * GRANULE);
            // SAFETY: the span's last granule, in its block (as above).
            unsafe { regions.meta_in_data(last) }.fetch_or(END | marks & LOG);
        }
        #[cfg(feature = "threaded")]
        {
            start.set_state(marks & STATE);
            if marks & LOG != 0 {
                self.arm(span.start, u32::from(span.granules));
            }
            let last = Address::new(span.start.get() + (span.granules as usize - 1) * GRANULE);
            // SAFETY: the span's last granule, in its block (as above).
            unsafe { regions.meta_in_data(last) }.fetch_or(END);
        }
        // SAFETY: the span's block, which validation found in the data.
        let entry = unsafe { regions.entry_of(span.block) };
        if entry.counted_epoch() != self.major {
            entry.set_live_granules(0);
            entry.set_counted_epoch(self.major);
        }
        entry.set_live_granules(entry.live_granules().saturating_add(span.granules));
        Some(old)
    }

    /// [`Self::mark_span`] for the object of `granules` granules at
    /// `address`, for the tests: the span made here, its byte and block
    /// read now, so the tests mark by the marker's path.
    #[cfg(test)]
    pub(crate) fn mark_object(&self, address: Address, granules: u32) -> Option<u8> {
        let regions = self.regions();
        let block = regions.block_of(address).expect("an address in the data");
        let meta = regions.meta(address).load();
        if regions.entry(block).space() == space_id::LOS {
            return self.mark_large(address, granules, meta);
        }
        let span = crate::space::mark::ObjSpan {
            start: address,
            granules: granules as u16,
            kind: crate::layout::KindId::new(0),
            block,
            meta,
        };
        self.mark_span(&span)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::KindId;
    use crate::meta::{END, HASHED, LOG, STATE_FORWARDED};
    use crate::space::blocks::CARVE_PER_BLOCK;
    use crate::test_model::{Str, TABLE, Vector, init_headered, init_pair};
    use crate::vm::{VecBacked, VirtualMemory};
    use crate::word::Word;
    use std::collections::HashSet;

    /// Spaces over a 2 MiB allocation, the size the tests keep to, since an
    /// allocation is not lazy and Miri walks it.
    fn spaces() -> Spaces {
        let size = 2 << 20;
        let reservation = Reservation::new_in(Box::new(VecBacked), size, size).unwrap();
        Spaces::new(reservation).unwrap()
    }

    /// The offset of `p` from the data's base.
    fn offset(spaces: &Spaces, p: NonNull<u8>) -> usize {
        p.addr().get() - spaces.regions().data_base().get()
    }

    fn block_of(spaces: &Spaces, p: NonNull<u8>) -> BlockIndex {
        spaces
            .regions()
            .block_of(Address::new(p.addr().get()))
            .unwrap()
    }

    #[test]
    fn pairs_go_16_bytes_apart_and_roll_into_the_next_block() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        for k in 0..=GRANULES_PER_BLOCK {
            let p = spaces.alloc_small(&buf, &l, 16);
            assert_eq!(offset(&spaces, p), 16 * k, "pair {k}");
            // SAFETY: `p` is 16 new bytes of the spaces' data, unread.
            unsafe { init_pair(p, Word::from_raw(8 * k as u64), Word::from_raw(0)) };
        }
        assert_eq!(l.block(), Some(BlockIndex::new(1)));
        let regions = spaces.regions();
        assert_eq!(regions.entry(BlockIndex::new(0)).state(), block_state::FULL);
        let car = regions.slot(Address::new(regions.data_base().get() + 16 * 7));
        assert_eq!(
            car.load(),
            Word::from_raw(56),
            "the pair's words were written"
        );
    }

    #[test]
    fn a_mix_of_sizes_never_crosses_a_block_or_overlaps() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let mut lcg: u64 = 0x2545_f491_4f6c_dd1d;
        let mut spans = Vec::new();
        for _ in 0..if cfg!(miri) { 300 } else { 5000 } {
            lcg = lcg
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let bytes = 16 * (1 + (lcg >> 33) as usize % 16);
            let p = spaces.alloc_small(&buf, &l, bytes);
            let start = offset(&spaces, p);
            assert_eq!(start % GRANULE, 0);
            assert_eq!(start / BLOCK, (start + bytes - 1) / BLOCK, "inside a block");
            spans.push((start, start + bytes));
        }
        spans.sort_unstable();
        for pair in spans.windows(2) {
            assert!(pair[0].1 <= pair[1].0, "{:?} overlaps", pair);
        }
    }

    #[test]
    fn an_object_over_256_bytes_goes_to_a_block_small_ones_never_use() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let small = spaces.alloc_small(&buf, &l, 32);
        let over = spaces.alloc_slow(&buf, &l, 304);
        assert_ne!(block_of(&spaces, over), block_of(&spaces, small));
        assert_eq!(l.overflow_block(), Some(block_of(&spaces, over)));
        // Small objects fill their block and the next, never the overflow
        // block; the next overflow object follows the first.
        for _ in 0..GRANULES_PER_BLOCK {
            let p = spaces.alloc_small(&buf, &l, 16);
            assert_ne!(block_of(&spaces, p), block_of(&spaces, over));
        }
        let next = spaces.alloc_slow(&buf, &l, 304);
        assert_eq!(offset(&spaces, next), offset(&spaces, over) + 304);
    }

    /// The apart lane's objects share no block with the main lane's, whose
    /// pairs stay one granule apart however many apart objects are made
    /// between them; one over 256 B goes to the overflow block, as any does.
    #[test]
    fn apart_objects_keep_to_blocks_of_their_own() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let first = spaces.alloc_small(&buf, &l, 16);
        for k in 1..if cfg!(miri) { 100 } else { 3000 } {
            let apart = spaces.alloc_apart(&l, 32);
            let pair = spaces.alloc_small(&buf, &l, 16);
            if k < GRANULES_PER_BLOCK {
                assert_eq!(offset(&spaces, pair), offset(&spaces, first) + 16 * k);
            }
            assert_ne!(block_of(&spaces, apart), block_of(&spaces, pair));
        }
        let over = spaces.alloc_apart(&l, 304);
        assert_eq!(l.overflow_block(), Some(block_of(&spaces, over)));
        assert_ne!(l.apart_block(), l.overflow_block());
    }

    /// The apart lane's order: an empty block, then a recyclable block's
    /// holes, then a fresh block, where the main lane fills the holes first.
    #[test]
    fn the_apart_lane_takes_empty_blocks_then_holes_then_a_fresh_one() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let objects = fill_blocks(&spaces, &l, 3);
        spaces.retire(&buf, &l);
        spaces.flip();
        // Block 0 keeps its second object, of 512 granules: 1,536 are free
        // in two holes, 96 objects of 256 B. Blocks 1 and 2 keep nothing.
        spaces.mark_object(at(objects[1]), 512);
        let next = |spaces: &Spaces| block_of(spaces, spaces.alloc_apart(&l, 256)).get();
        let taken: Vec<u32> = (0..2 * 128 + 96).map(|_| next(&spaces)).collect();
        assert!(taken[..256].iter().all(|&b| b == 1 || b == 2), "{taken:?}");
        assert!(taken[256..].iter().all(|&b| b == 0), "{taken:?}");
        assert_eq!(spaces.pool().committed_blocks(), 3);
        assert_eq!(next(&spaces), 3, "nothing left but a fresh block");
    }

    /// An apart lane's program that leaves a survivor for good in every
    /// block's worth it allocates commits no block for that: later objects
    /// fill the holes around the survivors, as the main lane's would. Two
    /// blocks' worth a cycle, for eight cycles, stay in three.
    #[test]
    fn apart_survivors_do_not_cost_a_block_each() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let mut kept = Vec::new();
        for _ in 0..8 {
            for k in 0..2 * 128 {
                let p = spaces.alloc_apart(&l, 256);
                if k % 128 == 0 {
                    kept.push(p);
                }
            }
            spaces.retire(&buf, &l);
            spaces.flip();
            for &p in &kept {
                spaces.mark_object(at(p), 16);
            }
        }
        assert!(spaces.pool().committed_blocks() <= 3);
    }

    #[test]
    fn retiring_takes_the_apart_lane_s_block() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let p = spaces.alloc_apart(&l, 32);
        let block = l.apart_block().expect("the apart lane's block");
        assert_eq!(block, block_of(&spaces, p));
        spaces.retire(&buf, &l);
        assert_eq!(l.apart_block(), None);
        assert_eq!(spaces.regions().entry(block).state(), block_state::FULL);
        assert_ne!(block_of(&spaces, spaces.alloc_apart(&l, 32)), block);
    }

    #[test]
    fn an_overflow_object_that_does_not_fit_takes_a_new_block() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        // Five fit in a block, with 2 KiB left that the sixth does not fit.
        let first = spaces.alloc_slow(&buf, &l, 6144);
        // A stamp the finish must overwrite: the major is 0 before any
        // flip, as a fresh entry's stamps are.
        let entry = spaces.regions().entry(block_of(&spaces, first));
        entry.set_swept_epoch(9);
        for k in 1..5 {
            let p = spaces.alloc_slow(&buf, &l, 6144);
            assert_eq!(offset(&spaces, p), offset(&spaces, first) + 6144 * k);
        }
        let sixth = spaces.alloc_slow(&buf, &l, 6144);
        let (old, new) = (block_of(&spaces, first), block_of(&spaces, sixth));
        assert_ne!(old, new);
        assert_eq!(offset(&spaces, sixth) % BLOCK, 0);
        assert_eq!(entry.state(), block_state::FULL);
        assert_eq!(entry.swept_epoch(), spaces.major());
        assert_eq!(buf.ap(), 0, "the small buffer is untouched");
    }

    /// Over 8 KiB an object goes to the large-object space, from either
    /// lane, and takes nothing of either's buffers.
    #[test]
    fn an_object_over_8_kib_goes_to_the_large_object_space() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        for k in 1..=2 {
            let p = if k == 1 {
                spaces.alloc_slow(&buf, &l, SMALL_MAX + 16)
            } else {
                spaces.alloc_apart(&l, SMALL_MAX + 16)
            };
            let block = spaces
                .regions()
                .block_of(Address::new(p.addr().get()))
                .unwrap();
            assert_eq!(spaces.regions().entry(block).space(), space_id::LOS);
            assert_eq!(spaces.large().objects, k);
        }
        assert_eq!(spaces.pool().committed_blocks(), 1, "a page each");
    }

    #[test]
    fn a_lowered_limit_takes_the_slow_path_into_the_same_hole() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let first = spaces.alloc_small(&buf, &l, 16);
        let refilled = l.refilled();
        buf.lower_limit(buf.ap());
        for k in 1..GRANULES_PER_BLOCK {
            let p = spaces.alloc_small(&buf, &l, 16);
            assert_eq!(offset(&spaces, p), offset(&spaces, first) + 16 * k);
            assert_eq!(buf.limit(), buf.ap(), "still lowered");
        }
        assert_eq!(l.refilled(), refilled, "no refill inside the hole");
        // The hole is used up: the next request refills, at the next
        // block's end.
        let next = spaces.alloc_small(&buf, &l, 16);
        assert_eq!(offset(&spaces, next), BLOCK);
        assert_eq!(buf.limit(), spaces.regions().data_base().get() + 2 * BLOCK);
        assert_eq!(l.refilled(), refilled + BLOCK);
    }

    #[test]
    fn the_same_requests_go_to_the_same_offsets() {
        let run = || {
            let spaces = spaces();
            let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
            let mut offsets = Vec::new();
            for k in 0..if cfg!(miri) { 200 } else { 3000 } {
                let p = match k % 7 {
                    0 => spaces.alloc_slow(&buf, &l, 512 + 16 * (k % 32)),
                    n => spaces.alloc_small(&buf, &l, 16 * ((5 * k + n) % 16 + 1)),
                };
                offsets.push(offset(&spaces, p));
            }
            offsets
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn refilled_and_metadata_bytes_move_only_at_a_refill() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        assert_eq!((l.refilled(), spaces.metadata_bytes()), (0, 0));
        spaces.alloc_small(&buf, &l, 16);
        let one = (BLOCK, 2064);
        assert_eq!((l.refilled(), spaces.metadata_bytes()), one);
        for _ in 1..GRANULES_PER_BLOCK / 16 {
            spaces.alloc_small(&buf, &l, 256);
        }
        assert_eq!((l.refilled(), spaces.metadata_bytes()), one);
        spaces.alloc_slow(&buf, &l, 512);
        assert_eq!(
            (l.refilled(), spaces.metadata_bytes()),
            (2 * BLOCK, 2 * 2064)
        );
    }

    /// What is handed out, less the room left, is what was allocated, to
    /// the byte, wherever a refill, an overflow block, a lowered limit or a
    /// retire falls (5e.4, #1057): over runs of holes too short for the
    /// next request, in each lane.
    #[test]
    fn the_bytes_handed_out_less_the_room_are_the_bytes_allocated() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let mut allocated = 0;
        // Enough that each lane goes past a block, inside the 2 MiB.
        let rounds = if cfg!(miri) { 300 } else { 3000 };
        for major in 0..3 {
            let mut kept = Vec::new();
            for k in 0..rounds {
                let bytes = 16 * ((7 * k + major) % 16 + 1);
                let big = 272 + 16 * (k % 40);
                let (start, bytes) = match (k % 27, k % 9) {
                    (3, _) => (spaces.alloc_slow(&buf, &l, big), big),
                    (4, _) => (spaces.alloc_apart(&l, big), big),
                    (5, _) => (spaces.alloc_old(&l, big), big),
                    (_, 0 | 5) => (spaces.alloc_apart(&l, bytes), bytes),
                    (_, 1) => (spaces.alloc_old(&l, bytes), bytes),
                    (_, 2) => (spaces.alloc_code(&l, bytes), bytes),
                    _ if k % 500 == 6 => (spaces.alloc_large(&l, SMALL_MAX + 16), SMALL_MAX + 16),
                    _ => (spaces.alloc_small(&buf, &l, bytes), bytes),
                };
                allocated += bytes;
                assert_eq!(l.refilled() - spaces.room(&buf, &l), allocated, "{k}");
                if k % 4 == 0 && bytes <= SMALL_MAX {
                    kept.push((start, bytes));
                }
                if k % 50 == 0 {
                    buf.lower_limit(buf.ap());
                }
            }
            spaces.begin_major(&[(&buf, &l)]);
            assert_eq!((l.refilled(), spaces.room(&buf, &l)), (allocated, 0));
            for (start, bytes) in kept {
                let granules = (bytes / GRANULE) as u32;
                assert!(spaces.mark_object(at(start), granules).is_some());
            }
        }
    }

    #[test]
    fn a_free_block_is_taken_before_a_fresh_one_and_its_metadata_cleared() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let pool = spaces.pool();
        let (a, b) = (pool.take_fresh().unwrap(), pool.take_fresh().unwrap());
        let meta = spaces.regions().block_meta(b);
        meta[0].store(1 | LOG);
        meta[GRANULES_PER_BLOCK - 1].store(END);
        // An entry as a used block leaves it, which the take must reset:
        // every flag but `PROTECTED`, which only a protected run's blocks
        // carry, and whose take lifts a protection.
        let entry = spaces.regions().entry(b);
        entry.set_live_granules(99);
        entry.set_flags(!crate::space::blocks::block_flags::PROTECTED);
        entry.set_counted_epoch(7);
        entry.set_swept_epoch(7);
        entry.set_empty_majors(3);
        pool.push_free(b);
        let p = spaces.alloc_small(&buf, &l, 16);
        assert_eq!(block_of(&spaces, p), b);
        assert!(meta.iter().all(|m| m.load() == 0), "cleared on take");
        assert_eq!(
            (entry.space(), entry.state(), entry.flags()),
            (space_id::SOS, block_state::SOS_ACTIVE, 0)
        );
        assert_eq!(
            (entry.live_granules(), entry.empty_majors()),
            (0, 0),
            "reset on take"
        );
        assert_eq!(
            (entry.counted_epoch(), entry.swept_epoch()),
            (spaces.major(), spaces.major()),
            "stamped on take"
        );
        // Then fresh blocks, past the frontier.
        for _ in 1..GRANULES_PER_BLOCK {
            spaces.alloc_small(&buf, &l, 16);
        }
        let q = spaces.alloc_small(&buf, &l, 16);
        assert!(block_of(&spaces, q) > a.max(b));
        assert_eq!(pool.committed_blocks(), 3);
    }

    #[test]
    fn a_headered_object_is_its_header_and_fixnum_zeroes() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let regions = spaces.regions();
        let word =
            |p: NonNull<u8>, k: usize| regions.slot(Address::new(p.addr().get() + 8 * k)).load();
        // Dirty the first block's words, so the zeroes are the writes'.
        let first = spaces.alloc_small(&buf, &l, 64);
        for k in 0..8 {
            regions
                .slot(Address::new(first.addr().get() + 8 * k))
                .store(Word::from_raw(!0));
        }
        let vector = first;
        let id: KindId = Vector::LAYOUT.id;
        assert_eq!(TABLE.kind(id).size_for(3), Some(32));
        // SAFETY: `vector` is 64 new bytes of the spaces' data, more than
        // the 32 a vector of 3 takes, read only through slots.
        unsafe { init_headered(vector, id, 3) };
        assert_eq!(Some(word(vector, 0)), Vector::LAYOUT.header_word(3));
        assert!((1..4).all(|k| word(vector, k) == Word::from_raw(0)));
        assert_eq!(word(vector, 4), Word::from_raw(!0), "past its 32 B");
        // A string of one unit: 12 B, rounded to 16, its tail word zero.
        let s = vector.map_addr(|a| a.checked_add(32).unwrap());
        // SAFETY: the 16 bytes after the vector are in the 64 allocated.
        unsafe { init_headered(s, Str::LAYOUT.id, 1) };
        assert_eq!(Some(word(s, 0)), Str::LAYOUT.header_word(1));
        assert_eq!(word(s, 1), Word::from_raw(0));
        assert_eq!(word(s, 2), Word::from_raw(!0));
    }

    // Marking one object, and the catch-up sweep (5a.6).

    #[test]
    fn marking_sets_the_epoch_and_end_and_counts_once() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let objects: Vec<_> = [16, 32, 272]
            .iter()
            .map(|&bytes| spaces.alloc_slow(&buf, &l, bytes.max(16)))
            .collect();
        spaces.begin_major(&[(&buf, &l)]);
        let regions = spaces.regions();
        let epoch = spaces.epoch().get();
        // One granule: the start byte is its own last, so it holds both.
        regions.meta(at(objects[0])).fetch_or(HASHED);
        assert!(spaces.mark_object(at(objects[0]), 1).is_some());
        assert_eq!(regions.meta(at(objects[0])).load(), epoch | END | HASHED);
        assert!(spaces.mark_object(at(objects[1]), 2).is_some());
        let second =
            |p: NonNull<u8>, k: usize| regions.meta(Address::new(p.addr().get() + 16 * k)).load();
        assert_eq!((second(objects[1], 0), second(objects[1], 1)), (epoch, END));
        assert!(spaces.mark_object(at(objects[2]), 17).is_some());
        assert_eq!(second(objects[2], 0), epoch);
        assert!(
            (1..16).all(|k| second(objects[2], k) == 0),
            "interior untouched"
        );
        assert_eq!(second(objects[2], 16), END);
        // Again: no change, and not counted twice.
        // The 272 B object went to the overflow allocator's block.
        let block = regions.block_of(at(objects[2])).unwrap();
        assert_ne!(Some(block), regions.block_of(at(objects[0])));
        assert_eq!(
            regions
                .entry(regions.block_of(at(objects[0])).unwrap())
                .live_granules(),
            3
        );
        assert_eq!(regions.entry(block).live_granules(), 17);
        assert!(spaces.mark_object(at(objects[2]), 17).is_none());
        assert_eq!(regions.entry(block).live_granules(), 17);
        assert_eq!(regions.entry(block).counted_epoch(), spaces.major());
    }

    /// A span marks from the byte validation read (Q-B1 (b) on #1053), so
    /// one whose byte was written since would write the stale bits back: a
    /// debug build refuses it. Here the byte gains `HASHED` between the two.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "a span marked after its byte changed")]
    fn a_span_whose_byte_changed_since_validation_is_refused() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let p = spaces.alloc_small(&buf, &l, 16);
        let regions = spaces.regions();
        let span = crate::space::mark::ObjSpan {
            start: at(p),
            granules: 1,
            kind: crate::layout::KindId::new(0),
            block: block_of(&spaces, p),
            meta: regions.meta(at(p)).load(),
        };
        regions.meta(at(p)).fetch_or(HASHED);
        spaces.mark_span(&span);
    }

    /// A carrier's record (Q-N2 (b) on #1053): `bind` writes the word at
    /// 0x50 and counts the carrier, allocation goes through the record and
    /// the carrier's own buffer at 0x00, and `unbind` retires both buffers,
    /// frees the record and clears the word, after which it binds again.
    #[test]
    fn a_carrier_binds_allocates_through_its_record_and_unbinds() {
        let spaces = spaces();
        let mut mutator = Mutator::new();
        assert!(mutator.record().is_null());
        spaces.bind(&mut mutator);
        assert!(!mutator.record().is_null());
        assert_eq!(spaces.bound(), 1);
        let (buf, l) = spaces.local(&mutator);
        assert!(std::ptr::eq(buf, mutator.buffer()));
        let small = spaces.alloc_small(buf, l, 16);
        let big = spaces.alloc_slow(buf, l, 512);
        let (block, over) = (block_of(&spaces, small), block_of(&spaces, big));
        assert_eq!((l.block(), l.overflow_block()), (Some(block), Some(over)));
        assert_ne!(buf.ap(), 0);
        spaces.unbind(&mut mutator);
        assert!(mutator.record().is_null());
        assert_eq!(spaces.bound(), 0);
        assert_eq!((mutator.buffer().ap(), mutator.buffer().limit()), (0, 0));
        for b in [block, over] {
            assert_eq!(spaces.regions().entry(b).state(), block_state::FULL);
        }
        spaces.bind(&mut mutator);
        assert_eq!(spaces.local(&mutator).1.block(), None, "a fresh record");
        spaces.unbind(&mut mutator);
    }

    /// A carrier bound to `spaces`, unbound when it drops, a panic's
    /// unwinding included, so the refusals below leak no record (Miri's
    /// leak check).
    struct Bound<'s> {
        spaces: &'s Spaces,
        mutator: Mutator,
    }

    impl<'s> Bound<'s> {
        fn new(spaces: &'s Spaces) -> Self {
            let mut mutator = Mutator::new();
            spaces.bind(&mut mutator);
            Self { spaces, mutator }
        }
    }

    impl Drop for Bound<'_> {
        fn drop(&mut self) {
            self.spaces.unbind(&mut self.mutator);
        }
    }

    #[test]
    #[should_panic(expected = "a carrier bound twice")]
    fn a_carrier_bound_twice_is_refused() {
        let (first, second) = (spaces(), spaces());
        let mut bound = Bound::new(&first);
        second.bind(&mut bound.mutator);
    }

    #[test]
    #[should_panic(expected = "a carrier bound to another heap's collector")]
    fn a_carrier_of_another_heap_is_refused() {
        let (first, second) = (spaces(), spaces());
        let bound = Bound::new(&first);
        assert_ne!(first.id(), second.id());
        second.local(&bound.mutator);
    }

    #[test]
    #[should_panic(expected = "a carrier not bound to a collector")]
    fn an_unbound_carrier_is_refused() {
        spaces().local(&Mutator::new());
    }

    #[test]
    fn a_count_from_an_earlier_major_is_zeroed_and_a_full_one_saturates() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let p = spaces.alloc_small(&buf, &l, 16);
        let q = spaces.alloc_small(&buf, &l, 32);
        let entry = spaces.regions().entry(block_of(&spaces, p));
        // Stamped one major back, and 255 back: both earlier majors.
        for stale in [
            spaces.major().wrapping_sub(1),
            spaces.major().wrapping_add(1),
        ] {
            entry.set_counted_epoch(stale);
            entry.set_live_granules(999);
            spaces.regions().meta(at(p)).store(0);
            assert!(spaces.mark_object(at(p), 1).is_some());
            assert_eq!(
                (entry.live_granules(), entry.counted_epoch()),
                (1, spaces.major())
            );
        }
        entry.set_live_granules(u16::MAX - 1);
        assert!(spaces.mark_object(at(q), 2).is_some());
        assert_eq!(
            entry.live_granules(),
            u16::MAX,
            "saturated, for readers to clamp"
        );
    }

    #[test]
    fn the_catch_up_sweep_clears_only_earlier_epochs_start_states() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let lagging = block_of(&spaces, spaces.alloc_small(&buf, &l, 16));
        let recent = block_of(&spaces, spaces.alloc_slow(&buf, &l, 512));
        let free = spaces.pool().take_fresh().unwrap();
        spaces.retire(&buf, &l);
        spaces.flip();
        spaces.flip();
        spaces.flip();
        let regions = spaces.regions();
        let (major, live) = (spaces.major(), spaces.epoch().get());
        let others: Vec<u8> = (1..=3).filter(|&e| e != live).collect();
        let bytes = [
            live | END,               // marked by the last major: kept
            others[0] | END,          // dead since: STATE cleared
            others[1] | HASHED | LOG, // dead since: STATE cleared
            HASHED,                   // allocated since: kept whole
            STATE_FORWARDED,          // no epoch: kept
            END,                      // a dead object's last granule
        ];
        for block in [lagging, recent, free] {
            for (meta, &b) in regions.block_meta(block).iter().zip(&bytes) {
                meta.store(b);
            }
        }
        regions
            .entry(lagging)
            .set_swept_epoch(major.wrapping_sub(2));
        regions.entry(recent).set_swept_epoch(major.wrapping_sub(1));
        regions.entry(free).set_swept_epoch(major.wrapping_sub(9));
        spaces.catch_up_sweep();
        let read = |block| -> Vec<u8> {
            regions.block_meta(block)[..bytes.len()]
                .iter()
                .map(MetaByte::load)
                .collect()
        };
        assert_eq!(
            read(lagging),
            [live | END, END, HASHED | LOG, HASHED, STATE_FORWARDED, END]
        );
        assert_eq!(
            regions.entry(lagging).swept_epoch(),
            major,
            "stamped before the flip"
        );
        assert_eq!(read(recent), bytes, "swept last major: not due");
        assert_eq!(read(free), bytes, "no space's: its take clears it");
        assert_eq!(regions.entry(recent).swept_epoch(), major.wrapping_sub(1));
    }

    /// A block of 2048 pairs, every one marked by major 1 and only those
    /// from 600 on afterwards, the first 600 dead: the block is recyclable
    /// from major 2, and no allocation sweeps it.
    fn a_block_dead_since_major_1() -> (Spaces, Vec<NonNull<u8>>, BumpBuffer, LocalAllocator) {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let pairs: Vec<_> = (0..GRANULES_PER_BLOCK)
            .map(|_| spaces.alloc_small(&buf, &l, 16))
            .collect();
        assert_eq!(block_of(&spaces, pairs[2047]), BlockIndex::new(0));
        spaces.begin_major(&[(&buf, &l)]);
        for &p in &pairs {
            spaces.mark_object(at(p), 1);
        }
        spaces.classify_rest();
        (spaces, pairs, buf, l)
    }

    /// The next major: begun, the survivors marked, the blocks classified.
    fn major_marking_from_600(
        spaces: &mut Spaces,
        pairs: &[NonNull<u8>],
        buffers: (&BumpBuffer, &LocalAllocator),
    ) {
        spaces.begin_major(&[buffers]);
        for &p in &pairs[600..] {
            spaces.mark_object(at(p), 1);
        }
        spaces.classify_rest();
    }

    #[test]
    fn an_object_dead_since_major_1_does_not_alias_at_majors_4_and_7() {
        let (mut spaces, pairs, buf, l) = a_block_dead_since_major_1();
        let epoch_1 = spaces.epoch();
        for major in 2..=7u8 {
            spaces.begin_major(&[(&buf, &l)]);
            assert_eq!(spaces.major(), major);
            let state = spaces.regions().meta(at(pairs[0])).load() & STATE;
            assert_ne!(
                state,
                spaces.epoch().get(),
                "pair 0 reads live at major {major}"
            );
            if major == 4 || major == 7 {
                assert_eq!(spaces.epoch(), epoch_1, "the epoch major 1 marked with");
            }
            for &p in &pairs[600..] {
                spaces.mark_object(at(p), 1);
            }
            spaces.classify_rest();
        }
        // The dead pairs' granules are reused: the block's first hole.
        let p = spaces.alloc_small(&buf, &l, 16);
        assert_eq!(offset(&spaces, p), 0);
    }

    /// The sweep in slices, with allocation between them (5e.5, #1057): one
    /// block entry a slice, and after each a pair allocated, whose identity
    /// hash is taken. The pairs that died at major 2 never read as live
    /// again, whichever of the slices, the allocations and the next major
    /// swept their block; every pair allocated keeps its bits and its place
    /// to itself; and the major after finds nothing left where the slices
    /// were through.
    #[test]
    fn slices_and_allocations_between_them_sweep_each_block_once() {
        for through in [false, true] {
            let (mut spaces, pairs, buf, l) = a_block_dead_since_major_1();
            let mut kept: Vec<NonNull<u8>> = pairs[600..].to_vec();
            let mut taken: HashSet<NonNull<u8>> = kept.iter().copied().collect();
            for major in 2..=8u8 {
                let left = spaces.begin_major(&[(&buf, &l)]);
                assert_eq!(spaces.major(), major);
                assert_eq!(left == 0, through && major > 2, "major {major}: {left}");
                for &p in &kept {
                    assert!(spaces.mark_object(at(p), 1).is_some(), "major {major}");
                }
                let entry = |k| spaces.regions().entry(BlockIndex::new(k));
                let live: usize = (0..spaces.pool().committed_blocks())
                    .filter(|&k| entry(k).counted_epoch() == major)
                    .map(|k| entry(k).live_granules() as usize)
                    .sum();
                assert_eq!(live, kept.len(), "major {major}");
                // Two walks of at least one block; stopped after one entry
                // where the slices are to be left unfinished.
                loop {
                    let more = spaces.sweep_some(1, usize::MAX, DECOMMIT_AFTER);
                    let p = spaces.alloc_small(&buf, &l, 16);
                    assert!(taken.insert(p), "major {major}: {p:?} allocated over");
                    assert_eq!(spaces.regions().meta(at(p)).load(), 0);
                    spaces.regions().meta(at(p)).fetch_or(HASHED);
                    kept.push(p);
                    if !more || !through {
                        break;
                    }
                }
                for &p in &kept[pairs.len() - 600..] {
                    let bits = spaces.regions().meta(at(p)).load();
                    assert_ne!(bits & HASHED, 0, "major {major}: {p:?} lost its bits");
                }
                let epoch = spaces.epoch().get();
                for &p in pairs[..600].iter().filter(|p| !taken.contains(p)) {
                    let state = spaces.regions().meta(at(p)).load() & STATE;
                    assert_ne!(state, epoch, "a dead pair reads live at {major}");
                }
            }
        }
    }

    /// `sparse-bytes` (5e.5, #1057): the blocks the last major found live in
    /// less than a quarter, neither the empty ones nor those taken since,
    /// before the slices as after them.
    #[test]
    fn a_sparse_block_is_one_the_last_major_left_under_a_quarter_live() {
        for (live, sparse) in [(0, 0), (1, 1), (SPARSE - 1, 1), (SPARSE, 0)] {
            let mut spaces = spaces();
            let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
            let pairs: Vec<_> = (0..GRANULES_PER_BLOCK)
                .map(|_| spaces.alloc_small(&buf, &l, 16))
                .collect();
            assert_eq!(spaces.sparse_bytes(), 0, "nothing marked yet");
            spaces.begin_major(&[(&buf, &l)]);
            for &p in &pairs[..live as usize] {
                spaces.mark_object(at(p), 1);
            }
            assert_eq!(spaces.sparse_bytes(), sparse * BLOCK, "{live} live");
            spaces.finish_sweep();
            // Into the block's holes, and then into a new block.
            for _ in 0..GRANULES_PER_BLOCK {
                spaces.alloc_small(&buf, &l, 16);
            }
            assert_eq!(spaces.sparse_bytes(), sparse * BLOCK, "{live} live, swept");
        }
    }

    /// A large request between two slices takes a run of blocks the last
    /// major emptied, which no slice has found yet, before the heap grows
    /// (5e.5, #1057).
    #[test]
    fn a_large_request_classifies_before_the_heap_grows() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        for _ in 0..8 * GRANULES_PER_BLOCK {
            spaces.alloc_small(&buf, &l, 16);
        }
        spaces.begin_major(&[(&buf, &l)]);
        let claimed = spaces.pool().committed_blocks();
        assert_eq!(spaces.pool().unclassified(), claimed);
        spaces.alloc_large(&l, 5 * BLOCK);
        assert_eq!(spaces.pool().committed_blocks(), claimed);
    }

    #[test]
    fn a_block_the_catch_up_sweep_stamps_is_classified_after_the_flip() {
        let (mut spaces, pairs, buf, l) = a_block_dead_since_major_1();
        major_marking_from_600(&mut spaces, &pairs, (&buf, &l));
        let swept = |spaces: &Spaces| spaces.regions().entry(BlockIndex::new(0)).swept_epoch();
        assert_eq!(swept(&spaces), 0, "never swept to its end since major 0");
        major_marking_from_600(&mut spaces, &pairs, (&buf, &l));
        assert_eq!(spaces.major(), 3);
        assert_eq!(
            swept(&spaces),
            2,
            "the catch-up's stamp: the major before the flip"
        );
        // Filed recyclable by major 3's classification, not skipped as taken.
        let p = spaces.alloc_small(&buf, &l, 16);
        assert_eq!(offset(&spaces, p), 0);
        assert_eq!(spaces.pool().committed_blocks(), 1);
    }

    #[test]
    fn begin_major_retires_then_catches_up_then_flips() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let (buf2, l2) = (BumpBuffer::default(), LocalAllocator::default());
        let live = spaces.alloc_small(&buf, &l, 16);
        spaces.begin_major(&[(&buf, &l)]);
        spaces.mark_object(at(live), 1);
        // Into the block the major left a pair in, whose sweep is not
        // through, and into a new one.
        let a = spaces.alloc_small(&buf, &l, 16);
        let b = spaces.alloc_slow(&buf2, &l2, 512);
        let (block_a, block_b) = (block_of(&spaces, a), block_of(&spaces, b));
        assert_eq!(block_a, block_of(&spaces, live));
        // Block a lags two majors and holds a start byte of the epoch the
        // flip brings.
        spaces
            .regions()
            .entry(block_a)
            .set_swept_epoch(spaces.major().wrapping_sub(2));
        let coming = spaces.epoch().next().get();
        spaces.regions().meta(at(a)).store(coming | END);
        let before = (spaces.major(), spaces.epoch());
        spaces.begin_major(&[(&buf, &l), (&buf2, &l2)]);
        assert_eq!(
            (buf.ap(), buf.limit(), l.block(), l2.overflow_block()),
            (0, 0, None, None)
        );
        for block in [block_a, block_b] {
            assert_eq!(spaces.regions().entry(block).state(), block_state::FULL);
        }
        assert_eq!(
            spaces.regions().meta(at(a)).load(),
            END,
            "cleared before the flip"
        );
        assert_eq!(spaces.regions().entry(block_a).swept_epoch(), before.0);
        assert_eq!(
            (spaces.major(), spaces.epoch()),
            (before.0 + 1, before.1.next())
        );
    }

    // The sweep, classification, the flip and retire.

    /// One block's metadata over `bytes`, and the epoch the sweep reads.
    fn sweep(bytes: &mut [u8; GRANULES_PER_BLOCK], from: u16, min: u16) -> (Option<Hole>, u16) {
        next_hole(MetaByte::from_mut_slice(bytes), from, Epoch::FIRST, min)
    }

    fn hole(start: u16, end: u16) -> Option<Hole> {
        Some(Hole { start, end })
    }

    /// A start byte of an object [`sweep`]'s epoch marked.
    const LIVE: u8 = Epoch::FIRST.get();

    #[test]
    fn the_sweep_skips_one_granule_and_longer_live_objects() {
        let mut bytes = [0u8; GRANULES_PER_BLOCK];
        // One-granule objects at 3 and 10, a three-granule one at 20..23.
        bytes[3] = LIVE | END;
        bytes[10] = LIVE | END;
        bytes[20] = LIVE;
        bytes[22] = END;
        assert_eq!(sweep(&mut bytes, 0, 1), (hole(0, 3), 3));
        assert_eq!(sweep(&mut bytes, 3, 1), (hole(4, 10), 10));
        assert_eq!(sweep(&mut bytes, 10, 1), (hole(11, 20), 20));
        assert_eq!(sweep(&mut bytes, 20, 1), (hole(23, 2048), 2048));
        assert_eq!(sweep(&mut bytes, 2048, 1), (None, 2048));
        // The live objects' bytes are as they were.
        assert_eq!(
            (bytes[3], bytes[10], bytes[20], bytes[21], bytes[22]),
            (LIVE | END, LIVE | END, LIVE, 0, END)
        );
    }

    #[test]
    fn the_sweep_handles_objects_at_the_block_s_edges_and_side_by_side() {
        // One object over the whole block: no hole.
        let mut bytes = [0u8; GRANULES_PER_BLOCK];
        bytes[0] = LIVE;
        bytes[2047] = END;
        assert_eq!(sweep(&mut bytes, 0, 1), (None, 2048));
        // One from granule 0, one ending at 2047, and two side by side.
        let mut bytes = [0u8; GRANULES_PER_BLOCK];
        bytes[0] = LIVE | END;
        bytes[1] = LIVE;
        bytes[2] = END;
        bytes[3] = LIVE | END;
        bytes[2040] = LIVE;
        bytes[2047] = END;
        assert_eq!(sweep(&mut bytes, 0, 1), (hole(4, 2040), 2040));
        assert_eq!(sweep(&mut bytes, 2040, 1), (None, 2048));
    }

    /// The catch-up sweep's clear, eight bytes at a time (5b.5, #1054),
    /// agrees with the byte-by-byte rule on every byte value at every
    /// offset in a word, for each live epoch.
    #[test]
    fn the_stale_state_clear_matches_the_bytewise_rule() {
        for live in 1..=3u8 {
            let mut fast = [0u8; GRANULES_PER_BLOCK];
            for (i, b) in fast.iter_mut().enumerate() {
                *b = ((i * 37 + i / 256) % 256) as u8;
            }
            let mut slow = fast;
            clear_stale_states(MetaByte::from_mut_slice(&mut fast), live);
            clear_stale_states_bytewise(MetaByte::from_mut_slice(&mut slow), live);
            assert_eq!(fast, slow, "live epoch {live}");
            assert!(fast.iter().any(|&b| b & STATE == live));
        }
    }

    #[test]
    fn a_hole_too_small_is_skipped_and_zeroed() {
        let mut bytes = [0u8; GRANULES_PER_BLOCK];
        bytes[0] = LIVE | END;
        bytes[1] = LOG; // a two-granule hole, 1..3, with stale bits
        bytes[2] = END;
        bytes[3] = LIVE | END;
        assert_eq!(sweep(&mut bytes, 0, 4), (hole(4, 2048), 2048));
        assert_eq!((bytes[1], bytes[2]), (0, 0), "the skipped hole is zeroed");
        assert!(bytes[4..].iter().all(|&b| b == 0));
    }

    #[test]
    fn stale_bits_inside_a_hole_are_the_hole_s_and_zeroed() {
        let mut bytes = [0u8; GRANULES_PER_BLOCK];
        // Another epoch's start, a stale `END`, a dead object's `HASHED`.
        bytes[5] = 2 | crate::meta::HASHED;
        bytes[6] = END;
        bytes[7] = 3 | END | LOG;
        bytes[9] = LIVE | END;
        assert_eq!(sweep(&mut bytes, 0, 1), (hole(0, 9), 9));
        assert!(bytes[..9].iter().all(|&b| b == 0));
        assert_eq!(bytes[9], LIVE | END);
    }

    #[test]
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[should_panic(expected = "with no END")]
    fn a_live_object_with_no_end_panics_in_check_builds() {
        let mut bytes = [0u8; GRANULES_PER_BLOCK];
        bytes[100] = LIVE;
        sweep(&mut bytes, 0, 200);
    }

    /// Objects of 8 KiB, four a block, through one overflow buffer: `blocks`
    /// whole blocks in index order.
    fn fill_blocks(spaces: &Spaces, l: &LocalAllocator, blocks: usize) -> Vec<NonNull<u8>> {
        let buf = BumpBuffer::default();
        (0..4 * blocks)
            .map(|_| spaces.alloc_slow(&buf, l, SMALL_MAX))
            .collect()
    }

    fn at(p: NonNull<u8>) -> Address {
        Address::new(p.addr().get())
    }

    #[test]
    fn a_survivor_s_words_and_metadata_are_untouched_after_its_block_is_refilled() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let pairs: Vec<_> = (0..4)
            .map(|k| {
                let p = spaces.alloc_small(&buf, &l, 16);
                // SAFETY: 16 new bytes of the spaces' data, unread.
                unsafe { init_pair(p, Word::from_raw(0x100 + k), Word::from_raw(0x200 + k)) };
                p
            })
            .collect();
        spaces.retire(&buf, &l);
        spaces.flip();
        spaces.mark_object(at(pairs[1]), 1);
        spaces.mark_object(at(pairs[3]), 1);
        // The block is recyclable, its holes 0..1, 2..3 and 4..2048.
        let got: Vec<_> = (0..3)
            .map(|_| offset(&spaces, spaces.alloc_small(&buf, &l, 16)))
            .collect();
        assert_eq!(got, [0, 32, 64]);
        let regions = spaces.regions();
        for k in [1, 3] {
            let a = at(pairs[k]).get();
            assert_eq!(
                regions.slot(Address::new(a)).load(),
                Word::from_raw(0x100 + k as u64)
            );
            assert_eq!(
                regions.slot(Address::new(a + 8)).load(),
                Word::from_raw(0x200 + k as u64)
            );
            let marked = spaces.epoch().get() | END;
            assert_eq!(
                regions.meta(Address::new(a)).load(),
                marked,
                "pair {k}'s metadata"
            );
        }
    }

    #[test]
    fn step_4_takes_a_recyclable_block_then_an_empty_one_then_a_fresh_one() {
        let mut spaces = spaces();
        let l = LocalAllocator::default();
        let objects = fill_blocks(&spaces, &l, 3);
        let buf = BumpBuffer::default();
        spaces.retire(&buf, &l);
        spaces.flip();
        // Block 1 keeps one 8 KiB object: 512 granules live, 1536 free.
        spaces.mark_object(at(objects[4]), 512);
        let mut blocks = Vec::new();
        for _ in 0..1536 / 16 + 2 * 128 + 1 {
            let block = block_of(&spaces, spaces.alloc_small(&buf, &l, 256));
            if blocks.last() != Some(&block) {
                blocks.push(block);
            }
        }
        // Block 1's holes, then the empty blocks the scan put on the free
        // list in order, then the frontier's next.
        let index = |k: u32| BlockIndex::new(k);
        assert_eq!(blocks, [index(1), index(0), index(2), index(3)]);
        assert_eq!(spaces.pool().committed_blocks(), 4);
    }

    /// One block taken and finished at major 0, then a flip: what the
    /// classifier reads, with its live count set to `live`.
    fn classified_with(live: u16) -> (Class, u8) {
        let mut spaces = spaces();
        let l = LocalAllocator::default();
        let objects = fill_blocks(&spaces, &l, 1);
        spaces.retire(&BumpBuffer::default(), &l);
        spaces.flip();
        let block = block_of(&spaces, objects[0]);
        let entry = spaces.regions().entry(block);
        entry.set_counted_epoch(spaces.major());
        entry.set_live_granules(live);
        (spaces.classify(block), entry.state())
    }

    #[test]
    fn a_block_with_512_granules_free_is_recyclable_and_with_511_full() {
        assert_eq!(classified_with(1535).0, Class::Recyclable, "513 free");
        assert_eq!(classified_with(1536).0, Class::Recyclable, "512 free");
        assert_eq!(
            classified_with(1537),
            (Class::Full, block_state::FULL),
            "511 free"
        );
        // A count past 2048, aliased under the wrap, is a full block.
        assert_eq!(classified_with(3000), (Class::Full, block_state::FULL));
        assert_eq!(classified_with(u16::MAX), (Class::Full, block_state::FULL));
    }

    #[test]
    fn a_free_block_counts_its_empty_majors_to_saturation() {
        let mut spaces = spaces();
        let l = LocalAllocator::default();
        let objects = fill_blocks(&spaces, &l, 1);
        let block = block_of(&spaces, objects[0]);
        spaces.retire(&BumpBuffer::default(), &l);
        for majors in 1..=3 {
            spaces.flip();
            spaces.classify_rest();
            let entry = spaces.regions().entry(block);
            assert_eq!(entry.empty_majors(), majors, "empty and then free");
            assert_eq!(
                (entry.space(), entry.state()),
                (space_id::NONE, block_state::FREE)
            );
        }
        spaces.regions().entry(block).set_empty_majors(254);
        for _ in 0..2 {
            spaces.flip();
            spaces.classify_rest();
            assert_eq!(spaces.regions().entry(block).empty_majors(), 255);
        }
    }

    /// Spaces of `blocks` blocks over `vm`, and as many of them filled with
    /// objects that nothing will mark, their first words written, retired.
    fn filled(vm: Box<dyn VirtualMemory>, blocks: u32) -> (Spaces, LocalAllocator) {
        let size = (blocks as usize + 1) * (BLOCK + CARVE_PER_BLOCK);
        let spaces = Spaces::new(Reservation::new_in(vm, size, size).unwrap()).unwrap();
        let l = LocalAllocator::default();
        for p in fill_blocks(&spaces, &l, blocks as usize) {
            (spaces.regions().slot(at(p))).store(Word::from_raw(8));
        }
        assert_eq!(spaces.pool().committed_blocks(), blocks);
        spaces.retire(&BumpBuffer::default(), &l);
        (spaces, l)
    }

    /// A major that marks what `mark` marks, and its slices, `keep` blocks of
    /// empty ones kept. Answers the slices that gave a block back.
    fn major_keeping(spaces: &mut Spaces, keep: usize, mark: impl Fn(&Spaces)) -> u32 {
        spaces.begin_major(&[]);
        mark(spaces);
        spaces.end_major();
        let mut gave = 0;
        loop {
            let before = spaces.bytes_decommitted();
            let more = spaces.sweep_slice(keep * BLOCK);
            gave += u32::from(spaces.bytes_decommitted() != before);
            if !more {
                return gave;
            }
        }
    }

    /// The states of blocks `blocks`, and the first word of each.
    fn states(spaces: &Spaces, blocks: std::ops::Range<u32>) -> Vec<(u8, u64)> {
        let regions = spaces.regions();
        (blocks.map(BlockIndex::new))
            .map(|b| {
                let word = regions.slot(regions.block_addr(b)).load().raw();
                (regions.entry(b).state(), word)
            })
            .collect()
    }

    /// The decommit (5e.5, #1057): a block goes at the second major running
    /// that finds it empty, not at the first; as many as are to be kept
    /// stay, the lowest; a run's metadata goes with the last of its blocks;
    /// and what went is taken after every block that holds memory, and
    /// before a fresh one.
    #[test]
    fn a_block_two_majors_found_empty_is_decommitted() {
        const ALL: u32 = RUN_BLOCKS + 9;
        let (mut spaces, l) = filled(Box::new(VecBacked), ALL);
        assert_eq!(major_keeping(&mut spaces, 0, |_| ()), 0, "found once");
        assert_eq!(spaces.pool().committed_blocks(), ALL);
        assert_eq!(
            states(&spaces, 0..ALL),
            vec![(block_state::FREE, 8); ALL as usize]
        );

        // The top run's blocks in one slice, the first run's in another.
        assert_eq!(major_keeping(&mut spaces, 5, |_| ()), 2);
        assert_eq!(spaces.pool().committed_blocks(), 5);
        assert_eq!(spaces.bytes_decommitted(), (ALL as u64 - 5) * BLOCK as u64);
        assert_eq!(states(&spaces, 0..5), [(block_state::FREE, 8); 5]);
        let gone = vec![(block_state::DECOMMITTED, 0); ALL as usize - 5];
        assert_eq!(states(&spaces, 5..ALL), gone);
        assert_eq!(spaces.metadata_bytes(), ALL as usize * 2064);

        assert_eq!(major_keeping(&mut spaces, 0, |_| ()), 1);
        assert_eq!(spaces.pool().committed_blocks(), 0);
        let bare = vec![(block_state::BARE, 0); RUN_BLOCKS as usize];
        assert_eq!(states(&spaces, 0..RUN_BLOCKS), bare);
        assert_eq!(states(&spaces, RUN_BLOCKS..ALL), gone[..9]);
        let metadata = RUN_BLOCKS as usize * 16 + 9 * 2064;
        assert_eq!(spaces.metadata_bytes(), metadata);
        assert_eq!(major_keeping(&mut spaces, 0, |_| ()), 0, "nothing is left");
        assert_eq!(spaces.metadata_bytes(), metadata);

        // Every one is taken again before the frontier moves, its memory
        // counted, and in a check build poisoned where the object is not.
        for k in 1..=ALL {
            let p = spaces.alloc_slow(&BumpBuffer::default(), &l, SMALL_MAX);
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            assert_eq!(spaces.regions().slot(at(p)).load(), GC_POISON);
            for _ in 1..4 {
                spaces.alloc_slow(&BumpBuffer::default(), &l, SMALL_MAX);
            }
            let block = block_of(&spaces, p);
            assert!(!block_state::is_gone(spaces.regions().entry(block).state()));
            assert_eq!(spaces.pool().claimed_blocks(), ALL);
            assert_eq!(spaces.pool().committed_blocks(), k);
        }
        assert_eq!(spaces.metadata_bytes(), ALL as usize * 2064);
    }

    /// Blocks that hold memory are taken before those that gave it back,
    /// wherever the two lie on the free list, by an allocation and by a
    /// large object's search; and a run of blocks can take both kinds.
    #[test]
    fn a_decommitted_block_is_taken_last() {
        let (mut spaces, l) = filled(Box::new(VecBacked), 12);
        major_keeping(&mut spaces, 0, |_| ());
        major_keeping(&mut spaces, 4, |_| ());
        // Six used and freed again are at the free list's end, behind the
        // eight that gave their memory back; two of them had.
        fill_blocks(&spaces, &l, 6);
        assert_eq!(spaces.pool().committed_blocks(), 6);
        spaces.retire(&BumpBuffer::default(), &l);
        major_keeping(&mut spaces, 0, |_| ());
        assert_eq!(spaces.pool().committed_blocks(), 6, "found empty once");
        for _ in 0..6 {
            let block = spaces.take_empty(space_id::SOS, block_state::FULL);
            assert!(block.get() < 4 || spaces.pool().committed_blocks() == 6);
        }
        assert_eq!(spaces.pool().committed_blocks(), 6, "none that had gone");
        // A run of three, all gone; then one block, gone too.
        let first = spaces.take_blocks(3, space_id::SOS, block_state::FULL);
        assert_eq!(spaces.pool().committed_blocks(), 9);
        let entry = |b: u32| spaces.regions().entry(BlockIndex::new(b));
        for b in first.get()..first.get() + 3 {
            assert_eq!(entry(b).space(), space_id::SOS);
        }
        spaces.take_blocks(1, space_id::SOS, block_state::FULL);
        assert_eq!(spaces.pool().committed_blocks(), 10);
        spaces.take_blocks(2, space_id::SOS, block_state::FULL);
        let pool = spaces.pool();
        assert_eq!((pool.committed_blocks(), pool.claimed_blocks()), (12, 12));
        assert_eq!((pool.pop_free(), pool.pop_gone()), (None, None));
    }

    /// An allocation before the slices have run takes a block the last major
    /// emptied, which its scan finds, before one that gave its memory back.
    #[test]
    fn a_block_the_scan_finds_empty_is_taken_before_a_decommitted_one() {
        let (mut spaces, l) = filled(Box::new(VecBacked), 6);
        major_keeping(&mut spaces, 0, |_| ());
        major_keeping(&mut spaces, 2, |_| ());
        fill_blocks(&spaces, &l, 2);
        spaces.retire(&BumpBuffer::default(), &l);
        spaces.begin_major(&[]);
        spaces.end_major();
        for committed in [2, 2, 3] {
            spaces.take_empty(space_id::SOS, block_state::FULL);
            assert_eq!(spaces.pool().committed_blocks(), committed);
        }
    }

    /// Inside a run that keeps an object, blocks go in stretches of
    /// neighbours, 16 a slice, data alone; and an object's block stays.
    #[test]
    fn a_run_with_survivors_gives_back_the_blocks_between() {
        let (mut spaces, _) = filled(Box::new(VecBacked), RUN_BLOCKS);
        let base = spaces.regions().data_base().get();
        let mark = |spaces: &Spaces| {
            for b in (0..RUN_BLOCKS as usize).step_by(2) {
                spaces.mark_object(Address::new(base + b * BLOCK), (SMALL_MAX / GRANULE) as u32);
            }
        };
        assert_eq!(major_keeping(&mut spaces, 0, mark), 0);
        let slices = (RUN_BLOCKS / 2).div_ceil(DECOMMITS);
        assert_eq!(major_keeping(&mut spaces, 0, mark), slices);
        assert_eq!(spaces.pool().committed_blocks(), RUN_BLOCKS / 2);
        for (b, (state, word)) in states(&spaces, 0..RUN_BLOCKS).into_iter().enumerate() {
            let gone = state == block_state::DECOMMITTED;
            assert_eq!(
                (gone, word),
                if b % 2 == 0 { (false, 8) } else { (true, 0) }
            );
        }
        assert_eq!(spaces.metadata_bytes(), RUN_BLOCKS as usize * 2064);
    }

    /// The sweep an idle collection runs to its end gives back every block
    /// it found empty, once, but those to be kept (5e.6, #1057), whatever
    /// the wait since a return that went too soon; and it counts for no such
    /// return itself.
    #[test]
    fn a_sweep_run_to_its_end_gives_back_what_one_major_found_empty() {
        const ALL: u32 = RUN_BLOCKS + 9;
        let (mut spaces, l) = filled(Box::new(VecBacked), ALL);
        let mut idle = |keep: usize| {
            spaces.retire(&BumpBuffer::default(), &l);
            spaces.begin_major(&[]);
            spaces.end_major();
            spaces.sweep_now(keep * BLOCK);
            assert!(!spaces.sweep_slice(0), "nothing is left for a poll");
            let left = spaces.pool().committed_blocks();
            fill_blocks(&spaces, &l, ALL as usize);
            left
        };
        assert_eq!([idle(5), idle(0), idle(ALL as usize)], [5, 0, ALL]);

        // The blocks a paced return gave back, wanted again at once, twice:
        // the second waits two majors more than the first, for which the
        // idle ones, wanted again at once too, do not count, and the next
        // would wait four.
        let majors = [(); 2].map(|()| {
            spaces.retire(&BumpBuffer::default(), &l);
            let majors = (1..).find(|_| major_keeping(&mut spaces, 0, |_| ()) > 0);
            fill_blocks(&spaces, &l, ALL as usize);
            majors
        });
        assert_eq!(majors, [Some(2), Some(3)]);
        spaces.retire(&BumpBuffer::default(), &l);
        spaces.begin_major(&[]);
        spaces.end_major();
        spaces.sweep_now(0);
        assert_eq!(spaces.pool().committed_blocks(), 0);
    }

    /// What a program takes again of an idle collection's return is no sign
    /// that the paced one before it went too soon (5e.6, #1057): the next
    /// paced one waits for no more majors.
    #[test]
    fn an_idle_return_is_not_held_against_the_paced_one_before() {
        const ALL: u32 = RUN_BLOCKS + 9;
        let (mut spaces, l) = filled(Box::new(VecBacked), ALL);
        let paced = |spaces: &mut Spaces, keep| {
            spaces.retire(&BumpBuffer::default(), &l);
            (1..).find(|_| major_keeping(spaces, keep, |_| ()) > 0)
        };
        assert_eq!(paced(&mut spaces, 5), Some(2));
        spaces.begin_major(&[]);
        spaces.end_major();
        spaces.sweep_now(0);
        assert_eq!(spaces.pool().committed_blocks(), 0);
        // What the paced return left would have held these.
        fill_blocks(&spaces, &l, 5);
        assert_eq!(paced(&mut spaces, 0), Some(2));
    }

    /// A program that wants its peak again before the second major gives
    /// nothing back.
    #[test]
    fn a_heap_that_refills_each_cycle_decommits_nothing() {
        let (mut spaces, l) = filled(Box::new(VecBacked), 12);
        for _ in 0..4 {
            assert_eq!(major_keeping(&mut spaces, 0, |_| ()), 0);
            fill_blocks(&spaces, &l, 12);
            spaces.retire(&BumpBuffer::default(), &l);
        }
        assert_eq!(
            (spaces.bytes_decommitted(), spaces.pool().claimed_blocks()),
            (0, 12)
        );
    }

    /// What went and was wanted again within 8 majors went too soon: the next
    /// return waits 2 majors more, then 4, to 64, and the count starts again
    /// once one has stood.
    #[test]
    fn returns_wait_longer_each_time_they_went_too_soon() {
        let mut returns = Returns::default();
        // The majors until blocks may go again, after some went and the
        // `after`th major since found them taken again.
        let waits = |returns: &mut Returns, after: u32| {
            returns.went();
            for major in 1..after {
                assert!(returns.major(false), "major {major} of {after}");
            }
            (0..).find(|&major| returns.major(major == 0)).unwrap()
        };
        assert!(returns.major(false) && returns.major(true), "none went");
        let taken: Vec<u32> = (0..8).map(|_| waits(&mut returns, 1)).collect();
        assert_eq!(taken, [2, 4, 8, 16, 32, 64, 64, 64]);
        assert_eq!(waits(&mut returns, TOO_SOON), 64, "too soon still");
        assert_eq!(waits(&mut returns, TOO_SOON + 1), 0, "it had stood");
        assert_eq!(waits(&mut returns, 3), 2);
    }

    /// A heap that wants its blocks in every other cycle gives them back at
    /// the first, at the major after two more, and so on: not at each.
    #[test]
    fn a_heap_that_swings_gives_back_less_and_less_often() {
        let (mut spaces, l) = filled(Box::new(VecBacked), 12);
        let mut went = Vec::new();
        // Miri stops after the second return, the first that waited.
        for major in 0..if cfg!(miri) { 7 } else { 20 } {
            if major_keeping(&mut spaces, 2, |_| ()) != 0 {
                went.push(major);
            }
            // Twelve blocks in one cycle, two in the next.
            fill_blocks(&spaces, &l, if major % 2 == 1 { 12 } else { 2 });
            spaces.retire(&BumpBuffer::default(), &l);
        }
        assert_eq!(went, [1, 5, 11][..if cfg!(miri) { 2 } else { 3 }]);
        assert_eq!(spaces.pool().claimed_blocks(), 12);
    }

    /// Only a decommitted block taken makes a return one that went too soon,
    /// and only the next: not a free block that holds memory, taken as each
    /// cycle takes some, nor a retake that a wait has answered for.
    #[test]
    fn a_return_that_stands_makes_the_next_wait_for_nothing() {
        let (mut spaces, l) = filled(Box::new(VecBacked), 12);
        // The blocks each cycle fills, those its major keeps, and those it
        // gives back: ten at once, wanted again by the next cycle; six after
        // the wait; and four at the next major, where the cycle took two of
        // the six that were left.
        for (fills, keep, gives) in [
            (0, 2, 0),
            (0, 2, 10),
            (12, 2, 0),
            (0, 2, 0),
            (0, 6, 6),
            (2, 2, 4),
        ] {
            fill_blocks(&spaces, &l, fills);
            spaces.retire(&BumpBuffer::default(), &l);
            let before = spaces.bytes_decommitted();
            major_keeping(&mut spaces, keep, |_| ());
            let gave = (spaces.bytes_decommitted() - before) / BLOCK as u64;
            assert_eq!(gave, gives, "{fills} filled, {keep} kept");
        }
    }

    /// A major that comes before the slices are through finishes the sweep in
    /// its pause, and leaves the decommit.
    #[test]
    fn an_early_major_decommits_nothing_in_its_pause() {
        let (mut spaces, _) = filled(Box::new(VecBacked), 12);
        for _ in 0..4 {
            spaces.begin_major(&[]);
            spaces.end_major();
        }
        assert_eq!(spaces.bytes_decommitted(), 0);
        assert_eq!(major_keeping(&mut spaces, 0, |_| ()), 1);
        assert_eq!(spaces.pool().committed_blocks(), 0);
    }

    #[test]
    #[should_panic(expected = "a decommit in a major's pause")]
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn a_check_build_refuses_a_decommit_in_the_pause() {
        let (mut spaces, _) = filled(Box::new(VecBacked), 2);
        for _ in 0..2 {
            spaces.begin_major(&[]);
        }
        while spaces.sweep_slice(0) {}
    }

    /// Over a mapping, the pages leave the process, data and metadata.
    #[test]
    #[cfg(all(unix, not(miri)))]
    fn a_decommitted_run_s_pages_are_out_of_memory() {
        let (mut spaces, _) = filled(Box::new(crate::vm::Mmap), RUN_BLOCKS);
        let in_memory = |spaces: &Spaces| {
            let metadata = 0..RUN_BLOCKS as usize * GRANULES_PER_BLOCK;
            [spaces.regions().run_range(0), metadata]
                .map(|range| crate::reservation::resident(spaces.regions().reservation(), range))
        };
        // A sweep that clears the metadata writes it.
        for b in 0..RUN_BLOCKS {
            spaces.regions().block_meta(BlockIndex::new(b))[0].store(0);
        }
        major_keeping(&mut spaces, 0, |_| ());
        let [data, metadata] = in_memory(&spaces);
        assert!(
            data >= RUN_BLOCKS as usize && metadata != 0,
            "{data} {metadata}"
        );
        major_keeping(&mut spaces, 0, |_| ());
        assert_eq!(in_memory(&spaces), [0, 0]);
        // Nor does a check build's sweep bring them back.
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        assert_eq!((spaces.poison_free(), in_memory(&spaces)), (0, [0, 0]));
    }

    /// The system's refusal leaves the block as it was, and the heap going.
    #[test]
    fn a_refused_decommit_leaves_the_block_committed() {
        #[derive(Debug)]
        struct Refuses;
        // SAFETY: `VecBacked`'s, but that a decommit changes nothing and
        // says so.
        unsafe impl VirtualMemory for Refuses {
            fn page_size(&self) -> usize {
                VecBacked.page_size()
            }
            fn reserve(&self, size: usize) -> std::io::Result<NonNull<u8>> {
                VecBacked.reserve(size)
            }
            unsafe fn decommit(&self, _: NonNull<u8>, _: usize) -> std::io::Result<()> {
                Err(std::io::ErrorKind::OutOfMemory.into())
            }
            unsafe fn release(&self, base: NonNull<u8>, size: usize) {
                // SAFETY: the caller's contract, for `VecBacked`'s region.
                unsafe { VecBacked.release(base, size) }
            }
            fn lazy(&self) -> bool {
                false
            }
        }
        let (mut spaces, _) = filled(Box::new(Refuses), 12);
        for _ in 0..3 {
            assert_eq!(major_keeping(&mut spaces, 0, |_| ()), 0);
        }
        assert_eq!(
            (spaces.bytes_decommitted(), spaces.pool().committed_blocks()),
            (0, 12)
        );
        assert_eq!(states(&spaces, 0..12), [(block_state::FREE, 8); 12]);
    }

    /// A protected run is decommitted all the same, and protected again: the
    /// mapping macOS puts in its place allows every access.
    #[test]
    #[cfg(all(unix, not(miri), any(debug_assertions, feature = "gc-check")))]
    fn a_protected_run_is_decommitted_and_protected_again() {
        #[derive(Debug, Default)]
        struct Logs(std::sync::Arc<std::sync::Mutex<Vec<&'static str>>>);
        impl Logs {
            fn log(&self, call: &'static str) {
                self.0.lock().unwrap().push(call);
            }
        }
        // SAFETY: `Mmap`'s, each call logged.
        unsafe impl VirtualMemory for Logs {
            fn page_size(&self) -> usize {
                crate::vm::Mmap.page_size()
            }
            fn reserve(&self, size: usize) -> std::io::Result<NonNull<u8>> {
                crate::vm::Mmap.reserve(size)
            }
            unsafe fn decommit(&self, first: NonNull<u8>, len: usize) -> std::io::Result<()> {
                self.log("decommit");
                // SAFETY: the caller's contract.
                unsafe { crate::vm::Mmap.decommit(first, len) }
            }
            unsafe fn release(&self, base: NonNull<u8>, size: usize) {
                // SAFETY: the caller's contract.
                unsafe { crate::vm::Mmap.release(base, size) }
            }
            unsafe fn protect(
                &self,
                first: NonNull<u8>,
                len: usize,
                access: bool,
            ) -> std::io::Result<()> {
                self.log(if access { "open" } else { "close" });
                // SAFETY: the caller's contract.
                unsafe { crate::vm::Mmap.protect(first, len, access) }
            }
            fn lazy(&self) -> bool {
                true
            }
        }
        let logs = Logs::default();
        let calls = std::sync::Arc::clone(&logs.0);
        let (mut spaces, l) = filled(Box::new(logs), RUN_BLOCKS);
        spaces.set_protect_free_runs(true);
        major_keeping(&mut spaces, 0, |_| ());
        assert_eq!(std::mem::take(&mut *calls.lock().unwrap()), ["close"]);
        major_keeping(&mut spaces, 0, |_| ());
        // The data, and the metadata.
        let went = ["open", "decommit", "decommit", "close"];
        assert_eq!(std::mem::take(&mut *calls.lock().unwrap()), went);
        fill_blocks(&spaces, &l, 1);
        assert_eq!(*calls.lock().unwrap(), ["open"]);
    }

    #[test]
    fn a_block_is_stamped_swept_at_its_end_and_not_when_retired_partly_swept() {
        for to_the_end in [false, true] {
            let mut spaces = spaces();
            let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
            let pairs: Vec<_> = (0..8).map(|_| spaces.alloc_small(&buf, &l, 16)).collect();
            let block = block_of(&spaces, pairs[0]);
            spaces.retire(&buf, &l);
            spaces.flip();
            for k in [1, 3, 5] {
                spaces.mark_object(at(pairs[k]), 1);
            }
            // Holes 0..1, 2..3, 4..5 and 6..2048: the first refill takes 0..1.
            spaces.alloc_small(&buf, &l, 16);
            assert_eq!(l.block(), Some(block));
            let entry = spaces.regions().entry(block);
            if to_the_end {
                for _ in 0..3 {
                    spaces.alloc_small(&buf, &l, 16);
                }
                assert_eq!(entry.swept_epoch(), spaces.major(), "stamped at its end");
            } else {
                spaces.retire(&buf, &l);
                assert_eq!((buf.ap(), buf.limit(), l.block()), (0, 0, None));
                assert_eq!(entry.state(), block_state::FULL);
                assert_eq!(entry.swept_epoch(), 0, "partly swept: unstamped");
            }
        }
    }

    #[test]
    fn an_overflow_only_program_reuses_its_blocks_across_flips() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        for _ in 0..4 {
            fill_blocks(&spaces, &l, 3);
            spaces.retire(&buf, &l);
            spaces.flip();
        }
        assert_eq!(spaces.pool().committed_blocks(), 3);
    }

    #[test]
    fn classify_rest_then_allocation_classifies_each_block_once() {
        let mut spaces = spaces();
        let l = LocalAllocator::default();
        let objects = fill_blocks(&spaces, &l, 4);
        let buf = BumpBuffer::default();
        spaces.retire(&buf, &l);
        spaces.flip();
        spaces.mark_object(at(objects[4]), 512);
        spaces.classify_rest();
        assert_eq!(spaces.pool().next_unclassified(), None);
        let entry = |k| spaces.regions().entry(BlockIndex::new(k));
        let majors = || (0..4).map(|k| entry(k).empty_majors()).collect::<Vec<_>>();
        assert_eq!(majors(), [1, 0, 1, 1]);
        // Allocation takes from the lists the drain filled: block 1's
        // holes, then the free blocks 0 and 2, leaving 3 on the free list.
        let mut blocks = Vec::new();
        for _ in 0..1536 / 16 + 128 + 1 {
            let block = block_of(&spaces, spaces.alloc_small(&buf, &l, 256));
            if blocks.last() != Some(&block) {
                blocks.push(block);
            }
        }
        assert_eq!(
            blocks,
            [BlockIndex::new(1), BlockIndex::new(0), BlockIndex::new(2)]
        );
        // Taken blocks are reset; the one left free was counted once, as
        // a second classification would have counted it again.
        assert_eq!(majors(), [0, 0, 0, 1]);
        assert_eq!(spaces.pool().next_unclassified(), None);
    }

    #[test]
    fn a_flip_empties_the_recyclable_list_for_the_scan_to_refill() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let objects = fill_blocks(&spaces, &l, 2);
        spaces.retire(&buf, &l);
        spaces.flip();
        spaces.mark_object(at(objects[4]), 512);
        spaces.classify_rest();
        assert_eq!(
            spaces.regions().entry(BlockIndex::new(1)).state(),
            block_state::RECYCLABLE
        );
        // Nothing survives the next major: block 1 is empty, and the list
        // that held it is gone, so the first refill takes block 0, the free
        // list's head, and block 1 follows it there.
        spaces.flip();
        let first = block_of(&spaces, spaces.alloc_small(&buf, &l, 16));
        assert_eq!(first, BlockIndex::new(0));
        let entry = spaces.regions().entry(BlockIndex::new(1));
        assert_eq!(
            (entry.space(), entry.state()),
            (space_id::NONE, block_state::FREE)
        );
    }

    #[test]
    fn allocation_after_a_flip_goes_to_the_same_offsets() {
        let run = || {
            let mut spaces = spaces();
            let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
            let size = |k: usize| 16 * (k % 16 + 1);
            let first: Vec<_> = (0..600)
                .map(|k| spaces.alloc_small(&buf, &l, size(k)))
                .collect();
            spaces.retire(&buf, &l);
            spaces.flip();
            for (k, &p) in first.iter().enumerate().filter(|(k, _)| k % 3 == 0) {
                spaces.mark_object(at(p), (size(k) / 16) as u32);
            }
            (0..600)
                .map(|k| offset(&spaces, spaces.alloc_small(&buf, &l, size(7 * k))))
                .collect::<Vec<_>>()
        };
        let (a, b) = (run(), run());
        assert_eq!(a, b);
        assert!(
            a.iter().any(|&o| o < BLOCK),
            "the survivors' block was reused"
        );
    }

    #[test]
    fn a_block_taken_off_the_free_list_before_the_scan_is_never_classified() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        fill_blocks(&spaces, &l, 3);
        spaces.retire(&buf, &l);
        spaces.flip();
        spaces.classify_rest();
        // All three are free, and stay on the free list across the flip.
        spaces.flip();
        // The overflow allocator takes block 0 off the free list ahead of
        // the scan; the small allocator's scan must pass it by.
        let over = block_of(&spaces, spaces.alloc_slow(&buf, &l, 512));
        assert_eq!(over, BlockIndex::new(0));
        let small = block_of(&spaces, spaces.alloc_small(&buf, &l, 16));
        assert_eq!(
            small,
            BlockIndex::new(1),
            "never the overflow allocator's block"
        );
        let entry = |k| spaces.regions().entry(BlockIndex::new(k));
        assert_eq!(entry(0).state(), block_state::SOS_ACTIVE);
        assert_eq!(
            entry(2).empty_majors(),
            2,
            "free across the flip, a major more empty"
        );
        assert_eq!(spaces.pool().committed_blocks(), 3);
    }

    // --- The non-moving and immortal spaces (5c.1, #1055). ---

    fn space_of(spaces: &Spaces, p: NonNull<u8>) -> (u8, u8) {
        let entry = spaces.regions().entry(block_of(spaces, p));
        (entry.space(), entry.state())
    }

    #[test]
    fn an_old_object_goes_to_a_block_of_the_non_moving_space_and_a_small_one_never() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let small = spaces.alloc_small(&buf, &l, 16);
        let old = spaces.alloc_old(&l, 32);
        let old_next = spaces.alloc_old(&l, 16);
        let small_next = spaces.alloc_small(&buf, &l, 16);
        assert_eq!(
            space_of(&spaces, small),
            (space_id::SOS, block_state::SOS_ACTIVE)
        );
        assert_eq!(
            space_of(&spaces, old),
            (space_id::NMS, block_state::NMS_ACTIVE)
        );
        assert_ne!(block_of(&spaces, small), block_of(&spaces, old));
        // Each bumps its own buffer.
        assert_eq!(offset(&spaces, old_next), offset(&spaces, old) + 32);
        assert_eq!(offset(&spaces, small_next), offset(&spaces, small) + 16);
        assert_eq!(l.old_block(), Some(block_of(&spaces, old)));
        assert_eq!(l.refilled(), 2 * BLOCK);
        // Over 256 B: the old allocator's overflow block, a third.
        let big = spaces.alloc_old(&l, 512);
        assert_eq!(
            space_of(&spaces, big),
            (space_id::NMS, block_state::NMS_ACTIVE)
        );
        assert_eq!(l.old_overflow_block(), Some(block_of(&spaces, big)));
        assert_eq!(spaces.pool().committed_blocks(), 3);
    }

    #[test]
    fn a_retire_retires_the_old_allocator_too() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let old = spaces.alloc_old(&l, 16);
        let big = spaces.alloc_old(&l, 512);
        spaces.retire(&buf, &l);
        assert_eq!((l.old_buf.ap(), l.old_buf.limit()), (0, 0));
        assert_eq!((l.old_block(), l.old_overflow_block()), (None, None));
        for p in [old, big] {
            assert_eq!(space_of(&spaces, p), (space_id::NMS, block_state::FULL));
        }
    }

    #[test]
    fn a_recyclable_old_block_is_reused_by_old_objects_only_and_an_empty_one_by_either() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        // Two old blocks: the first keeps one granule, the second nothing.
        let old: Vec<_> = (0..2 * GRANULES_PER_BLOCK)
            .map(|_| spaces.alloc_old(&l, 16))
            .collect();
        let (kept, dead) = (block_of(&spaces, old[0]), block_of(&spaces, old[2048]));
        spaces.begin_major(&[(&buf, &l)]);
        spaces.mark_object(at(old[0]), 1);
        spaces.classify_rest();
        assert_eq!(
            (
                spaces.regions().entry(kept).space(),
                spaces.regions().entry(kept).state()
            ),
            (space_id::NMS, block_state::RECYCLABLE)
        );
        assert_eq!(spaces.regions().entry(dead).space(), space_id::NONE);
        // A small object takes the empty block off the free list, never the
        // recyclable old one ...
        let small = spaces.alloc_small(&buf, &l, 16);
        assert_eq!(block_of(&spaces, small), dead);
        assert_eq!(
            space_of(&spaces, small),
            (space_id::SOS, block_state::SOS_ACTIVE)
        );
        // ... which an old one takes, from its first hole, past the survivor.
        let next = spaces.alloc_old(&l, 16);
        assert_eq!(block_of(&spaces, next), kept);
        assert_eq!(offset(&spaces, next), offset(&spaces, old[0]) + 16);
        assert_eq!(spaces.pool().committed_blocks(), 2);
    }

    #[test]
    fn a_hole_of_a_descriptors_block_is_only_ever_a_descriptors() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        // A block of each class, the first granule of each kept.
        let old: Vec<_> = (0..GRANULES_PER_BLOCK)
            .map(|_| spaces.alloc_old(&l, 16))
            .collect();
        let code: Vec<_> = (0..GRANULES_PER_BLOCK)
            .map(|_| spaces.alloc_code(&l, 16))
            .collect();
        let big = spaces.alloc_code(&l, 512);
        assert_eq!(
            space_of(&spaces, code[0]),
            (space_id::CODE, block_state::NMS_ACTIVE)
        );
        assert_eq!(l.code_block(), Some(block_of(&spaces, code[0])));
        assert_eq!(l.code_overflow_block(), Some(block_of(&spaces, big)));
        spaces.begin_major(&[(&buf, &l)]);
        assert_eq!((l.code_buf.ap(), l.code_buf.limit()), (0, 0));
        assert_eq!((l.code_block(), l.code_overflow_block()), (None, None));
        for p in [old[0], code[0]] {
            spaces.mark_object(at(p), 1);
        }
        spaces.classify_rest();
        assert_eq!(
            space_of(&spaces, code[0]),
            (space_id::CODE, block_state::RECYCLABLE)
        );
        // Each class refills from its own block, past the survivor; the
        // overflow block, empty, is on the one free list.
        let (next_old, next_code) = (spaces.alloc_old(&l, 16), spaces.alloc_code(&l, 16));
        assert_eq!(offset(&spaces, next_old), offset(&spaces, old[0]) + 16);
        assert_eq!(offset(&spaces, next_code), offset(&spaces, code[0]) + 16);
        assert_eq!(space_of(&spaces, big).0, space_id::NONE);
        // With its own holes used up, a class takes an empty block, not the
        // other's hole.
        for _ in 0..GRANULES_PER_BLOCK - 2 {
            spaces.alloc_old(&l, 16);
        }
        let past = spaces.alloc_old(&l, 16);
        assert_eq!(block_of(&spaces, past), block_of(&spaces, big));
        assert_eq!(space_of(&spaces, past).0, space_id::NMS);
    }

    #[test]
    fn the_scan_files_a_recyclable_block_of_the_other_space_on_the_way() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        // Block 0 small, block 1 old, each keeping one granule.
        let small: Vec<_> = (0..GRANULES_PER_BLOCK)
            .map(|_| spaces.alloc_small(&buf, &l, 16))
            .collect();
        let old = spaces.alloc_old(&l, 16);
        spaces.begin_major(&[(&buf, &l)]);
        spaces.mark_object(at(small[0]), 1);
        spaces.mark_object(at(old), 1);
        // An old object's slow path scans: block 0 is the small space's
        // recyclable, filed on its list; block 1 is taken.
        let next = spaces.alloc_old(&l, 16);
        assert_eq!(block_of(&spaces, next), block_of(&spaces, old));
        assert_eq!(
            spaces.pool().pop_recyclable(space_id::SOS),
            Some(BlockIndex::new(0))
        );
        assert_eq!(spaces.pool().pop_recyclable(space_id::NMS), None);
    }

    #[test]
    fn an_old_block_is_caught_up_as_a_small_one_is_and_an_immortal_one_never() {
        let mut spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let old = block_of(&spaces, spaces.alloc_old(&l, 16));
        let immortal = block_of(&spaces, spaces.alloc_immortal(16));
        spaces.retire(&buf, &l);
        spaces.flip();
        spaces.flip();
        spaces.flip();
        let regions = spaces.regions();
        let (major, live) = (spaces.major(), spaces.epoch().get());
        let dead = (1..=3).find(|&e| e != live).unwrap();
        let bytes = [live | END, dead | END, HASHED];
        for block in [old, immortal] {
            for (meta, &b) in regions.block_meta(block).iter().zip(&bytes) {
                meta.store(b);
            }
            regions.entry(block).set_swept_epoch(major.wrapping_sub(2));
        }
        spaces.catch_up_sweep();
        let read = |block| -> Vec<u8> {
            regions.block_meta(block)[..bytes.len()]
                .iter()
                .map(MetaByte::load)
                .collect()
        };
        assert_eq!(read(old), [live | END, END, HASHED]);
        assert_eq!(regions.entry(old).swept_epoch(), major);
        assert_eq!(read(immortal), bytes, "an immortal block is never swept");
    }

    #[test]
    fn immortal_objects_are_appended_with_their_end_and_a_full_block_is_left_for_good() {
        let mut spaces = spaces();
        let a = spaces.alloc_immortal(16);
        let b = spaces.alloc_immortal(48);
        assert_eq!(offset(&spaces, b), offset(&spaces, a) + 16);
        let block = block_of(&spaces, a);
        let entry = spaces.regions().entry(block);
        assert_eq!(
            (entry.space(), entry.state()),
            (space_id::IMMORTAL, block_state::IMMORTAL)
        );
        assert_eq!(entry.live_granules(), 4);
        // `END` on each object's last granule, and no epoch.
        let meta = |spaces: &Spaces, k: usize| {
            spaces
                .regions()
                .meta(Address::new(at(a).get() + 16 * k))
                .load()
        };
        assert_eq!([0, 1, 2, 3].map(|k| meta(&spaces, k)), [END, 0, 0, END]);
        // A request that does not fit takes a new block; the tail stays.
        let big = spaces.alloc_immortal(SMALL_MAX);
        let _ = spaces.alloc_immortal(SMALL_MAX);
        let _ = spaces.alloc_immortal(SMALL_MAX);
        let last = spaces.alloc_immortal(SMALL_MAX);
        assert_eq!(block_of(&spaces, big), block);
        assert_ne!(block_of(&spaces, last), block);
        assert_eq!(spaces.immortal_bytes(), 2 * BLOCK);
        // No major classifies, catches up or frees either block.
        for _ in 0..4 {
            spaces.begin_major(&[]);
            spaces.classify_rest();
        }
        for p in [a, last] {
            assert_eq!(
                space_of(&spaces, p),
                (space_id::IMMORTAL, block_state::IMMORTAL)
            );
        }
        assert_eq!(meta(&spaces, 3), END);
        assert_eq!(spaces.pool().pop_free(), None);
        assert_eq!(spaces.pool().pop_recyclable(space_id::SOS), None);
    }

    #[test]
    #[should_panic(expected = "over 8 KiB")]
    fn an_old_object_over_8_kib_is_refused() {
        let spaces = spaces();
        spaces.alloc_old(&LocalAllocator::default(), SMALL_MAX + GRANULE);
    }
}
