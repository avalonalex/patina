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
//! in order: over 8 KiB, nothing yet (the large-object space, #1056); over
//! 256 B, the overflow allocator; otherwise the next hole of the current
//! block, then a block from the free list, then a fresh block from the
//! frontier, and then it stops the process. A block taken empty or fresh
//! is one hole, so until the lazy sweep and the recyclable blocks come
//! (5a.5's next PR) a block is allocated into once, to its end. No object
//! crosses a block.
//!
//! **Stamps.** A block taken is stamped with the current major in
//! `counted_epoch` and `swept_epoch`. One that no more allocation goes to
//! this cycle is `FULL`, stamped swept, whatever tail it has left: less
//! than the request that missed it, up to 8 KiB less 16 B for an overflow
//! block. The tail is free again at the next cycle. What a collection reads
//! the stamps for comes with the collector (5a.6).

use crate::cells::{U16, U32, Usize};
use crate::layout::GRANULE;
use crate::reservation::Reservation;
use crate::space::blocks::{
    BLOCK, BlockIndex, BlockPool, GRANULES_PER_BLOCK, MEDIUM_MAX, Regions, SMALL_MAX, block_state,
    space_id,
};
use crate::word::Address;
use std::ptr::NonNull;

/// An allocation buffer: the next free byte and the end of the bytes a
/// mutator may bump into. `(0, 0)`, the value it starts with, is retired:
/// every request misses it. `repr(C)`, 16 B, so a `Mutator` embeds it at its
/// offsets 0 and 8 (§14; core's `Mutator` keeps `ap` and `alloc_limit`
/// there today).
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

/// What only Rust reads of a mutator's allocation state: the block it
/// allocates small objects in and the cursor past its current hole, its
/// overflow buffer and block, and the bytes its refills handed out. It is
/// used with one [`Spaces`], with one [`BumpBuffer`] beside it.
#[derive(Debug, Default)]
pub struct LocalAllocator {
    /// The block small objects go to, as its index plus one; 0 for none.
    block: U32,
    /// The granule the current hole ends at, from which the next hole is
    /// looked for; 2048 once the block has no more.
    cursor: U16,
    /// The overflow allocator's buffer, over `over_block`.
    over: BumpBuffer,
    /// The overflow allocator's block, as its index plus one; 0 for none.
    over_block: U32,
    /// The bytes of the holes and overflow blocks handed out, for the
    /// heap's `bytes_since_gc` (§8 step 5, #1054).
    refilled: Usize,
}

impl LocalAllocator {
    /// The block small objects go to, if any.
    #[inline]
    pub fn block(&self) -> Option<BlockIndex> {
        index(self.block.get())
    }

    /// The overflow allocator's block, if any.
    #[inline]
    pub fn overflow_block(&self) -> Option<BlockIndex> {
        index(self.over_block.get())
    }

    /// The bytes of the holes and overflow blocks handed out so far; it
    /// moves only at a refill.
    #[inline]
    pub fn refilled(&self) -> usize {
        self.refilled.get()
    }
}

fn index(plus_one: u32) -> Option<BlockIndex> {
    plus_one.checked_sub(1).map(BlockIndex::new)
}

/// A heap's spaces over its reservation: today the small-object space and
/// the block pool it takes from; the non-moving and large-object spaces
/// join it (#1055, #1056).
#[derive(Debug)]
pub struct Spaces {
    pool: BlockPool,
    /// The majors completed, mod 256: what a block's stamps are compared
    /// with.
    major: u8,
}

impl Spaces {
    /// The spaces over `reservation`, carved, with no block claimed; `None`
    /// where it is too small for one block.
    pub fn new(reservation: Reservation) -> Option<Self> {
        Some(Self {
            pool: BlockPool::new(reservation)?,
            major: 0,
        })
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
            return self.regions().ptr(Address::new(ap));
        }
        self.alloc_slow(buf, l, bytes)
    }

    /// The first byte of `bytes` new bytes, where the fast path had no room
    /// or the object is over 256 B (§8's steps 2 to 4). It refills `buf`
    /// from the current block's next hole, then from a block off the free
    /// list, then from a fresh block; an object over 256 B goes to the
    /// overflow allocator instead. It never collects and never runs Scheme.
    ///
    /// # Panics
    ///
    /// If `bytes` is 0, not a multiple of 16, or over 8 KiB (the large-
    /// object space comes with #1056). Where every block is claimed, the
    /// process stops (ruling T2-5 (a) on #1052).
    #[cold]
    #[inline(never)]
    pub fn alloc_slow(&self, buf: &BumpBuffer, l: &LocalAllocator, bytes: usize) -> NonNull<u8> {
        assert!(
            bytes != 0 && bytes.is_multiple_of(GRANULE),
            "an allocation of {bytes} B, not a whole number of granules"
        );
        assert!(
            bytes <= SMALL_MAX,
            "an allocation of {bytes} B, over 8 KiB: the large-object space comes with #1056"
        );
        if bytes > MEDIUM_MAX {
            return self.overflow(l, bytes);
        }
        let regions = self.regions();
        let ap = buf.ap();
        if let Some(block) = l.block() {
            // A lowered limit: the hole still has room, so bump into it and
            // leave the buffer lowered.
            let hole_end = regions.block_addr(block).get() + l.cursor.get() as usize * GRANULE;
            if ap != 0 && ap + bytes <= hole_end {
                buf.set(ap + bytes, ap + bytes);
                return regions.ptr(Address::new(ap));
            }
            // The current block has no hole past its cursor (§8 step 3: the
            // lazy sweep, which looks for one, comes with 5a.5's next PR).
            self.finish(block);
            l.block.set(0);
        }
        // §8 step 4: a free block, then a fresh one. Either is one hole.
        let block = self.take_empty();
        let start = regions.block_addr(block).get();
        l.block.set(block.get() + 1);
        l.cursor.set(GRANULES_PER_BLOCK as u16);
        l.refilled.set(l.refilled.get() + BLOCK);
        buf.set(start + bytes, start + BLOCK);
        regions.ptr(Address::new(start))
    }

    /// An object over 256 B, bumped into the overflow block, or into a new
    /// empty block where it does not fit, the old one's tail left for the
    /// next cycle (§7: empty blocks only).
    fn overflow(&self, l: &LocalAllocator, bytes: usize) -> NonNull<u8> {
        let over = &l.over;
        let ap = over.ap();
        if ap != 0 && ap + bytes <= over.limit() {
            over.ap.set(ap + bytes);
            return self.regions().ptr(Address::new(ap));
        }
        if let Some(block) = l.overflow_block() {
            self.finish(block);
        }
        let block = self.take_empty();
        let start = self.regions().block_addr(block).get();
        l.over_block.set(block.get() + 1);
        l.refilled.set(l.refilled.get() + BLOCK);
        over.set(start + bytes, start + BLOCK);
        self.regions().ptr(Address::new(start))
    }

    /// A block taken empty, for allocation: off the free list, its 2048
    /// metadata bytes cleared, or fresh from the frontier, whose bytes the
    /// reservation made zero. Its entry is stamped with this major, and
    /// its live count, flags and run of empty majors are reset; its pins
    /// are 0, since it holds no object.
    fn take_empty(&self) -> BlockIndex {
        let pool = &self.pool;
        let regions = pool.regions();
        let block = match pool.pop_free() {
            Some(block) => {
                // Per byte, through the cells (decision D10 on #1053).
                for meta in regions.block_meta(block) {
                    meta.store(0);
                }
                block
            }
            None => match pool.take_fresh() {
                Some(block) => block,
                None => regions.exhausted(),
            },
        };
        let entry = regions.entry(block);
        debug_assert_eq!(entry.pin_count(), 0, "an empty block with pins");
        entry.set_space(space_id::SOS);
        entry.set_state(block_state::SOS_ACTIVE);
        entry.set_flags(0);
        entry.set_live_granules(0);
        entry.set_counted_epoch(self.major);
        entry.set_swept_epoch(self.major);
        entry.set_empty_majors(0);
        block
    }

    /// A block no more allocation goes to this cycle: `FULL`, swept this
    /// major; its tail, if any, is left for the next cycle.
    fn finish(&self, block: BlockIndex) {
        let entry = self.regions().entry(block);
        entry.set_state(block_state::FULL);
        entry.set_swept_epoch(self.major);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::KindId;
    use crate::meta::{END, LOG};
    use crate::test_model::{Str, TABLE, Vector, init_headered, init_pair};
    use crate::vm::VecBacked;
    use crate::word::Word;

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

    #[test]
    fn an_overflow_object_that_does_not_fit_takes_a_new_block() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        // Five fit in a block, with 2 KiB left that the sixth does not fit.
        let first = spaces.alloc_slow(&buf, &l, 6144);
        // A stamp the finish must overwrite: the major is 0 until 5a.6
        // flips, as a fresh entry's stamps are.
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

    #[test]
    #[should_panic(expected = "the large-object space comes with #1056")]
    fn an_object_over_8_kib_is_refused() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        spaces.alloc_slow(&buf, &l, SMALL_MAX + 16);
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

    #[test]
    fn a_free_block_is_taken_before_a_fresh_one_and_its_metadata_cleared() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let pool = spaces.pool();
        let (a, b) = (pool.take_fresh().unwrap(), pool.take_fresh().unwrap());
        let meta = spaces.regions().block_meta(b);
        meta[0].store(1 | LOG);
        meta[GRANULES_PER_BLOCK - 1].store(END);
        // An entry as a used block leaves it, which the take must reset.
        let entry = spaces.regions().entry(b);
        entry.set_live_granules(99);
        entry.set_flags(0xff);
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
}
