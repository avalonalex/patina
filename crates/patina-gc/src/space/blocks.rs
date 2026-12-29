//! The carve of a heap's reservation, its block table and its block pool
//! (5a.5, #1053; `PRD/GC_PRD.md` §7, `PRD/study/gc/design/DESIGN.md`
//! Appendix H.3).
//!
//! **The carve.** A reservation of `n` blocks is laid out as
//!
//! ```text
//! [ metadata: n × 2048 B ][ block table: n × 16 B ][ generations: n × 4 KiB ][ pad ][ data: n × 32 KiB ]
//! ^ base                                                                     ^ data_base, 32 KiB-aligned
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
//! **The generations** are a check build's only: 2 B a granule, the
//! generation a reference's stamp is checked against (ruling T2-1 (a) on
//! #1052; 5b.1 PR 3, #1054), carved into the same reservation (the owner's
//! ruling of 2026-12-18 on Q-A of 5a.5's plan, on #1054). A release build's
//! carve has none, so a check build's reservation holds fewer blocks: 107
//! of 4 MiB against 120. The generation of the granule at `a` is at
//! `gen_bias + 2 · (a >> 4)`, as its metadata byte is at `meta_bias + (a >> 4)`.
//!
//! **The block table** holds a 16 B [`BlockEntry`] a block, whose all-zero
//! value is a free block of no space, so the table needs no initialising
//! pass, and its pages are touched only as blocks are.
//!
//! **The pool** hands blocks out: the free list first, then fresh blocks
//! from the frontier, which the claimed prefix of the data ends at. A free
//! block that two majors running found empty may give its memory back to the
//! system (5e.5, #1057; [`super::sos`] has when), and is taken after every
//! free block that still holds some. The pool keeps the
//! small-object space's recyclable list beside the free list, and the
//! cycle's scan: a cursor over the blocks claimed before the last flip,
//! which each block passes once a cycle to be classified. The lists are
//! FIFO over the entries' `next`, so blocks go out in the order they came
//! in, and two runs of one program use the same blocks.

use crate::cells::{Guarded, U8, U16, U32};
use crate::layout::GRANULE;
use crate::meta::{HASH_MOVED, HASHED, MetaByte};
use crate::reservation::Reservation;
use crate::slot::{HeapSlot, Unit, UnitSlot};
use crate::word::{Address, STAMP_SHIFT, Word};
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
/// large-object space's ([`super::los`]).
pub const SMALL_MAX: usize = 8 * 1024;
/// The free granules at which a swept block is recyclable: 512, a quarter
/// of the block (DESIGN H.3).
pub const RECYCLABLE_MIN_FREE: u16 = 512;
/// A block table entry's size.
pub const BLOCK_ENTRY: usize = 16;
/// What a block costs outside its data: its metadata bytes and its entry.
/// What the `metadata-bytes` key charges, the same in every build: a check
/// build's generations are not counted ([`GENERATIONS_PER_BLOCK`]).
pub const METADATA_PER_BLOCK: usize = GRANULES_PER_BLOCK + BLOCK_ENTRY;
/// A block's generations, 2 B a granule, in a check build's carve only
/// (5b.1 PR 3, #1054); 0 in a release build's.
pub const GENERATIONS_PER_BLOCK: usize = if cfg!(any(debug_assertions, feature = "gc-check")) {
    2 * GRANULES_PER_BLOCK
} else {
    0
};
/// What a block costs the carve outside its data: its metadata, its entry
/// and, in a check build, its generations.
pub const CARVE_PER_BLOCK: usize = METADATA_PER_BLOCK + GENERATIONS_PER_BLOCK;
/// The blocks of a run, 4 MiB of data counted from `data_base`: what is
/// decommitted whole, its metadata with it (5e.5, #1057), and what the check
/// builds protect whole (5b.1, #1054), once every block of it is free. An
/// eighth of that under Miri, which takes minutes over a run's 4 MiB.
pub const RUN_BLOCKS: u32 = if cfg!(miri) { 16 } else { 128 };
/// The consecutive majors that find a block empty before its memory goes back
/// to the system: the owner's ruling of 2026-12-25 (Q5 (a) on #1057), so that
/// a heap whose size swings from one major to the next gives nothing back
/// that it is about to ask for again.
pub const DECOMMIT_AFTER: u8 = 2;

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
    /// The generations' first byte, where the table ends: a check build's
    /// generations start here, and a release build has none.
    pub generations_off: usize,
    /// The data's first byte, aligned to [`BLOCK`] as an address.
    pub data_off: usize,
    /// The number of blocks.
    pub blocks: u32,
}

/// The bytes a carve of `blocks` blocks needs from a reservation based at
/// `base`: the metadata, the table and a check build's generations, padded
/// so the data starts on a block, then the data.
pub const fn carve_bytes(base: usize, blocks: u32) -> usize {
    let n = blocks as usize;
    let data = (base + n * CARVE_PER_BLOCK).next_multiple_of(BLOCK);
    data - base + n * BLOCK
}

/// The carve of a reservation based at `base` of `size` bytes: the most
/// blocks whose [`carve_bytes`] fit in `size`, or `None` where not one does.
pub const fn carve(base: usize, size: usize) -> Option<Carve> {
    // Each block costs at least `BLOCK + CARVE_PER_BLOCK`, so this is an
    // upper bound, at most a block or two above the answer.
    let most = size / (BLOCK + CARVE_PER_BLOCK);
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
    let data = (base + n as usize * CARVE_PER_BLOCK).next_multiple_of(BLOCK);
    Some(Carve {
        table_off,
        generations_off: table_off + n as usize * BLOCK_ENTRY,
        data_off: data - base,
        blocks: n,
    })
}

/// Whether every address of a reservation of `size` bytes based at `base`
/// is one a heap word can hold: a word keeps an address in the bits below
/// [`STAMP_SHIFT`], those above being a check build's stamp.
const fn addressable(base: usize, size: usize) -> bool {
    match base.checked_add(size) {
        Some(end) => end as u64 <= 1 << STAMP_SHIFT,
        None => false,
    }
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
    /// A block of the large-object space at whose first page a run starts
    /// (5d.1, #1056).
    pub const LOS_HEAD: u8 = 4;
    /// Any other block of the large-object space: inside a run, or free in
    /// its recycle cache, but for a run at its second page
    /// ([`LOS_SECOND`](super::block_flags::LOS_SECOND)).
    pub const LOS_TAIL: u8 = 5;
    /// A block of the non-moving space that a mutator's old allocator
    /// bumps into (5c.1, #1055): the non-moving space's
    /// [`SOS_ACTIVE`]. Its other states are the small-object space's,
    /// [`RECYCLABLE`] and [`FULL`], the entry's space telling the two
    /// spaces' blocks apart.
    pub const NMS_ACTIVE: u8 = 6;
    /// A block of the immortal space (5c.1, #1055): allocated into, never
    /// swept, never classified, never freed.
    pub const IMMORTAL: u8 = 7;
    /// A [`FREE`] block whose data pages the system has back (5e.5, #1057):
    /// they read as zero, and are the process's again once written.
    pub const DECOMMITTED: u8 = 8;
    /// [`DECOMMITTED`], its metadata's pages gone too: every block of its
    /// run was free. Its table entry stays, and a check build's generations.
    pub const BARE: u8 = 9;

    /// Whether a block in `state` holds no memory of its own.
    #[inline(always)]
    pub const fn is_gone(state: u8) -> bool {
        matches!(state, DECOMMITTED | BARE)
    }
}

/// The space a block belongs to ([`BlockEntry::space`]); 0 is none.
pub mod space_id {
    /// No space: a free block.
    pub const NONE: u8 = 0;
    /// The small-object space.
    pub const SOS: u8 = 1;
    /// The non-moving space (5c.1, #1055): what must never move, allocated
    /// old by `alloc_old`, marked and swept as the small-object space is.
    pub const NMS: u8 = 2;
    /// The non-moving space's blocks for code descriptors, a class of their
    /// own (5c.6, #1055): a hole of one is only ever a descriptor's again.
    /// In all else [`NMS`]'s.
    pub const CODE: u8 = 3;
    /// The immortal space (5c.1, #1055): never swept and never scanned.
    pub const IMMORTAL: u8 = 4;
    /// The large-object space (5d.1, #1056): marked, and swept by its own
    /// list of runs, never by block.
    pub const LOS: u8 = 5;

    /// Whether a block of `space` holds objects a major marks and sweeps:
    /// the small-object space's and the non-moving space's two classes'
    /// (§7). Each is swept at
    /// majors only, every collection being one until stage 7.
    #[inline(always)]
    pub const fn is_swept(space: u8) -> bool {
        matches!(space, SOS | NMS | CODE)
    }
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
    /// A block of the large-object space at whose second page a run starts
    /// (5d.1, #1056).
    pub const LOS_SECOND: u8 = 1 << 6;
    /// On the pool's free list, which sets and clears it under its lock
    /// (5d.1, #1056): what a search for contiguous free blocks reads. A
    /// block taken off the list, or claimed past the frontier, is not free
    /// though no space has stamped it yet.
    pub const LISTED_FREE: u8 = 1 << 7;
}

/// A block's entry in the block table: DESIGN H.3's fields, ordered to pack
/// in 16 B (decision D3 on #1053). All zero is a free block of no space,
/// with no successor, live count 0 and every stamp 0.
#[repr(C)]
#[derive(Debug)]
pub struct BlockEntry {
    /// The next block on the list this one is on, as its index plus one; 0
    /// for none. In a block of the large-object space, which is on no list,
    /// the pages of the run that starts in it ([`Self::run_pages`]).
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
        "Consecutive majors that found the block empty, saturating: a decommit waits for [`DECOMMIT_AFTER`] (5e.5, #1057)."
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

    /// The pages of the run that starts in this block of the large-object
    /// space, the second's where two do (5d.1, #1056).
    #[inline(always)]
    pub(crate) fn run_pages(&self) -> u32 {
        debug_assert_eq!(self.space(), space_id::LOS);
        self.next.get()
    }

    /// Set [`Self::run_pages`].
    #[inline(always)]
    pub(crate) fn set_run_pages(&self, pages: u32) {
        debug_assert_eq!(self.space(), space_id::LOS);
        self.next.set(pages);
    }
}

/// Where a check build keeps its stamps ([`Regions::stamp_table`]).
#[derive(Clone, Copy, Debug)]
pub struct StampTable {
    /// The first address of the data, and its bytes. An object outside it has
    /// no stamp.
    pub data: usize,
    pub bytes: usize,
    /// The 16 bits at `bias + 2 · (a >> 4)` are, less one, the stamp of the
    /// object at `a`.
    pub bias: usize,
}

/// A reservation, carved: what holds a heap's blocks, their metadata and
/// their entries, and makes every reference into them. Every pointer is
/// `base.with_addr(..)` from the reservation, never cast from an integer
/// (`PRD/GC_PRD.md` §2 decision 4), and each reference is to a type with
/// interior mutability ([`MetaByte`], [`BlockEntry`], [`HeapSlot`]), tied to
/// `&self`. `Regions` owns the reservation, whose range stays mapped while it
/// lives, so no reference outlives the bytes it reads. What a decommit
/// ([`Self::decommit_blocks`]) takes is the pages of free blocks, which read
/// as zero after it, a value every one of those types has. `!Sync`, as the
/// reservation is.
#[derive(Debug)]
pub struct Regions {
    reservation: Reservation,
    carve: Carve,
    data_base: usize,
    meta_bias: usize,
    /// `generations_base − 2 · (data_base >> 4)`, which a granule's
    /// generation is reached by, as its metadata byte by `meta_bias`.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    gen_bias: usize,
}

/// The largest stamp: a granule's generation runs 1, 2, …, 65,535 and then
/// 1 again, never 0, so that a word no allocation stamped matches no
/// granule (5b.1 PR 3, #1054). The table holds the generation less one,
/// so a page fresh from the reservation, all zero, is generation 1.
pub const STAMP_MAX: u16 = u16::MAX;

/// The mix of an identity hash: `offset`, under a fixed seed, through
/// SplitMix64's finalizer, a bijection, so that no two offsets hash alike.
/// Core mixes a flonum's bits by it too, for `eq?`'s hash and `equal?`'s.
/// The figure outlives the process once an image stores a hash table, so
/// changing it is a change of format.
pub const fn identity_mix(offset: u64) -> u64 {
    const SEED: u64 = 0x9e37_79b9_7f4a_7c15;
    let h = offset ^ SEED;
    let h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    let h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

impl Regions {
    /// `reservation`, carved; `None` where it is too small for one block.
    ///
    /// # Panics
    ///
    /// Where the reservation ends past 2⁴⁸, whose addresses a word cannot
    /// hold ([`addressable`]). No system Patina runs on answers a mapping
    /// there unless one is asked for.
    pub fn new(reservation: Reservation) -> Option<Self> {
        let base = reservation.base().addr().get();
        assert!(
            addressable(base, reservation.size()),
            "a reservation of {} bytes at {base:#x} ends past the 48 bits a heap word's \
             address has",
            reservation.size()
        );
        let carve = carve(base, reservation.size())?;
        let data_base = base + carve.data_off;
        Some(Self {
            carve,
            data_base,
            meta_bias: base.wrapping_sub(data_base >> 4),
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            gen_bias: (base + carve.generations_off).wrapping_sub(2 * (data_base >> 4)),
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

    /// The bytes from `address`, in the data, to the end of its block:
    /// arithmetic alone, for a caller that has found its block already
    /// ([`Self::block_of`]).
    #[inline(always)]
    pub(crate) fn room_from(&self, address: Address) -> usize {
        BLOCK - address.get().wrapping_sub(self.data_base) % BLOCK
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

    /// The identity hash of the object that starts at `start`, fixed for its
    /// life (O1 (a) on #1055; `PRD/GC_PRD.md` §9.8): a mix of how far into
    /// the data it lies, with [`HASHED`] set in its metadata byte, so that
    /// what moves it later (stage 8) knows a hash was taken, and carries it.
    ///
    /// The distance is from the first data byte, not from the reservation's
    /// base: the data starts on a block, so its distance from the base
    /// follows where the system placed the reservation. So a program that
    /// allocates alike hashes alike in every run.
    ///
    /// # Panics
    ///
    /// If `start` is not in the data. In a debug build, if the object has
    /// moved since it was hashed: nothing moves before stage 8, which reads
    /// the hash such an object carries.
    #[inline]
    pub fn identity_hash(&self, start: Address) -> u64 {
        let old = self.meta(start).fetch_or(HASHED);
        debug_assert!(old & HASH_MOVED == 0, "a moved object's hash (stage 8)");
        identity_mix((start.get() - self.data_base) as u64)
    }

    /// [`Self::meta`] with its refusal out of line, for the write barrier's
    /// path, which is inlined into every store (7a, #1492).
    #[inline(always)]
    pub(crate) fn checked_meta(&self, address: Address) -> &MetaByte {
        if self.block_of(address).is_none() {
            refuse_granule(address);
        }
        // SAFETY: the address is in the data, as just checked.
        unsafe { self.meta_in_data(address) }
    }

    /// The metadata bytes of the `granules` granules from `start`, an object's.
    ///
    /// # Panics
    ///
    /// If a granule of them is not in the data.
    pub(crate) fn metas(&self, start: Address, granules: u32) -> &[MetaByte] {
        let last = start.get() + (granules as usize).saturating_sub(1) * GRANULE;
        if self.block_of(start).is_none() || self.block_of(Address::new(last)).is_none() {
            refuse_granule(start);
        }
        let first = self.pointer(self.meta_bias.wrapping_add(start.get() >> 4));
        // SAFETY: the first granule and the last are of the data, which is one
        // range of addresses, so their metadata bytes, and those between, are
        // one run of the metadata region; the rest is as in `block_meta`.
        unsafe { std::slice::from_raw_parts(first.cast::<MetaByte>().as_ptr(), granules as usize) }
    }

    /// [`Self::meta`] without its range check, for the marker's path, on
    /// an address validation has put in the data (5b.5, #1054: the check
    /// cost a third of marking a pair).
    ///
    /// # Safety
    ///
    /// `address` is in the data: [`Self::block_of`] answers `Some` for it.
    #[inline(always)]
    pub(crate) unsafe fn meta_in_data(&self, address: Address) -> &MetaByte {
        debug_assert!(
            self.block_of(address).is_some(),
            "{address:?}, outside the data"
        );
        let byte = self.meta_bias.wrapping_add(address.get() >> 4);
        // SAFETY: the caller's: `address` is in the data, so `byte` is its
        // granule's metadata byte, as in `meta`.
        unsafe { self.at::<MetaByte>(byte) }
    }

    /// [`Self::slot`] without its range check, for the marker's scan of an
    /// object validation found (5b.5, #1054).
    ///
    /// # Safety
    ///
    /// `address` is an 8-aligned word of the data.
    #[inline(always)]
    pub(crate) unsafe fn slot_in_data(&self, address: Address) -> &HeapSlot {
        debug_assert!(
            address.is_aligned(8) && self.block_of(address).is_some(),
            "a slot at {address:?}, not a word of the data"
        );
        // SAFETY: the caller's, and `slot`'s for the rest.
        unsafe { HeapSlot::at(self.reservation.base(), address) }
    }

    /// [`Self::entry`] without its range check, for a block validation
    /// answered (5b.5, #1054).
    ///
    /// # Safety
    ///
    /// `block` is below [`Self::blocks`].
    #[inline(always)]
    pub(crate) unsafe fn entry_of(&self, block: BlockIndex) -> &BlockEntry {
        debug_assert!(
            block.0 < self.carve.blocks,
            "block {} of {}",
            block.0,
            self.carve.blocks
        );
        let at = self.reservation.base().addr().get()
            + self.carve.table_off
            + block.0 as usize * BLOCK_ENTRY;
        // SAFETY: the caller's: the entry is inside the table, as `entry`'s.
        unsafe { self.at::<BlockEntry>(at) }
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

    /// The generation cell of the granule `address` is in: the
    /// generation less one (`STAMP_MAX`'s comment).
    ///
    /// # Panics
    ///
    /// If `address` is not in the data.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[inline]
    fn generation(&self, address: Address) -> &U16 {
        assert!(
            self.block_of(address).is_some(),
            "the generation of {address:?}, outside the data"
        );
        let at = self.gen_bias.wrapping_add(2 * (address.get() >> 4));
        // SAFETY: `address` is in the data, so `at` is its granule's cell
        // in the generations, which a check build's carve places inside the
        // reservation, at an even offset from its page-aligned base, and
        // holds 2 B a granule; `U16` is valid for any bits, zero included,
        // with interior mutability; the reference is made from the
        // reservation's base and lives no longer than `&self`.
        unsafe { self.at::<U16>(at) }
    }

    /// Where the stamps are, for compiled code (#1441), which checks a
    /// reference itself; `None` in a plain build.
    pub fn stamp_table(&self) -> Option<StampTable> {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        return Some(StampTable {
            data: self.data_base,
            bytes: self.carve.blocks as usize * BLOCK,
            bias: self.gen_bias,
        });
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        None
    }

    /// In a check build, the stamp of the granule `address` is in: what a
    /// reference to an object that starts there carries in bits 48–63
    /// while the object lives (ruling T2-1 (a) on #1052; 5b.1 PR 3, #1054).
    /// Never 0.
    ///
    /// # Panics
    ///
    /// If `address` is not in the data.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[inline]
    pub fn stamp_of(&self, address: Address) -> u16 {
        self.generation(address).get() + 1
    }

    /// In a check build, move the granule `address` is in to its next
    /// generation: the granule is free, so a reference stamped before
    /// matches it no longer, whatever is allocated there next. 65,535
    /// frees bring a stamp back (`STAMP_MAX`).
    ///
    /// # Panics
    ///
    /// If `address` is not in the data.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[inline]
    pub(crate) fn next_generation(&self, address: Address) {
        let cell = self.generation(address);
        let g = cell.get();
        cell.set(if g == STAMP_MAX - 1 { 0 } else { g + 1 });
    }

    /// `word`, a reference to the object that starts at the address it
    /// names, as its allocator answers it: in a check build stamped with
    /// that granule's stamp ([`Self::stamp_of`]) in bits 48–63, which
    /// [`Address::of_word`] masks. A word that names no granule of the
    /// data, and every word in a release build, is answered as it is.
    ///
    /// # Panics
    ///
    /// In a check build, where `word` names a granule of the data and
    /// carries a stamp already.
    #[inline]
    #[track_caller]
    pub fn stamped(&self, word: Word) -> Word {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            let address = Address::of_word(word);
            if self.block_of(address).is_some() {
                assert!(word.raw() >> STAMP_SHIFT == 0, "{word:?}, stamped already");
                let stamp = u64::from(self.stamp_of(address));
                return Word::from_raw(word.raw() | stamp << STAMP_SHIFT);
            }
        }
        word
    }

    /// In a check build, the stamp of the granule `word` names, where it
    /// is not the stamp `word` carries: `word`, a reference, names an
    /// object freed since it was stamped, whose granule is free or holds
    /// another object now (the case no poison sees), or was never stamped.
    /// `None` where the two agree, where `word` names no granule of the
    /// data, and in a release build always.
    #[inline]
    pub fn stale_stamp(&self, word: Word) -> Option<u16> {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            let address = Address::of_word(word);
            if self.block_of(address).is_some() {
                let stamp = self.stamp_of(address);
                return (word.raw() >> STAMP_SHIFT != u64::from(stamp)).then_some(stamp);
            }
        }
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        let _ = word;
        None
    }

    /// In a check build, panic where `word`, a reference read by an
    /// accessor, is stale ([`Self::stale_stamp`]): the block-side
    /// equivalent of #621's slot checks, which core's pair accessors call
    /// once pairs are in blocks (5b.2). A release build checks nothing.
    #[inline]
    #[track_caller]
    pub fn check_stamp(&self, word: Word) {
        if let Some(granule) = self.stale_stamp(word) {
            panic!(
                "a stale reference {word:?}: its stamp {} is not its granule's {granule}, so \
                 the object it was made for has been freed (5b.1)",
                word.raw() >> STAMP_SHIFT
            );
        }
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

    /// The two words of the granule at `address` as slots, with one range
    /// check for both: a pair's car and cdr, which core reads on every
    /// `car` and `cdr` (5b.5, #1054).
    ///
    /// # Panics
    ///
    /// If `address` is not a 16-aligned granule of the data.
    #[inline(always)]
    pub fn granule_slots(&self, address: Address) -> (&HeapSlot, &HeapSlot) {
        if !address.is_aligned(GRANULE) || self.block_of(address).is_none() {
            refuse_granule(address);
        }
        let base = self.reservation.base();
        // SAFETY: as `slot`'s, for each of the granule's two words: the
        // granule is 16-aligned and in the data, so both its words are
        // aligned words of the data, inside the reservation.
        unsafe {
            (
                HeapSlot::at(base, address),
                HeapSlot::at(base, Address::new(address.get() + 8)),
            )
        }
    }

    /// [`Self::granule_slots`] at the granule `word` names: its address
    /// bits, which are 16-aligned whatever the word, so the range check is
    /// the one test. Core's pair accessors read through it (5b.5, #1054).
    ///
    /// # Panics
    ///
    /// If the address is not in the data.
    #[inline(always)]
    pub fn granule_slots_of(&self, word: Word) -> (&HeapSlot, &HeapSlot) {
        let address = Address::of_word(word);
        if self.block_of(address).is_none() {
            // Out of line, so that the accessors inline into their callers:
            // with the panic's formatting in place, the VM's `car` and `cdr`
            // were called as closures (5b.5, #1054).
            refuse_granule(address);
        }
        let base = self.reservation.base();
        // SAFETY: as `granule_slots`'s: `of_word` clears the low four bits,
        // so the granule is 16-aligned, and it is in the data.
        unsafe {
            (
                HeapSlot::at(base, address),
                HeapSlot::at(base, Address::new(address.get() + 8)),
            )
        }
    }

    /// The word at `address`, its low three bits cleared, as a slot, with
    /// [`Self::granule_slots_of`]'s one range check and its refusal out of
    /// line: an embedder's accessor of a word past an object's first
    /// granule, which core's VM closures' free variables are (5c.4,
    /// #1055), inlined into its callers as a pair's are.
    ///
    /// # Panics
    ///
    /// If the address is not in the data.
    #[inline(always)]
    pub fn word_slot(&self, address: Address) -> &HeapSlot {
        let address = Address::new(address.get() & !7);
        if self.block_of(address).is_none() {
            refuse_granule(address);
        }
        // SAFETY: as `slot`'s: an 8-aligned word of the data.
        unsafe { HeapSlot::at(self.reservation.base(), address) }
    }

    /// The `len` words from `address`, its low three bits cleared, as slots:
    /// an embedder's accessor of an object's tail, read whole, as core's
    /// vectors' elements are (5d.2, #1056). The run is checked at both its
    /// ends, and the data is one range of addresses, so every word of it is
    /// the data's, across blocks as a large object's are.
    ///
    /// # Panics
    ///
    /// If a word of the run is not in the data.
    #[inline]
    pub fn word_slots(&self, address: Address, len: usize) -> &[HeapSlot] {
        let first = Address::new(address.get() & !7);
        let Some(last) = len.checked_sub(1) else {
            return &[];
        };
        let end = last.checked_mul(8).and_then(|n| n.checked_add(first.get()));
        if self.block_of(first).is_none()
            || end.is_none_or(|end| self.block_of(Address::new(end)).is_none())
        {
            refuse_granule(first);
        }
        // SAFETY: as `slot`'s, for each word: aligned, and between two words
        // of the data, so in it.
        unsafe { HeapSlot::slice_at(self.reservation.base(), first, len) }
    }

    /// The `len` units from `address`, rounded down to a unit: an embedder's
    /// accessor of a pointer-free object's tail, as core's strings'
    /// characters and bytevectors' bytes are (5d.3, #1056). Checked at both
    /// its ends, as [`Self::word_slots`] is.
    ///
    /// # Panics
    ///
    /// If a unit of the run is not in the data.
    #[inline(always)]
    pub fn units<U: Unit>(&self, address: Address, len: usize) -> &[UnitSlot<U>] {
        let size = size_of::<U>();
        let first = Address::new(address.get() & !(size - 1));
        let Some(last) = len.checked_sub(1) else {
            return &[];
        };
        let end = last
            .checked_mul(size)
            .and_then(|n| n.checked_add(first.get()));
        if self.block_of(first).is_none()
            || end.is_none_or(|end| self.block_of(Address::new(end)).is_none())
        {
            refuse_granule(first);
        }
        // SAFETY: each unit is aligned, and lies between two units of the
        // data, whose ends are multiples of a block, so all of it is in the
        // data; the rest is as `slot`'s: mapped while `&self` lives, reached
        // only through slots and `base`'s own pointers, and by no other
        // thread.
        unsafe { UnitSlot::slice_at(self.reservation.base(), first, len) }
    }

    /// The unit at `address`, rounded down to one: [`Self::units`]' run of
    /// one, with one range check.
    ///
    /// # Panics
    ///
    /// If `address` is not in the data.
    #[inline(always)]
    pub fn unit<U: Unit>(&self, address: Address) -> &UnitSlot<U> {
        let address = Address::new(address.get() & !(size_of::<U>() - 1));
        if self.block_of(address).is_none() {
            refuse_granule(address);
        }
        // SAFETY: as `units`', for the one unit.
        let run = unsafe { UnitSlot::slice_at(self.reservation.base(), address, 1) };
        &run[0]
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

    /// [`Self::ptr`] without its range check, for the allocator's fast
    /// path (5b.5, #1054), and an embedder's read of an object it knows is
    /// live in the blocks (core's switch of code, 5c.3, #1055).
    ///
    /// # Safety
    ///
    /// `address` is in the data.
    #[inline(always)]
    pub unsafe fn ptr_in_data(&self, address: Address) -> NonNull<u8> {
        // SAFETY: the caller's: in the data, so inside the reservation,
        // whose base is not 0.
        let addr = unsafe { NonZeroUsize::new_unchecked(address.get()) };
        self.reservation.base().with_addr(addr)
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

    /// Give the system back the data pages of `blocks`, and with `metadata`,
    /// where they are a whole run, their metadata bytes' too: both read as
    /// zero until they are written again (5e.5, #1057). Only whole pages go,
    /// so nothing does of a lone block where a page is larger than it. An
    /// error is the system's.
    ///
    /// # Safety
    ///
    /// Every block of `blocks` is free: no object and no buffer is in it.
    ///
    /// # Panics
    ///
    /// If a block is past the carve, or `metadata` is asked of less than a
    /// whole run.
    pub(crate) unsafe fn decommit_blocks(
        &self,
        blocks: std::ops::Range<u32>,
        metadata: bool,
    ) -> std::io::Result<()> {
        self.check_block(BlockIndex(blocks.end - 1));
        let (start, end) = (blocks.start as usize, blocks.end as usize);
        let data = self.carve.data_off + start * BLOCK..self.carve.data_off + end * BLOCK;
        // SAFETY: no object is in the blocks, so no word names one of their
        // bytes and nothing reads them during the call; what a caller of
        // `slot`, `units` or `block_meta` may still hold is a reference to
        // cells, valid for any bits.
        unsafe { self.reservation.decommit_shared(data)? };
        if metadata {
            assert!(
                blocks.start.is_multiple_of(RUN_BLOCKS) && blocks.end - blocks.start == RUN_BLOCKS,
                "the metadata of {blocks:?}, not a run"
            );
            let bytes = start * GRANULES_PER_BLOCK..end * GRANULES_PER_BLOCK;
            // SAFETY: as above; the metadata bytes are cells, and a free
            // block's are cleared as it is taken, whatever they hold.
            unsafe { self.reservation.decommit_shared(bytes)? };
        }
        Ok(())
    }

    /// The end, in bytes from the base, of block `block`'s data: what a
    /// claim of it checks against the reservation.
    pub(crate) fn claim_end(&self, block: BlockIndex) -> usize {
        self.carve.data_off + (block.0 as usize + 1) * BLOCK
    }

    /// [`Self::exhausted`] for a request of `blocks` contiguous blocks that
    /// the pool cannot answer: the message names what the reservation would
    /// have had to hold.
    pub(crate) fn exhausted_by(&self, blocks: usize) -> ! {
        let base = self.reservation.base().addr().get();
        let more = u32::try_from(blocks.max(1)).unwrap_or(u32::MAX);
        self.reservation
            .ensure_within(carve_bytes(base, self.carve.blocks.saturating_add(more)));
        unreachable!("{blocks} blocks more than the carve's fit the reservation")
    }

    /// Stops the process: every block is claimed (ruling T2-5 (a) on #1052;
    /// 5e's limits come later). One block more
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
    #[inline(always)]
    unsafe fn at<T>(&self, addr: usize) -> &T {
        // SAFETY: `addr` is inside the reservation, whose base is not 0.
        let addr = unsafe { NonZeroUsize::new_unchecked(addr) };
        let pointer = self.reservation.base().with_addr(addr).cast::<T>();
        // SAFETY: the caller's contract.
        unsafe { pointer.as_ref() }
    }
}

/// The panic of [`Regions::granule_slots`] and
/// [`Regions::granule_slots_of`], out of line.
#[cold]
#[inline(never)]
#[track_caller]
fn refuse_granule(address: Address) -> ! {
    panic!("a granule at {address:?}, not a word of the data")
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
    /// The free blocks. One decommitted since it was filed stays here until
    /// a take meets it, which moves it to `gone`: the list is singly linked,
    /// and a decommit takes blocks out of its middle.
    free: BlockList,
    /// The free blocks that hold memory.
    free_blocks: u32,
    /// The decommitted blocks (5e.5, #1057), taken once no other is free.
    gone: BlockList,
    /// The decommitted blocks, on whichever of the two lists.
    gone_blocks: u32,
    /// Those of them whose metadata is gone too.
    bare_blocks: u32,
    /// The decommitted blocks taken since [`BlockPool::retaken`] last asked.
    retaken: u32,
    /// The fewest contiguous blocks a search of the free ones has failed to
    /// find since one was last freed, 0 for none: a request of as many or
    /// more is not searched for again.
    no_run_of: u32,
    recyclable: BlockList,
    /// The non-moving space's recyclable blocks (5c.1, #1055).
    old_recyclable: BlockList,
    /// The recyclable blocks of the descriptors' class (5c.6, #1055).
    code_recyclable: BlockList,
    /// The next block the cycle's scan classifies.
    scan: u32,
    /// The frontier at the last flip, where the scan stops: a block claimed
    /// since is never classified this cycle.
    scan_end: u32,
}

/// The blocks of a reservation, and which are claimed: the free list, then
/// fresh blocks from the frontier; the small-object and non-moving spaces'
/// recyclable lists; and the cycle's scan, which hands each block claimed before the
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

    /// The blocks claimed so far, those decommitted since among them: what a
    /// walk of the heap's blocks goes over.
    pub fn claimed_blocks(&self) -> u32 {
        self.state.with(|state| state.frontier)
    }

    /// The claimed blocks that hold memory: all but the decommitted ones.
    pub fn committed_blocks(&self) -> u32 {
        self.state.with(|state| state.frontier - state.gone_blocks)
    }

    /// The free blocks that hold memory.
    pub(crate) fn free_blocks(&self) -> u32 {
        self.state.with(|state| state.free_blocks)
    }

    /// The `metadata-bytes` key: the metadata bytes and block table entries
    /// of the claimed blocks, 2064 bytes a block (§17), whether or not
    /// their pages are touched, so the figure is the same on every page;
    /// 16 for a block whose metadata went back with its run's
    /// ([`block_state::BARE`]).
    pub fn metadata_bytes(&self) -> usize {
        self.state.with(|state| {
            state.frontier as usize * METADATA_PER_BLOCK
                - state.bare_blocks as usize * GRANULES_PER_BLOCK
        })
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
            state.free_blocks += 1;
            state.no_run_of = 0;
            let entry = self.regions.entry(block);
            entry.set_state(block_state::FREE);
            entry.set_space(space_id::NONE);
            entry.set_flags(entry.flags() | block_flags::LISTED_FREE);
        });
    }

    /// Take the free block longest on its list of those that hold memory, if
    /// any.
    pub fn pop_free(&self) -> Option<BlockIndex> {
        self.state.with(|state| self.take_free(state))
    }

    /// Take a decommitted block, if any, once [`Self::pop_free`] has none:
    /// before a fresh one, so that the heap's claim does not grow.
    pub(crate) fn pop_gone(&self) -> Option<BlockIndex> {
        self.state.with(|state| self.take_gone(state))
    }

    /// [`Self::pop_free`], under the lock.
    fn take_free(&self, state: &mut PoolState) -> Option<BlockIndex> {
        // With none left that holds memory, the list need not be walked.
        while state.free_blocks != 0 {
            let block = self.pop(&mut state.free)?;
            if block_state::is_gone(self.regions.entry(block).state()) {
                self.push(state.frontier, &mut state.gone, block);
                continue;
            }
            self.unlisted(state, block);
            return Some(block);
        }
        None
    }

    /// [`Self::pop_gone`], under the lock.
    fn take_gone(&self, state: &mut PoolState) -> Option<BlockIndex> {
        debug_assert_eq!(state.free_blocks, 0, "a free block still holds memory");
        // What is left on the free list then was decommitted there, and met
        // by no take since.
        let block = (self.pop(&mut state.gone)).or_else(|| self.pop(&mut state.free))?;
        self.unlisted(state, block);
        Some(block)
    }

    /// Account for `block`, just taken off the free blocks, under the lock.
    /// Its state is left, which says what the taker must make good
    /// ([`block_state::is_gone`]).
    fn unlisted(&self, state: &mut PoolState, block: BlockIndex) {
        let entry = self.regions.entry(block);
        if block_state::is_gone(entry.state()) {
            state.gone_blocks -= 1;
            state.bare_blocks -= u32::from(entry.state() == block_state::BARE);
            state.retaken += 1;
        } else {
            state.free_blocks -= 1;
        }
        entry.set_flags(entry.flags() & !block_flags::LISTED_FREE);
    }

    /// The decommitted blocks taken since this last asked.
    pub(crate) fn retaken(&self) -> u32 {
        self.state.with(|state| std::mem::take(&mut state.retaken))
    }

    /// Whether `block` is free, holds memory, and has been found empty by
    /// `after` majors running.
    fn may_go(&self, block: u32, after: u8) -> bool {
        let entry = self.regions.entry(BlockIndex(block));
        self.listed_free(block)
            && entry.state() == block_state::FREE
            && entry.empty_majors() >= after
    }

    /// Give the system back at most `most` blocks of run `run` that `after`
    /// majors running have found empty, [`DECOMMIT_AFTER`] but for an idle
    /// collection's (5e.6), from its top, in at most
    /// `calls` stretches of neighbours (5e.5, #1057); the whole run
    /// at once, with its metadata, where that empties it. Answers the blocks
    /// that went, and whether a call was left: whether the run has been seen
    /// through. A refusal of the system's ends it as a run seen through
    /// does, the block it refused staying as it was.
    pub(crate) fn decommit_run(&self, run: u32, most: u32, calls: u32, after: u8) -> (u32, bool) {
        self.state.with(|state| {
            let first = run * RUN_BLOCKS;
            let end = (first + RUN_BLOCKS).min(state.frontier);
            let state_of = |block: u32| self.regions.entry(BlockIndex(block)).state();
            let going = (first..end).filter(|&b| self.may_go(b, after)).count() as u32;
            if going == 0 || most == 0 {
                return (0, true);
            }
            let gone = (first..end)
                .filter(|&b| self.listed_free(b) && block_state::is_gone(state_of(b)))
                .count() as u32;
            if going + gone == RUN_BLOCKS && going <= most {
                return (self.let_go(state, first..end, true), true);
            }
            let (mut went, mut made) = (0, 0);
            let mut above = end;
            while above > first && went < most {
                if !self.may_go(above - 1, after) {
                    above -= 1;
                    continue;
                }
                if made == calls {
                    return (went, false);
                }
                let below = (first..above)
                    .rev()
                    .take_while(|&b| self.may_go(b, after))
                    .take((most - went) as usize)
                    .count() as u32;
                let gave = self.let_go(state, above - below..above, false);
                if gave == 0 {
                    break;
                }
                went += gave;
                made += 1;
                above -= below;
            }
            (went, true)
        })
    }

    /// Decommit `blocks`, all free, and account for them, under the lock.
    /// Answers how many of them held memory, 0 where the system refused.
    fn let_go(&self, state: &mut PoolState, blocks: std::ops::Range<u32>, whole: bool) -> u32 {
        // SAFETY: each block is on the free list, under whose lock this runs,
        // so no space has it: no object is in it, nor any buffer, and a take
        // waits for the lock.
        if unsafe { self.regions.decommit_blocks(blocks.clone(), whole) }.is_err() {
            return 0;
        }
        let mut went = 0;
        for block in blocks {
            let entry = self.regions.entry(BlockIndex(block));
            if entry.state() == block_state::FREE {
                went += 1;
            }
            if whole && entry.state() != block_state::BARE {
                state.bare_blocks += 1;
            }
            entry.set_state(if whole {
                block_state::BARE
            } else {
                block_state::DECOMMITTED
            });
        }
        state.free_blocks -= went;
        state.gone_blocks += went;
        went
    }

    /// Take `blocks` contiguous blocks for a run of the large-object space
    /// (5d.1, #1056): the lowest that are all free, decommitted ones among
    /// them, or the free ones just below the frontier with as many past it
    /// as are wanting; one block is
    /// the free list's head, as any space takes it. Answers the first, and
    /// the frontier from before, from which the blocks are fresh; `None`
    /// where neither has them.
    ///
    /// More than one block costs a walk of the block table where that many
    /// are free and no walk has failed to find as many since one was freed,
    /// and a walk of the free list to unlink those taken.
    ///
    /// # Panics
    ///
    /// If `blocks` is 0.
    pub(crate) fn take_run(&self, blocks: u32) -> Option<(BlockIndex, u32)> {
        assert!(blocks != 0, "a run of no blocks");
        self.state.with(|state| {
            let frontier = state.frontier;
            if blocks == 1
                && let Some(block) = self.take_free(state).or_else(|| self.take_gone(state))
            {
                return Some((block, frontier));
            }
            let first = match self.find_free_run(state, blocks) {
                Some(first) => first,
                None => {
                    let below = (0..frontier).rev().take_while(|&b| self.listed_free(b));
                    let first = frontier - below.count() as u32;
                    if blocks > self.regions.blocks() - first {
                        return None;
                    }
                    let last = BlockIndex(first + blocks - 1);
                    self.regions
                        .reservation
                        .ensure_within(self.regions.claim_end(last));
                    state.frontier = first + blocks;
                    first
                }
            };
            if first < frontier {
                self.unlink_free(state, first..first + blocks);
            }
            Some((BlockIndex(first), frontier))
        })
    }

    /// Whether `block` is on the free list.
    fn listed_free(&self, block: u32) -> bool {
        self.regions.entry(BlockIndex(block)).flags() & block_flags::LISTED_FREE != 0
    }

    /// Whether the free blocks hold `blocks` contiguous ones.
    pub(crate) fn has_free_run(&self, blocks: u32) -> bool {
        (self.state).with(|state| self.find_free_run(state, blocks).is_some())
    }

    /// The first of the lowest `blocks` contiguous free blocks, under the
    /// lock.
    fn find_free_run(&self, state: &mut PoolState, blocks: u32) -> Option<u32> {
        let failed = state.no_run_of != 0 && blocks >= state.no_run_of;
        if state.free_blocks + state.gone_blocks < blocks || failed {
            return None;
        }
        let mut run = 0;
        for block in 0..state.frontier {
            run = if self.listed_free(block) { run + 1 } else { 0 };
            if run == blocks {
                return Some(block + 1 - blocks);
            }
        }
        state.no_run_of = blocks;
        None
    }

    /// Take the blocks of `taken` off the free blocks' two lists, the others
    /// kept in their order, each on the list of its state, under the lock.
    fn unlink_free(&self, state: &mut PoolState, taken: std::ops::Range<u32>) {
        let (mut free, mut gone) = (BlockList::default(), BlockList::default());
        while let Some(block) = (self.pop(&mut state.gone)).or_else(|| self.pop(&mut state.free)) {
            if taken.contains(&block.0) {
                self.unlisted(state, block);
                continue;
            }
            let holds = !block_state::is_gone(self.regions.entry(block).state());
            let list = if holds { &mut free } else { &mut gone };
            self.push(state.frontier, list, block);
        }
        (state.free, state.gone) = (free, gone);
    }

    /// Put `block` at the end of its space's recyclable list, its state
    /// [`block_state::RECYCLABLE`]; its space stays as it is, the
    /// small-object space's or the non-moving space's.
    ///
    /// # Panics
    ///
    /// If `block` is past the frontier, or of neither space.
    pub fn push_recyclable(&self, block: BlockIndex) {
        let space = self.regions.entry(block).space();
        self.state.with(|state| {
            let list = match space {
                space_id::SOS => &mut state.recyclable,
                space_id::NMS => &mut state.old_recyclable,
                space_id::CODE => &mut state.code_recyclable,
                _ => panic!("block {} of space {space} filed as recyclable", block.0),
            };
            self.push(state.frontier, list, block);
            self.regions.entry(block).set_state(block_state::RECYCLABLE);
        });
    }

    /// Take the block at the head of `space`'s recyclable list, if any.
    ///
    /// # Panics
    ///
    /// If `space` is neither the small-object nor the non-moving space.
    pub fn pop_recyclable(&self, space: u8) -> Option<BlockIndex> {
        self.state.with(|state| match space {
            space_id::SOS => self.pop(&mut state.recyclable),
            space_id::NMS => self.pop(&mut state.old_recyclable),
            space_id::CODE => self.pop(&mut state.code_recyclable),
            _ => panic!("no recyclable list for space {space}"),
        })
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

    /// The blocks claimed before the last flip, which the cycle's scan
    /// passes.
    pub fn cycle_blocks(&self) -> u32 {
        self.state.with(|state| state.scan_end)
    }

    /// The blocks the cycle's scan has yet to pass.
    pub fn unclassified(&self) -> u32 {
        self.state.with(|state| state.scan_end - state.scan)
    }

    /// Start a cycle, at a flip: the scan restarts over every block claimed
    /// so far, and the recyclable lists are emptied, since each of their blocks
    /// is classified again. The free list is kept: its blocks belong to no
    /// space, and the scan counts each a major more empty as it passes.
    pub fn begin_cycle(&mut self) {
        self.state.with(|state| {
            state.scan = 0;
            state.scan_end = state.frontier;
            state.recyclable = BlockList::default();
            state.old_recyclable = BlockList::default();
            state.code_recyclable = BlockList::default();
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
    use crate::vm::{VecBacked, VirtualMemory};
    use crate::word::Word;
    use std::io;
    use std::mem::offset_of;
    use std::ptr::NonNull;

    /// A pool over a 2 MiB allocation, the size the tests keep to, since an
    /// allocation is not lazy and Miri walks it.
    fn pool() -> BlockPool {
        let size = 2 << 20;
        let reservation = Reservation::new_in(Box::new(VecBacked), size, size).unwrap();
        BlockPool::new(reservation).unwrap()
    }

    /// A reservation's addresses are a word's: up to 2⁴⁸ and no further.
    #[test]
    fn a_reservation_past_a_words_address_is_refused() {
        const END: usize = 1 << STAMP_SHIFT;
        assert!(addressable(END - BLOCK, BLOCK));
        assert!(addressable(4096, BLOCK));
        assert!(!addressable(END - BLOCK, BLOCK + 1));
        assert!(!addressable(END, BLOCK));
        assert!(!addressable(usize::MAX - BLOCK + 1, BLOCK));
    }

    /// A memory whose every region starts at 2⁴⁸. No region of it is memory:
    /// what the test makes with it must refuse it before a read.
    #[derive(Debug)]
    struct PastAWord;

    // SAFETY: `reserve` breaks the trait's contract, since its region is no
    // memory. The one test that uses it hands the region to `Regions::new`,
    // which reads the reservation's address and size and panics, and then
    // drops the reservation, whose `release` here does nothing.
    unsafe impl VirtualMemory for PastAWord {
        fn page_size(&self) -> usize {
            4096
        }

        fn reserve(&self, _: usize) -> io::Result<NonNull<u8>> {
            Ok(NonNull::new(std::ptr::without_provenance_mut(1 << STAMP_SHIFT)).unwrap())
        }

        unsafe fn decommit(&self, _: NonNull<u8>, _: usize) -> io::Result<()> {
            Err(io::ErrorKind::Unsupported.into())
        }

        unsafe fn release(&self, _: NonNull<u8>, _: usize) {}

        fn lazy(&self) -> bool {
            true
        }
    }

    /// The heap's data is never carved from such a reservation.
    #[test]
    #[should_panic(expected = "ends past the 48 bits a heap word's address has")]
    fn a_reservation_past_a_words_address_makes_no_regions() {
        let size = 2 << 20;
        let reservation = Reservation::new_in(Box::new(PastAWord), size, size).unwrap();
        let _ = Regions::new(reservation);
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
                    assert_eq!(c.generations_off, c.table_off + n * BLOCK_ENTRY);
                    let end = c.generations_off + n * GENERATIONS_PER_BLOCK;
                    assert_eq!(c.generations_off % 2, 0, "generations aligned");
                    assert!(end <= c.data_off);
                    assert_eq!((base + c.data_off) % BLOCK, 0, "data aligned");
                    assert!(c.data_off - end < BLOCK, "pad");
                    assert!(carve_bytes(base, c.blocks) <= size, "inside");
                    assert!(carve_bytes(base, c.blocks + 1) > size, "maximal");
                    assert_eq!(c.data_off + n * BLOCK, carve_bytes(base, c.blocks));
                }
            }
        }
        // In a release build 2 MiB holds 60 blocks where the metadata and
        // table (123,840 B) pad to 4 blocks, at a base up to 7,232 B past a
        // block, and 59 where they pad to 5. A check build's generations
        // (4 KiB a block) leave 53 at each base (5b.1 PR 3), and 107 blocks
        // of 4 MiB against 120.
        let counts = if cfg!(any(debug_assertions, feature = "gc-check")) {
            [53, 53, 53, 107]
        } else {
            [60, 60, 59, 120]
        };
        assert_eq!(
            [
                carve(1 << 40, 2 << 20).unwrap().blocks,
                carve((1 << 40) + 4096, 2 << 20).unwrap().blocks,
                carve((1 << 40) + 16384, 2 << 20).unwrap().blocks,
                carve(1 << 40, 4 << 20).unwrap().blocks,
            ],
            counts
        );
        assert_eq!(carve(1 << 40, BLOCK), None);
    }

    /// An identity hash is of an object's distance from the first data byte,
    /// whatever the reservation's base, and the figures are pinned, since a
    /// stored table keeps them; it sets `HASHED` in the start byte, keeping
    /// its other bits, and nowhere else (5c.7, #1055).
    #[test]
    fn an_identity_hash_is_of_the_place_in_the_data_and_marks_the_byte() {
        for _ in 0..2 {
            let pool = pool();
            let regions = pool.regions();
            let at = |bytes: usize| Address::new(regions.data_base().get() + bytes);
            regions.meta(at(16)).store(1 | END);
            let pinned = [
                (0, 0xe220_a839_7b1d_cdaf),
                (16, 0x4ac7_8209_f185_52c9),
                (BLOCK, 0xbaef_e5ad_3266_9e7c),
            ];
            for (offset, hash) in pinned {
                let before = regions.meta(at(offset)).load();
                for _ in 0..2 {
                    assert_eq!(regions.identity_hash(at(offset)), hash, "{offset}");
                    assert_eq!(regions.meta(at(offset)).load(), before | HASHED);
                }
            }
            assert_eq!(regions.meta(at(32)).load(), 0);
        }
    }

    #[test]
    #[should_panic(expected = "outside the data")]
    fn an_address_outside_the_data_has_no_identity_hash() {
        let pool = pool();
        let base = pool.regions().reservation().base().addr().get();
        pool.regions().identity_hash(Address::new(base));
    }

    /// In a check build, each granule's generation is its own 2 B of the
    /// carve, between the table and the data, from the first granule of
    /// the first block to the last of the last (5b.1 PR 3, #1054).
    #[test]
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn each_granule_s_generation_is_its_own_between_the_table_and_the_data() {
        let pool = pool();
        let regions = pool.regions();
        let base = regions.reservation().base().addr().get();
        let c = regions.carve();
        let granules = c.blocks as usize * GRANULES_PER_BLOCK;
        let first = regions.block_addr(BlockIndex::new(0));
        let last =
            Address::new(regions.block_addr(BlockIndex::new(c.blocks - 1)).get() + BLOCK - GRANULE);
        for (a, offset) in [
            (first, c.generations_off),
            (last, c.generations_off + 2 * (granules - 1)),
        ] {
            assert_eq!(
                std::ptr::from_ref(regions.generation(a)).addr() - base,
                offset
            );
        }
        assert!(c.generations_off + 2 * granules <= c.data_off);
        let next = Address::new(first.get() + GRANULE);
        regions.next_generation(first);
        assert_eq!((regions.stamp_of(first), regions.stamp_of(next)), (2, 1));
        assert_eq!(regions.meta(first).load(), 0, "the metadata untouched");
    }

    /// In a check build, a granule's stamp starts at 1, from the zero a
    /// fresh page holds, runs to `STAMP_MAX` and comes back to 1, never
    /// to 0 (5b.1 PR 3, #1054).
    #[test]
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn a_stamp_runs_from_1_to_the_max_and_never_to_0() {
        let pool = pool();
        let regions = pool.regions();
        let a = regions.block_addr(BlockIndex::new(1));
        assert_eq!(regions.stamp_of(a), 1);
        for k in 2..=STAMP_MAX {
            regions.next_generation(a);
            assert_eq!(regions.stamp_of(a), k);
        }
        regions.next_generation(a);
        assert_eq!(regions.stamp_of(a), 1);
    }

    /// A reference is stamped with its granule's generation in a check
    /// build, a word outside the data is not, and a release build stamps
    /// nothing (5b.1 PR 3, #1054).
    #[test]
    fn a_word_is_stamped_with_its_granule_s_generation_in_a_check_build() {
        let pool = pool();
        let regions = pool.regions();
        let a = regions.block_addr(BlockIndex::new(2));
        let word = Word::from_raw(a.get() as u64 | 0b0100);
        let outside = Word::from_raw(0x10 | 0b0100);
        assert_eq!(regions.stamped(outside), outside);
        assert_eq!(regions.stale_stamp(outside), None);
        let stamped = regions.stamped(word);
        assert_eq!(Address::of_word(stamped), a);
        assert_eq!(regions.stale_stamp(stamped), None);
        regions.check_stamp(stamped);
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            assert_eq!(stamped.raw() >> STAMP_SHIFT, 1);
            assert_eq!(
                regions.stale_stamp(word),
                Some(1),
                "an unstamped word is stale"
            );
            regions.next_generation(a);
            assert_eq!(regions.stale_stamp(stamped), Some(2));
            assert_eq!(regions.stamped(word).raw() >> STAMP_SHIFT, 2);
        }
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        {
            assert_eq!(stamped, word, "a release build stamps nothing");
            assert_eq!(regions.stale_stamp(word), None);
            assert_eq!(GENERATIONS_PER_BLOCK, 0);
        }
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

    /// A granule's two words are its slots, both reached by one check
    /// (5b.5, #1054): the same words `slot` reaches one by one.
    #[test]
    fn a_granule_s_slots_are_its_two_words() {
        let pool = pool();
        let regions = pool.regions();
        let at = Address::new(regions.block_addr(BlockIndex::new(1)).get() + 32);
        let (car, cdr) = regions.granule_slots(at);
        car.store(Word::from_raw(1));
        cdr.store(Word::from_raw(2));
        assert_eq!(regions.slot(at).load(), Word::from_raw(1));
        assert_eq!(
            regions.slot(Address::new(at.get() + 8)).load(),
            Word::from_raw(2)
        );
    }

    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn granule_slots_refuse_a_word_not_16_aligned() {
        let pool = pool();
        pool.regions()
            .granule_slots(Address::new(pool.regions().data_base().get() + 8));
    }

    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn granule_slots_refuse_an_address_outside_the_data() {
        let pool = pool();
        pool.regions()
            .granule_slots(Address::new(pool.regions().data_base().get() - 16));
    }

    /// A run of slots is checked at both its ends (5d.2, #1056): one that
    /// reaches the data's last word is answered, and one that starts below
    /// the data, passes its end or wraps the address space is refused. None
    /// is read: the blocks here are not committed.
    #[test]
    fn word_slots_refuse_a_run_that_leaves_the_data() {
        let pool = pool();
        let regions = pool.regions();
        let base = regions.data_base().get();
        let end = base + regions.blocks() as usize * BLOCK;
        let run = |start: usize, len: usize| {
            let read =
                std::panic::AssertUnwindSafe(|| regions.word_slots(Address::new(start), len).len());
            std::panic::catch_unwind(read).ok()
        };
        assert_eq!(run(base, 3), Some(3));
        assert_eq!(run(end - 24, 3), Some(3));
        assert_eq!(run(end - 24, 4), None, "past the end");
        assert_eq!(run(base - 8, 3), None, "from below the data");
        assert_eq!(run(base, usize::MAX / 4), None, "wrapping");
        assert_eq!(run(base, usize::MAX), None, "wrapping");
        assert_eq!(run(base - 8, 0), Some(0), "of no word");
    }

    /// So is a run of units (5d.3, #1056), to the data's last unit of either
    /// width, and one unit alone.
    #[test]
    fn units_refuse_a_run_that_leaves_the_data() {
        fn answered(read: impl FnOnce() -> usize) -> Option<usize> {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(read)).ok()
        }
        let pool = pool();
        let regions = pool.regions();
        let base = regions.data_base().get();
        let end = base + regions.blocks() as usize * BLOCK;
        let wide = |at, len| answered(|| regions.units::<u32>(Address::new(at), len).len());
        let bytes = |at, len| answered(|| regions.units::<u8>(Address::new(at), len).len());
        assert_eq!((wide(base + 8, 5), bytes(base + 8, 5)), (Some(5), Some(5)));
        assert_eq!((wide(end - 12, 3), bytes(end - 3, 3)), (Some(3), Some(3)));
        assert_eq!((wide(end - 12, 4), bytes(end - 3, 4)), (None, None));
        assert_eq!((wide(base - 4, 2), bytes(base - 1, 2)), (None, None));
        assert_eq!(
            (wide(base, usize::MAX), bytes(base, usize::MAX)),
            (None, None)
        );
        assert_eq!(wide(base, usize::MAX / 4 + 2), None, "wrapping");
        assert_eq!((wide(end, 0), bytes(end, 0)), (Some(0), Some(0)));
        let one = |at| answered(|| size_of_val(regions.unit::<u32>(Address::new(at))));
        assert_eq!(
            (one(end - 4), one(end), one(base - 4)),
            (Some(4), None, None)
        );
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

    /// Contiguous blocks (5d.1, #1056): the lowest that are all free, the
    /// free list keeping the others in their order; the free ones below the
    /// frontier with fresh ones past it; and none where neither has them.
    #[test]
    fn contiguous_blocks_come_from_the_free_ones_then_the_frontier() {
        let pool = pool();
        let all = pool.regions().blocks();
        let take = |n: u32| pool.take_run(n).map(|(first, fresh)| (first.get(), fresh));
        assert_eq!(take(4), Some((0, 0)), "all fresh");
        assert_eq!(take(6), Some((4, 4)));
        let free = |blocks: &[u32]| blocks.iter().for_each(|&b| pool.push_free(BlockIndex(b)));
        // Free: 1, 3, 4, 5 and 8, 9, which end at the frontier.
        free(&[9, 4, 1, 8, 5, 3]);
        assert_eq!(take(2), Some((3, 10)), "the lowest two");
        assert_eq!(take(2), Some((8, 10)));
        free(&[9, 8]);
        // Three are free but not contiguous: two below the frontier, one
        // past it.
        assert_eq!(take(3), Some((8, 10)));
        assert_eq!(pool.committed_blocks(), 11);
        // One is the list's head, in the order freed.
        assert_eq!(take(1), Some((1, 11)));
        assert_eq!(take(1), Some((5, 11)));
        assert_eq!(pool.pop_free(), None);
        assert_eq!(take(1), Some((11, 11)));
        assert_eq!(take(all - 12), Some((12, 12)));
        assert_eq!(take(1), None);
        assert_eq!(take(2), None);
        free(&[20, 22]);
        assert_eq!(take(2), None, "two free, not contiguous");
        // A search that failed is not made again until a block is freed.
        assert_eq!(pool.state.with(|state| state.no_run_of), 2);
        free(&[21]);
        assert_eq!(take(3), Some((20, all)));
        assert_eq!(pool.state.with(|state| state.free_blocks), 0);
        for block in 0..all {
            let entry = pool.regions().entry(BlockIndex(block));
            assert_eq!(entry.flags() & block_flags::LISTED_FREE, 0, "{block}");
        }
    }

    /// A block taken and not yet stamped by its space is not free: a search
    /// passes over it.
    #[test]
    fn a_block_taken_and_not_yet_stamped_is_not_free() {
        let pool = pool();
        pool.take_run(4).unwrap();
        for b in 0..4 {
            pool.push_free(BlockIndex(b));
        }
        assert_eq!(pool.pop_free(), Some(BlockIndex(0)));
        let fresh = pool.take_fresh().unwrap();
        assert_eq!(fresh, BlockIndex(4));
        assert_eq!(pool.take_run(3), Some((BlockIndex(1), 5)));
        assert_eq!(pool.take_run(2), Some((BlockIndex(5), 5)));
    }
}
