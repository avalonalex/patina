//! The carve of a heap's reservation, its block table and its block pool
//! (5a.5, #1053; `PRD/GC_PRD.md` §7, `PRD/study/gc/design/DESIGN.md`
//! Appendix H.3).
//!
//! **The carve.** A reservation of `n` blocks is laid out as
//!
//! ```text
//! [ metadata: n × 2048 B ][ block table: n × 16 B ][ pad ][ data: n × 32 KiB ]
//! ^ base                                                  ^ data_base, 32 KiB-aligned
//! ```
//!
//! with `n` the most that fit. The metadata byte of the granule at `a` is at
//! `meta_bias + (a >> 4)`, `meta_bias` being `meta_base − (data_base >> 4)`
//! (§7: one shift, one load). A reservation is aligned only to its page,
//! so the carve aligns the data itself: a 128-block decommit run (5e) is
//! then whole pages of data and of metadata on any page up to 32 KiB,
//! counted from `data_base`, with no 4 MiB alignment that neither memory
//! promises (decision D4 on #1053).
//!
//! **The block table** holds a 16 B [`BlockEntry`] a block, whose all-zero
//! value is a free block of no space, so the table needs no initialising
//! pass, and its pages are touched only as blocks are.
//!
//! **The pool** hands blocks out: the free list first, then fresh blocks
//! from the frontier, the committed prefix of the data. It keeps the
//! small-object space's recyclable list beside the free list, and the
//! cycle's scan: a cursor over the blocks claimed before the last flip,
//! which each block passes once a cycle to be classified. The lists are
//! FIFO over the entries' `next`, so blocks go out in the order they came
//! in, and two runs of one program use the same blocks.

use crate::cells::{Guarded, U8, U16, U32};
use crate::layout::GRANULE;
use crate::meta::MetaByte;
use crate::reservation::Reservation;
use crate::slot::HeapSlot;
use crate::word::Address;
use std::num::NonZeroUsize;
use std::ptr::NonNull;

/// A block's size: 32 KiB (§7).
pub const BLOCK: usize = 32 * 1024;
/// The granules of a block, and so its metadata bytes: 2048.
pub const GRANULES_PER_BLOCK: usize = BLOCK / GRANULE;
/// The largest object bump allocation takes into a hole; larger ones go to
/// the overflow allocator (§7, §8 step 2).
pub const MEDIUM_MAX: usize = 256;
/// The largest object of the small-object space; larger ones are the
/// large-object space's (#1056).
pub const SMALL_MAX: usize = 8 * 1024;
/// The free granules at which a swept block is recyclable: 512, a quarter
/// of the block (DESIGN H.3).
pub const RECYCLABLE_MIN_FREE: u16 = 512;
/// A block table entry's size.
pub const BLOCK_ENTRY: usize = 16;
/// What a block costs outside its data: its metadata bytes and its entry.
pub const METADATA_PER_BLOCK: usize = GRANULES_PER_BLOCK + BLOCK_ENTRY;
/// The blocks of a run, 4 MiB of data counted from `data_base`: what 5e
/// decommits whole, and what the check builds protect whole once every
/// block of it is free (5b.1, #1054).
pub const RUN_BLOCKS: u32 = 128;

const _: () = {
    assert!(GRANULES_PER_BLOCK == 2048);
    assert!(size_of::<BlockEntry>() == BLOCK_ENTRY);
    assert!(align_of::<BlockEntry>() <= BLOCK_ENTRY);
    assert!(SMALL_MAX < BLOCK);
};

/// Where the parts of a reservation of `blocks` blocks start, in bytes from
/// its base; the metadata starts at 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Carve {
    /// The block table's first byte.
    pub table_off: usize,
    /// The data's first byte, aligned to [`BLOCK`] as an address.
    pub data_off: usize,
    /// The number of blocks.
    pub blocks: u32,
}

/// The bytes a carve of `blocks` blocks needs from a reservation based at
/// `base`: the metadata and the table, padded so the data starts on a
/// block, then the data.
pub const fn carve_bytes(base: usize, blocks: u32) -> usize {
    let n = blocks as usize;
    let data = (base + n * METADATA_PER_BLOCK).next_multiple_of(BLOCK);
    data - base + n * BLOCK
}

/// The carve of a reservation based at `base` of `size` bytes: the most
/// blocks whose [`carve_bytes`] fit in `size`, or `None` where not one does.
pub const fn carve(base: usize, size: usize) -> Option<Carve> {
    // Each block costs at least `BLOCK + METADATA_PER_BLOCK`, so this is an
    // upper bound, at most a block or two above the answer.
    let most = size / (BLOCK + METADATA_PER_BLOCK);
    // One below `u32::MAX`, so that a carve of the most blocks is still
    // maximal, and `blocks + 1` counts (a reservation that large, over
    // 136 TiB, is not made: the heap's is at most 16 GiB).
    let mut n = if most >= u32::MAX as usize {
        u32::MAX - 1
    } else {
        most as u32
    };
    while n > 0 && carve_bytes(base, n) > size {
        n -= 1;
    }
    if n == 0 {
        return None;
    }
    let table_off = n as usize * GRANULES_PER_BLOCK;
    let data = (base + n as usize * METADATA_PER_BLOCK).next_multiple_of(BLOCK);
    Some(Carve {
        table_off,
        data_off: data - base,
        blocks: n,
    })
}

/// A block, by its index in the data.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockIndex(u32);

impl BlockIndex {
    /// The block at `index`.
    #[inline(always)]
    pub const fn new(index: u32) -> Self {
        Self(index)
    }

    /// Its index in the data.
    #[inline(always)]
    pub const fn get(self) -> u32 {
        self.0
    }
}

/// A block's state ([`BlockEntry::state`]); 0 is free.
pub mod block_state {
    /// No space holds it: on the free list, or past the frontier.
    pub const FREE: u8 = 0;
    /// A mutator allocates into it.
    pub const SOS_ACTIVE: u8 = 1;
    /// Classified with at least
    /// [`RECYCLABLE_MIN_FREE`](super::RECYCLABLE_MIN_FREE) granules free, by
    /// its live count, and filed on the recyclable list, which holds it
    /// until it is taken or the next flip; swept when it is taken.
    pub const RECYCLABLE: u8 = 2;
    /// No more allocation goes to it this cycle: allocated into as far as
    /// a request fits, held by a buffer that was retired, or classified too
    /// full to recycle.
    pub const FULL: u8 = 3;
    /// The first block of a large object's run (#1056).
    pub const LOS_HEAD: u8 = 4;
    /// A later block of a large object's run (#1056).
    pub const LOS_TAIL: u8 = 5;
    /// A non-moving space block (#1055).
    pub const NMS: u8 = 6;
    /// An immortal space block (#1055).
    pub const IMMORTAL: u8 = 7;
}

/// The space a block belongs to ([`BlockEntry::space`]); 0 is none.
pub mod space_id {
    /// No space: a free block.
    pub const NONE: u8 = 0;
    /// The small-object space.
    pub const SOS: u8 = 1;
}

/// A block's flags ([`BlockEntry::flags`]), each set by the stage named.
pub mod block_flags {
    /// Chosen for evacuation this cycle (stage 8).
    pub const EVAC_CANDIDATE: u8 = 1;
    /// Pinned this cycle, so not a candidate (stage 8).
    pub const PINNED_THIS_CYCLE: u8 = 1 << 1;
    /// Holds a key an ephemeron is pending on (5a.7).
    pub const HAS_PENDING_KEYS: u8 = 1 << 2;
    /// Allocated into since the last minor (stage 7).
    pub const YOUNG_ALLOC: u8 = 1 << 3;
    /// Holds an object the marker set aside when its stack was full
    /// (5a.6): rescanned by its start bytes.
    pub const RESCAN: u8 = 1 << 4;
    /// A free block whose run's data is protected `PROT_NONE`, in check
    /// builds that ask for it (5b.1, #1054): every block of the run has it,
    /// and the take of any of them lifts the protection of all.
    pub const PROTECTED: u8 = 1 << 5;
}

/// A block's entry in the block table: DESIGN H.3's fields, ordered to pack
/// in 16 B (decision D3 on #1053). All zero is a free block of no space,
/// with no successor, live count 0 and every stamp 0.
#[repr(C)]
#[derive(Debug)]
pub struct BlockEntry {
    /// The next block on the list this one is on, as its index plus one; 0
    /// for none.
    next: U32,
    pin_count: U16,
    live_granules: U16,
    /// The mutator that holds it, for N mutators (stage 9).
    owner: U16,
    space: U8,
    state: U8,
    flags: U8,
    counted_epoch: U8,
    swept_epoch: U8,
    empty_majors: U8,
}

macro_rules! entry_field {
    ($get:ident, $set:ident, $t:ty, $doc:literal) => {
        #[doc = $doc]
        #[inline(always)]
        pub fn $get(&self) -> $t {
            self.$get.get()
        }

        #[doc = concat!("Set [`Self::", stringify!($get), "`].")]
        #[inline(always)]
        pub fn $set(&self, value: $t) {
            self.$get.set(value);
        }
    };
}

impl BlockEntry {
    entry_field!(
        pin_count,
        set_pin_count,
        u16,
        "Pins on the block's objects (stage 8)."
    );
    entry_field!(
        live_granules,
        set_live_granules,
        u16,
        "The granules marked live under `counted_epoch` (5a.6). The marker zeroes it as it re-stamps a block last counted in an earlier major, but a stamp exactly 256 majors old reads as the current one, so the count may exceed 2048, and a reader clamps it."
    );
    entry_field!(
        owner,
        set_owner,
        u16,
        "The mutator holding the block (stage 9)."
    );
    entry_field!(space, set_space, u8, "The block's [`space_id`].");
    entry_field!(state, set_state, u8, "The block's [`block_state`].");
    entry_field!(flags, set_flags, u8, "The block's [`block_flags`].");
    entry_field!(
        counted_epoch,
        set_counted_epoch,
        u8,
        "The major (mod 256) whose marking `live_granules` counts."
    );
    entry_field!(
        swept_epoch,
        set_swept_epoch,
        u8,
        "The major (mod 256) in which the block was last swept to its end."
    );
    entry_field!(
        empty_majors,
        set_empty_majors,
        u8,
        "Consecutive majors that found the block empty, saturating: 5e's decommit waits for 2."
    );

    /// The next block on the list this one is on.
    #[inline(always)]
    pub fn next(&self) -> Option<BlockIndex> {
        self.next.get().checked_sub(1).map(BlockIndex)
    }

    /// Set [`Self::next`].
    #[inline(always)]
    pub fn set_next(&self, next: Option<BlockIndex>) {
        self.next.set(next.map_or(0, |b| b.0 + 1));
    }
}

/// A reservation, carved: what holds a heap's blocks, their metadata and
/// their entries, and makes every reference into them. Every pointer is
/// `base.with_addr(..)` from the reservation, never cast from an integer
/// (`PRD/GC_PRD.md` §2 decision 4), and each reference is to a type with
/// interior mutability ([`MetaByte`], [`BlockEntry`], [`HeapSlot`]), tied to
/// `&self`. `Regions` owns the reservation and never decommits it
/// (`Reservation::decommit` takes `&mut`, which nothing here reaches), so
/// no reference outlives the bytes it reads. `!Sync`, as the reservation is.
#[derive(Debug)]
pub struct Regions {
    reservation: Reservation,
    carve: Carve,
    data_base: usize,
    meta_bias: usize,
}

impl Regions {
    /// `reservation`, carved; `None` where it is too small for one block.
    pub fn new(reservation: Reservation) -> Option<Self> {
        let base = reservation.base().addr().get();
        let carve = carve(base, reservation.size())?;
        let data_base = base + carve.data_off;
        Some(Self {
            carve,
            data_base,
            meta_bias: base.wrapping_sub(data_base >> 4),
            reservation,
        })
    }

    /// The carve.
    #[inline]
    pub fn carve(&self) -> Carve {
        self.carve
    }

    /// The number of blocks.
    #[inline]
    pub fn blocks(&self) -> u32 {
        self.carve.blocks
    }

    /// The reservation carved.
    #[inline]
    pub fn reservation(&self) -> &Reservation {
        &self.reservation
    }

    /// The first data byte, aligned to [`BLOCK`].
    #[inline]
    pub fn data_base(&self) -> Address {
        Address::new(self.data_base)
    }

    /// `meta_base − (data_base >> 4)`, which `meta(a)` adds `a >> 4` to; a
    /// `Mutator` carries it for compiled code (§14).
    #[inline]
    pub fn meta_bias(&self) -> usize {
        self.meta_bias
    }

    /// The first byte of block `block`.
    ///
    /// # Panics
    ///
    /// If there is no such block.
    #[inline]
    pub fn block_addr(&self, block: BlockIndex) -> Address {
        self.check_block(block);
        Address::new(self.data_base + block.0 as usize * BLOCK)
    }

    /// The block `address` is in, if it is in the data.
    #[inline]
    pub fn block_of(&self, address: Address) -> Option<BlockIndex> {
        let offset = address.get().wrapping_sub(self.data_base);
        let block = offset / BLOCK;
        (block < self.carve.blocks as usize).then_some(BlockIndex(block as u32))
    }

    /// The metadata byte of the granule `address` is in.
    ///
    /// # Panics
    ///
    /// If `address` is not in the data.
    #[inline]
    pub fn meta(&self, address: Address) -> &MetaByte {
        assert!(
            self.block_of(address).is_some(),
            "the metadata of {address:?}, outside the data"
        );
        let byte = self.meta_bias.wrapping_add(address.get() >> 4);
        // SAFETY: `address` is in the data, so `byte` is the metadata byte
        // of its granule, inside the reservation's metadata region; the
        // reference is to a cell, made from the reservation's base, and
        // lives no longer than `&self` (the type's comment).
        unsafe { self.at::<MetaByte>(byte) }
    }

    /// The 2048 metadata bytes of block `block`.
    ///
    /// # Panics
    ///
    /// If there is no such block.
    #[inline]
    pub fn block_meta(&self, block: BlockIndex) -> &[MetaByte] {
        self.check_block(block);
        let first = self.reservation.base().addr().get() + block.0 as usize * GRANULES_PER_BLOCK;
        let first = self.pointer(first).cast::<MetaByte>();
        // SAFETY: the block's 2048 metadata bytes are inside the metadata
        // region; `MetaByte` is one byte, valid for any value, with
        // interior mutability; the slice is made from the reservation's
        // base and lives no longer than `&self` (the type's comment).
        unsafe { std::slice::from_raw_parts(first.as_ptr(), GRANULES_PER_BLOCK) }
    }

    /// Block `block`'s entry.
    ///
    /// # Panics
    ///
    /// If there is no such block.
    #[inline]
    pub fn entry(&self, block: BlockIndex) -> &BlockEntry {
        self.check_block(block);
        let at = self.reservation.base().addr().get()
            + self.carve.table_off
            + block.0 as usize * BLOCK_ENTRY;
        // SAFETY: the entry is inside the table, at a multiple of 16 from
        // the base, which is aligned to its page, so to at least 8, more than
        // an entry's alignment of 4 (`U32`'s); every field
        // is a cell valid for any bits, all zero included; the reference is
        // made from the reservation's base and lives no longer than `&self`.
        unsafe { self.at::<BlockEntry>(at) }
    }

    /// The word at `address` as a slot.
    ///
    /// # Panics
    ///
    /// If `address` is not an 8-aligned word of the data.
    #[inline]
    pub fn slot(&self, address: Address) -> &HeapSlot {
        assert!(
            address.is_aligned(8) && self.block_of(address).is_some(),
            "a slot at {address:?}, not a word of the data"
        );
        // SAFETY: `address` is an aligned word of the data, inside the
        // reservation, which stays mapped and committed while `&self`
        // lives; `base` is the pointer the reservation was made as, with
        // write permission over it; every other access to the data is
        // through a `HeapSlot` or through [`Self::ptr`]'s pointer, derived
        // from `base`, which the contract admits, never a `&mut` or a
        // reference to a type without interior mutability; and `Regions` is
        // `!Sync`, so no other thread reaches it.
        unsafe { HeapSlot::at(self.reservation.base(), address) }
    }

    /// A pointer to `address` in the data, with the reservation's
    /// provenance, for writing an object's words as it is made. A write
    /// through it is not atomic: in the threaded build it happens before
    /// the object is published to another thread (`HeapSlot::at`'s
    /// contract).
    ///
    /// # Panics
    ///
    /// If `address` is not in the data.
    #[inline]
    pub fn ptr(&self, address: Address) -> NonNull<u8> {
        assert!(
            self.block_of(address).is_some(),
            "a pointer to {address:?}, outside the data"
        );
        self.pointer(address.get())
    }

    /// The data of run `run` ([`RUN_BLOCKS`] blocks from block
    /// `run · RUN_BLOCKS`), in bytes from the reservation's base.
    ///
    /// # Panics
    ///
    /// If the run's last block is past the carve.
    pub fn run_range(&self, run: u32) -> std::ops::Range<usize> {
        self.check_block(BlockIndex((run + 1) * RUN_BLOCKS - 1));
        let start = self.carve.data_off + (run * RUN_BLOCKS) as usize * BLOCK;
        start..start + RUN_BLOCKS as usize * BLOCK
    }

    /// The end, in bytes from the base, of block `block`'s data: what a
    /// claim of it checks against the reservation.
    pub(crate) fn claim_end(&self, block: BlockIndex) -> usize {
        self.carve.data_off + (block.0 as usize + 1) * BLOCK
    }

    /// Stops the process: every block is claimed (ruling T2-5 (a) on #1052;
    /// the large-object space and 5e's limits come later). One block more
    /// than the carve's would need more than the reservation has, by the
    /// carve's maximality, so the check cannot pass.
    pub(crate) fn exhausted(&self) -> ! {
        let base = self.reservation.base().addr().get();
        self.reservation
            .ensure_within(carve_bytes(base, self.carve.blocks + 1));
        unreachable!("one block more than the carve's fits the reservation")
    }

    #[inline]
    fn check_block(&self, block: BlockIndex) {
        assert!(
            block.0 < self.carve.blocks,
            "block {} of {}",
            block.0,
            self.carve.blocks
        );
    }

    /// The reservation's base at `addr`, which is inside it.
    #[inline]
    fn pointer(&self, addr: usize) -> NonNull<u8> {
        let addr = NonZeroUsize::new(addr).expect("an address in a reservation is not 0");
        self.reservation.base().with_addr(addr)
    }

    /// A reference to the `T` at `addr`.
    ///
    /// # Safety
    ///
    /// `addr` is inside the reservation, aligned for `T`, with
    /// `size_of::<T>()` bytes inside it, which hold a valid `T` and are
    /// reached only through shared references to cells.
    #[inline]
    unsafe fn at<T>(&self, addr: usize) -> &T {
        let pointer = self.pointer(addr).cast::<T>();
        // SAFETY: the caller's contract.
        unsafe { pointer.as_ref() }
    }
}

/// A block list, FIFO over the entries' `next`.
#[derive(Debug, Default, Clone, Copy)]
struct BlockList {
    head: Option<BlockIndex>,
    tail: Option<BlockIndex>,
}

#[derive(Debug, Default)]
struct PoolState {
    /// The blocks claimed so far, the prefix of the data a space has used.
    frontier: u32,
    free: BlockList,
    recyclable: BlockList,
    /// The next block the cycle's scan classifies.
    scan: u32,
    /// The frontier at the last flip, where the scan stops: a block claimed
    /// since is never classified this cycle.
    scan_end: u32,
}

/// The blocks of a reservation, and which are claimed: the free list, then
/// fresh blocks from the frontier; the small-object space's recyclable
/// list; and the cycle's scan, which hands each block claimed before the
/// last flip to the classifier once.
#[derive(Debug)]
pub struct BlockPool {
    regions: Regions,
    state: Guarded<PoolState>,
}

impl BlockPool {
    /// A pool over `reservation`, carved, with no block claimed; `None`
    /// where it is too small for one block.
    pub fn new(reservation: Reservation) -> Option<Self> {
        Some(Self {
            regions: Regions::new(reservation)?,
            state: Guarded::new(PoolState::default()),
        })
    }

    /// The carved reservation.
    #[inline]
    pub fn regions(&self) -> &Regions {
        &self.regions
    }

    /// The blocks claimed so far.
    pub fn committed_blocks(&self) -> u32 {
        self.state.with(|state| state.frontier)
    }

    /// The `metadata-bytes` key: the metadata bytes and block table entries
    /// of the claimed blocks, 2064 bytes a block (§17), whether or not
    /// their pages are touched, so the figure is the same on every page.
    pub fn metadata_bytes(&self) -> usize {
        self.committed_blocks() as usize * METADATA_PER_BLOCK
    }

    /// Claim the next block past the frontier, or `None` where every block
    /// is claimed. Its entry is all zero, and its data and metadata are as
    /// the reservation made them: zero.
    pub fn take_fresh(&self) -> Option<BlockIndex> {
        let block = self.state.with(|state| {
            (state.frontier < self.regions.blocks()).then(|| {
                state.frontier += 1;
                BlockIndex(state.frontier - 1)
            })
        })?;
        // The carve fits every block, so this always passes; it is where a
        // claim checks the reservation (`Reservation::ensure_within`).
        self.regions
            .reservation
            .ensure_within(self.regions.claim_end(block));
        Some(block)
    }

    /// Put `block` at the end of the free list, its state [`block_state::FREE`]
    /// and its space none.
    ///
    /// # Panics
    ///
    /// If `block` is past the frontier.
    pub fn push_free(&self, block: BlockIndex) {
        self.state.with(|state| {
            self.push(state.frontier, &mut state.free, block);
            let entry = self.regions.entry(block);
            entry.set_state(block_state::FREE);
            entry.set_space(space_id::NONE);
        });
    }

    /// Take the block at the head of the free list, if any.
    pub fn pop_free(&self) -> Option<BlockIndex> {
        self.state.with(|state| self.pop(&mut state.free))
    }

    /// Put `block` at the end of the recyclable list, its state
    /// [`block_state::RECYCLABLE`]; its space stays the small-object space's.
    ///
    /// # Panics
    ///
    /// If `block` is past the frontier.
    pub fn push_recyclable(&self, block: BlockIndex) {
        self.state.with(|state| {
            self.push(state.frontier, &mut state.recyclable, block);
            self.regions.entry(block).set_state(block_state::RECYCLABLE);
        });
    }

    /// Take the block at the head of the recyclable list, if any.
    pub fn pop_recyclable(&self) -> Option<BlockIndex> {
        self.state.with(|state| self.pop(&mut state.recyclable))
    }

    /// The next block of the cycle's scan, which it passes: each block
    /// claimed before the last flip once, in index order, whichever caller
    /// asks. `None` once the scan is through.
    pub fn next_unclassified(&self) -> Option<BlockIndex> {
        self.state.with(|state| {
            (state.scan < state.scan_end).then(|| {
                state.scan += 1;
                BlockIndex(state.scan - 1)
            })
        })
    }

    /// Start a cycle, at a flip: the scan restarts over every block claimed
    /// so far, and the recyclable list is emptied, since each of its blocks
    /// is classified again. The free list is kept: its blocks belong to no
    /// space, and the scan counts each a major more empty as it passes.
    pub fn begin_cycle(&mut self) {
        self.state.with(|state| {
            state.scan = 0;
            state.scan_end = state.frontier;
            state.recyclable = BlockList::default();
        });
    }

    /// Append `block` to `list`, under the lock.
    fn push(&self, frontier: u32, list: &mut BlockList, block: BlockIndex) {
        assert!(block.0 < frontier, "block {} past the frontier", block.0);
        self.regions.entry(block).set_next(None);
        match list.tail {
            Some(tail) => self.regions.entry(tail).set_next(Some(block)),
            None => list.head = Some(block),
        }
        list.tail = Some(block);
    }

    /// Take the head of `list`, under the lock.
    fn pop(&self, list: &mut BlockList) -> Option<BlockIndex> {
        let block = list.head?;
        let entry = self.regions.entry(block);
        list.head = entry.next();
        if list.head.is_none() {
            list.tail = None;
        }
        entry.set_next(None);
        Some(block)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::{END, LOG};
    use crate::vm::VecBacked;
    use crate::word::Word;
    use std::mem::offset_of;

    /// A pool over a 2 MiB allocation, the size the tests keep to, since an
    /// allocation is not lazy and Miri walks it.
    fn pool() -> BlockPool {
        let size = 2 << 20;
        let reservation = Reservation::new_in(Box::new(VecBacked), size, size).unwrap();
        BlockPool::new(reservation).unwrap()
    }

    #[test]
    fn a_carve_is_ordered_aligned_maximal_and_inside() {
        let mut sizes = vec![2 << 20, 4 << 20, 64 << 20];
        if !cfg!(miri) {
            sizes.push(16 << 30);
        }
        let residues = if cfg!(miri) { 4 } else { BLOCK / 4096 };
        for size in sizes {
            for page in [4096, 16384] {
                for k in 0..residues {
                    let base = (1 << 40) + k * page;
                    let c = carve(base, size).unwrap();
                    let n = c.blocks as usize;
                    assert_eq!(c.table_off, n * GRANULES_PER_BLOCK);
                    assert!(c.table_off + n * BLOCK_ENTRY <= c.data_off);
                    assert_eq!((base + c.data_off) % BLOCK, 0, "data aligned");
                    assert!(c.data_off - (c.table_off + n * BLOCK_ENTRY) < BLOCK, "pad");
                    assert!(carve_bytes(base, c.blocks) <= size, "inside");
                    assert!(carve_bytes(base, c.blocks + 1) > size, "maximal");
                    assert_eq!(c.data_off + n * BLOCK, carve_bytes(base, c.blocks));
                }
            }
        }
        // 2 MiB holds 60 blocks where the metadata and table (123,840 B) pad
        // to 4 blocks, at a base up to 7,232 B past a block, and 59 where
        // they pad to 5.
        assert_eq!(carve(1 << 40, 2 << 20).unwrap().blocks, 60);
        assert_eq!(carve((1 << 40) + 4096, 2 << 20).unwrap().blocks, 60);
        assert_eq!(carve((1 << 40) + 16384, 2 << 20).unwrap().blocks, 59);
        assert_eq!(carve(1 << 40, BLOCK), None);
    }

    #[test]
    fn a_decommit_run_s_metadata_starts_on_its_own_pages() {
        // Run k of 128 blocks: data at `data_base + k · 4 MiB`, metadata at
        // `base + k · 256 KiB`, whole pages of either on any page up to
        // 32 KiB. Read from a carved 5 MiB allocation, 129 blocks or more.
        let size = 5 << 20;
        let reservation = Reservation::new_in(Box::new(VecBacked), size, size).unwrap();
        let base = reservation.base().addr().get();
        let regions = Regions::new(reservation).unwrap();
        assert!(regions.blocks() > 128);
        let data_base = regions.data_base().get();
        assert_eq!(data_base % BLOCK, 0);
        for k in [0, 1] {
            let first = BlockIndex::new(128 * k as u32);
            let meta = regions.block_meta(first).as_ptr().addr();
            assert_eq!(meta - base, k * (256 << 10));
            let data = regions.block_addr(first).get();
            assert_eq!(data - data_base, k * (4 << 20));
            assert_eq!(
                std::ptr::from_ref(regions.meta(Address::new(data))).addr(),
                meta,
                "the bias reaches the run's first metadata byte"
            );
        }
    }

    #[test]
    fn an_entry_packs_in_16_bytes_and_zero_is_a_free_block() {
        assert_eq!(size_of::<BlockEntry>(), 16);
        let offsets = [
            offset_of!(BlockEntry, next),
            offset_of!(BlockEntry, pin_count),
            offset_of!(BlockEntry, live_granules),
            offset_of!(BlockEntry, owner),
            offset_of!(BlockEntry, space),
            offset_of!(BlockEntry, state),
            offset_of!(BlockEntry, flags),
            offset_of!(BlockEntry, counted_epoch),
            offset_of!(BlockEntry, swept_epoch),
            offset_of!(BlockEntry, empty_majors),
        ];
        assert_eq!(offsets, [0, 4, 6, 8, 10, 11, 12, 13, 14, 15]);
        let pool = pool();
        let entry = pool.regions().entry(BlockIndex::new(3));
        assert_eq!(entry.state(), block_state::FREE);
        assert_eq!(entry.space(), space_id::NONE);
        assert_eq!(entry.next(), None);
        assert_eq!(entry.live_granules(), 0);
        entry.set_next(Some(BlockIndex::new(0)));
        assert_eq!(entry.next(), Some(BlockIndex::new(0)));
        entry.set_next(None);
        assert_eq!(entry.next(), None);
    }

    #[test]
    fn meta_through_the_bias_is_the_block_s_metadata() {
        let pool = pool();
        let regions = pool.regions();
        assert_eq!(regions.data_base().get() % BLOCK, 0);
        for block in [0, 1, regions.blocks() - 1].map(BlockIndex::new) {
            let start = regions.block_addr(block);
            assert_eq!(regions.block_of(start), Some(block));
            let last = Address::new(start.get() + BLOCK - 1);
            assert_eq!(regions.block_of(last), Some(block));
            let metas = regions.block_meta(block);
            assert_eq!(metas.len(), GRANULES_PER_BLOCK);
            for (g, bits) in [(0, END), (1, LOG), (GRANULES_PER_BLOCK - 1, END | LOG)] {
                regions
                    .meta(Address::new(start.get() + g * GRANULE + 15))
                    .store(bits);
                assert_eq!(metas[g].load(), bits);
            }
        }
        let past = Address::new(regions.data_base().get() + regions.blocks() as usize * BLOCK);
        assert_eq!(regions.block_of(past), None);
        assert_eq!(
            regions.block_of(Address::new(regions.data_base().get() - 1)),
            None
        );
    }

    #[test]
    fn a_slot_and_a_pointer_reach_the_data() {
        let pool = pool();
        let regions = pool.regions();
        let at = Address::new(regions.block_addr(BlockIndex::new(2)).get() + 48);
        regions.slot(at).store(Word::from_raw(0xABCD));
        // SAFETY: an aligned word of the data, read through the
        // reservation's provenance.
        let read = unsafe { regions.ptr(at).cast::<u64>().read() };
        assert_eq!(read, 0xABCD);
    }

    #[test]
    #[should_panic(expected = "outside the data")]
    fn meta_refuses_an_address_outside_the_data() {
        let pool = pool();
        pool.regions()
            .meta(Address::new(pool.regions().data_base().get() - 16));
    }

    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn slot_refuses_an_unaligned_address() {
        let pool = pool();
        pool.regions()
            .slot(Address::new(pool.regions().data_base().get() + 4));
    }

    #[test]
    fn entry_refuses_a_block_past_the_carve() {
        let pool = pool();
        let blocks = pool.regions().blocks();
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pool.regions().entry(BlockIndex::new(blocks));
        }))
        .unwrap_err();
        assert_eq!(
            refused.downcast_ref::<String>().map(String::as_str),
            Some(format!("block {blocks} of {blocks}").as_str())
        );
    }

    #[test]
    fn fresh_blocks_go_out_in_order_and_run_out() {
        let pool = pool();
        assert_eq!(pool.metadata_bytes(), 0);
        let blocks = pool.regions().blocks();
        for i in 0..blocks {
            assert_eq!(pool.take_fresh(), Some(BlockIndex::new(i)));
        }
        assert_eq!(pool.take_fresh(), None);
        assert_eq!(pool.committed_blocks(), blocks);
        assert_eq!(pool.metadata_bytes(), blocks as usize * 2064);
    }

    #[test]
    fn the_free_list_is_first_in_first_out() {
        let pool = pool();
        let [a, b, c] = [(); 3].map(|()| pool.take_fresh().unwrap());
        assert_eq!(pool.pop_free(), None);
        for block in [b, a, c] {
            pool.regions().entry(block).set_state(block_state::FULL);
            pool.push_free(block);
            assert_eq!(pool.regions().entry(block).state(), block_state::FREE);
        }
        assert_eq!(pool.pop_free(), Some(b));
        pool.regions().entry(b).set_state(block_state::FULL);
        pool.push_free(b);
        assert_eq!(
            [
                pool.pop_free(),
                pool.pop_free(),
                pool.pop_free(),
                pool.pop_free()
            ],
            [Some(a), Some(c), Some(b), None]
        );
        assert_eq!(pool.committed_blocks(), 3, "a freed block stays claimed");
    }
}
