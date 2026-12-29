//! The large-object space (5d.1, #1056; `PRD/GC_PRD.md` §7, §8 step 1): an
//! object over 8 KiB, alone in a run of 16 KiB pages, which never moves.
//!
//! **Pages and blocks.** A page is half a block. The space takes whole
//! blocks from the pool, contiguous ones for a run, and gives whole blocks
//! back; between the two it keeps account of pages, so that a run's odd
//! last half-block holds another run. A block of the space is of
//! [`space_id::LOS`], and its entry says where a run starts in it: its state
//! is [`LOS_HEAD`](block_state::LOS_HEAD) where one starts at its first
//! page, [`LOS_TAIL`](block_state::LOS_TAIL) otherwise, and its flag
//! [`LOS_SECOND`](block_flags::LOS_SECOND) says one starts at its second. The
//! length of the run that leaves the block, or of its only one, is in the
//! entry's `next`, which no list uses while the space holds the block: where
//! two runs start in a block, the first is of one page. So the marker
//! validates a word that names a large object with one entry's read, as it
//! does any other's (`Regions::large_at`).
//!
//! **Allocation** ([`Spaces::alloc_large`]) looks for pages in order: in the
//! recycle cache, first fit by size class; in contiguous free blocks of the
//! pool; past the frontier, the free blocks just below it included. It
//! never collects, and where none of them has the pages the process stops.
//! It charges the object's own bytes, the figure L counts it by, and not its
//! pages', which the heap above paces its next collection by.
//!
//! **A major** marks a large object by its start byte, as any other, and
//! gives its last granule `END`. In the pause (`Spaces::sweep_large`) each
//! run on the one list, `young`, is kept where its start byte holds the
//! epoch and freed where it does not, so no start byte of an earlier epoch
//! outlives its major and the catch-up sweep has nothing to do here. Freed
//! runs go to the recycle cache, which keeps up to 32 MiB ([`CACHE_PAGES`]);
//! past that, whole blocks of its highest runs go back to the pool, for
//! either space. Where the heap holds more empty blocks than it keeps, as
//! many pages as the cache held at its smallest in the last cycle go back
//! too, in the slices after the pause, for the pool's decommit (5e.5,
//! #1057): kept, they were memory a dropped peak held for good. The list is
//! named `young` for stage 7, which adds `old`. The rest runs in the pause,
//! whose cost is the runs', live and dead.
//!
//! **Check builds** hold a freed run out of reuse for two collections, fill
//! it with `GC_POISON`, and move its start granule to its next generation,
//! as the small-object space's quarantine, poisoning sweep and stamps do
//! for a hole (5b.1, #1054). A reference that names a page of the space where no
//! run starts is refused with a panic
//! ([`Regions::refuse_poisoned_target`]): nothing references the inside of
//! an object. `PROT_NONE` covers what the cache gives back to the pool, not
//! what it keeps.

use crate::layout::GRANULE;
use crate::meta::{END, STATE};
use crate::space::blocks::{
    BLOCK, BlockIndex, DECOMMIT_AFTER, Regions, SMALL_MAX, block_flags, block_state, space_id,
};
use crate::space::sos::{LocalAllocator, Spaces};
use crate::word::Address;
use std::collections::{BTreeMap, BTreeSet};
use std::ptr::NonNull;

/// A page of the large-object space: 16 KiB, half a block (§7).
pub const LARGE_PAGE: usize = 16 * 1024;
/// The pages of a block.
pub const PAGES_PER_BLOCK: u32 = (BLOCK / LARGE_PAGE) as u32;
/// The pages the recycle cache keeps past a major: 32 MiB (§7).
pub const CACHE_PAGES: u32 = (32 << 20) / LARGE_PAGE as u32;
/// The collections a check build holds a freed run out of reuse for, as the
/// quarantine holds a hole.
#[cfg(any(debug_assertions, feature = "gc-check"))]
const HELD_FOR: u8 = 2;

const _: () = {
    assert!(PAGES_PER_BLOCK == 2, "an entry tells two pages apart");
    assert!(SMALL_MAX < LARGE_PAGE, "every run holds one object");
};

/// A run of pages: its first, counted from the data's first byte, and how
/// many.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Run {
    page: u32,
    pages: u32,
}

/// A live run: its pages and its object's granules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LargeObject {
    run: Run,
    granules: u32,
}

/// The size class of a run of `pages` pages: the power of two at or below.
fn class_of(pages: u32) -> usize {
    pages.ilog2() as usize
}

/// The free pages the space keeps, as maximal runs: by address, to coalesce
/// and to give back from the top, and by size class, to allocate from. Both
/// orders are by address within, so one program's requests are answered the
/// same way every time.
#[derive(Debug, Default)]
struct FreeRuns {
    /// Each free run's pages, by its first page.
    by_page: BTreeMap<u32, u32>,
    /// The first pages of the free runs of each class ([`class_of`]).
    by_class: Vec<BTreeSet<u32>>,
    /// The pages of the runs in the two orders.
    pages: u32,
    /// The free run last allocated from, less what was taken: in neither
    /// order, so that the next request it answers files nothing. Refiled
    /// each time, and each page filed on its own when freed, a page cost
    /// `abort100` 1,200 instructions a capture (5d.6, #1056).
    open: Option<Run>,
    /// The fewest pages it has held since [`Self::begin_cycle`].
    fewest: u32,
}

impl FreeRuns {
    /// The pages of all the free runs.
    fn pages(&self) -> u32 {
        self.pages + self.open.map_or(0, |run| run.pages)
    }

    /// The least of [`Self::pages`] is that of now, from here on.
    fn begin_cycle(&mut self) {
        self.fewest = self.pages();
    }

    /// File the open run with the others.
    fn close(&mut self) {
        if let Some(run) = self.open.take() {
            self.link(run);
        }
    }

    fn link(&mut self, run: Run) {
        let class = class_of(run.pages);
        if self.by_class.len() <= class {
            self.by_class.resize_with(class + 1, BTreeSet::new);
        }
        self.by_class[class].insert(run.page);
        self.by_page.insert(run.page, run.pages);
        self.pages += run.pages;
    }

    fn unlink(&mut self, run: Run) {
        let linked = self.by_page.remove(&run.page);
        debug_assert_eq!(linked, Some(run.pages), "a free run's two orders disagree");
        self.by_class[class_of(run.pages)].remove(&run.page);
        self.pages -= run.pages;
    }

    /// Add `run`, joined with the free runs it touches.
    ///
    /// # Panics
    ///
    /// In every build, where a page of `run` is free already.
    fn insert(&mut self, mut run: Run) {
        self.close();
        let before = self.by_page.range(..=run.page).next_back();
        let before = before.map(|(&page, &pages)| Run { page, pages });
        let after = self.by_page.range(run.page..).next();
        let after = after.map(|(&page, &pages)| Run { page, pages });
        assert!(
            before.is_none_or(|b| b.page + b.pages <= run.page)
                && after.is_none_or(|a| run.page + run.pages <= a.page),
            "{run:?} freed twice"
        );
        if let Some(before) = before.filter(|b| b.page + b.pages == run.page) {
            self.unlink(before);
            run = Run {
                page: before.page,
                pages: before.pages + run.pages,
            };
        }
        if let Some(after) = after.filter(|a| run.page + run.pages == a.page) {
            self.unlink(after);
            run.pages += after.pages;
        }
        self.link(run);
    }

    /// [`Self::insert`] `run` with `before`, the run freed just before it,
    /// where it follows that one, or keep it as `before` and insert the
    /// other: runs freed one after another in the order they lie in, as a
    /// sweep frees them, are inserted once. The caller inserts the last.
    fn insert_after(&mut self, before: &mut Option<Run>, run: Run) {
        match before {
            Some(before) if before.page + before.pages == run.page => before.pages += run.pages,
            _ => {
                if let Some(before) = before.replace(run) {
                    self.insert(before);
                }
            }
        }
    }

    /// Take `pages` pages: the lowest run of the request's own size class
    /// that is long enough, or the lowest of the next class that has one,
    /// where every run is; its rest stays free, and open.
    fn take(&mut self, pages: u32) -> Option<Run> {
        let class = class_of(pages);
        let own = self.by_class.get(class).and_then(|starts| {
            let fits = |&&page: &&u32| self.by_page[&page] >= pages;
            starts.iter().find(fits).copied()
        });
        let page = own.or_else(|| {
            let larger = self.by_class.get(class + 1..)?;
            larger.iter().find_map(|starts| starts.first().copied())
        });
        let filed = page.map(|page| Run {
            page,
            pages: self.by_page[&page],
        });
        let order = |run: &Run| (class_of(run.pages), run.page);
        let open = self.open.filter(|run| {
            run.pages >= pages && filed.is_none_or(|filed| order(run) < order(&filed))
        });
        let run = match open {
            Some(run) => {
                self.open = None;
                run
            }
            None => {
                let run = filed?;
                self.unlink(run);
                run
            }
        };
        if run.pages > pages {
            self.close();
            self.open = Some(Run {
                page: run.page + pages,
                pages: run.pages - pages,
            });
        }
        self.fewest = self.fewest.min(self.pages());
        Some(Run { pages, ..run })
    }

    /// Take whole blocks off the highest runs until at most `keep` pages are
    /// left, or no run holds a whole block; each block to `give`, from the
    /// highest down.
    fn trim(&mut self, keep: u32, mut give: impl FnMut(BlockIndex)) {
        self.close();
        let mut below = u32::MAX;
        while self.pages > keep {
            let Some((&page, &pages)) = self.by_page.range(..below).next_back() else {
                return;
            };
            below = page;
            let first = page.div_ceil(PAGES_PER_BLOCK);
            let end = (page + pages) / PAGES_PER_BLOCK;
            if first >= end {
                continue;
            }
            let excess = (self.pages - keep).div_ceil(PAGES_PER_BLOCK);
            let from = end - excess.min(end - first);
            self.unlink(Run { page, pages });
            let start = from * PAGES_PER_BLOCK;
            if start > page {
                self.link(Run {
                    page,
                    pages: start - page,
                });
            }
            let rest = end * PAGES_PER_BLOCK;
            if page + pages > rest {
                self.link(Run {
                    page: rest,
                    pages: page + pages - rest,
                });
            }
            for block in (from..end).rev() {
                give(BlockIndex::new(block));
            }
            self.fewest = self.fewest.min(self.pages);
        }
    }
}

/// The large-object space's state: its runs, live, held and free.
#[derive(Debug, Default)]
pub(crate) struct LargeSpace {
    /// The runs that hold an object. One list through stage 6, where every
    /// collection is a major; stage 7 adds `old` beside it (§9.2).
    young: Vec<LargeObject>,
    /// The runs a check build holds out of reuse, with the collections each
    /// has been held for.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    held: Vec<(Run, u8)>,
    /// The recycle cache.
    free: FreeRuns,
    /// The fewest pages the cache held in the cycle before the last major:
    /// it and the one before found that many free, and no request between
    /// them wanted those ([`Spaces::return_idle_blocks`]).
    idle: u32,
}

/// The large-object space's size ([`Spaces::large`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LargeCounts {
    /// The objects it holds: right after a major, those it marked.
    pub objects: u64,
    /// Their bytes, each a whole number of granules.
    pub bytes: u64,
    /// The pages of their runs.
    pub pages: u32,
    /// The free pages the recycle cache keeps.
    pub cached_pages: u32,
    /// The pages of the freed runs a check build holds out of reuse; 0 in a
    /// release build.
    pub held_pages: u32,
}

/// What `Spaces::sweep_large` did in one major's pause.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LargeSwept {
    /// The objects it found dead, and freed.
    pub freed: u64,
    /// Their bytes.
    pub freed_bytes: u64,
    /// The blocks the recycle cache gave back to the pool.
    pub returned_blocks: u32,
}

impl Regions {
    /// The first byte of page `page` of the data.
    fn page_addr(&self, page: u32) -> Address {
        Address::new(self.data_base().get() + page as usize * LARGE_PAGE)
    }

    /// The page `start` is the first byte of, where it is one's.
    fn page_at(&self, start: Address) -> Option<u32> {
        let offset = start.get().wrapping_sub(self.data_base().get());
        offset
            .is_multiple_of(LARGE_PAGE)
            .then_some((offset / LARGE_PAGE) as u32)
    }

    /// The pages of the live run that starts at `start`, in `block`, a block
    /// of the large-object space; `None` where none starts there.
    #[inline]
    pub(crate) fn run_pages(&self, start: Address, block: BlockIndex) -> Option<u32> {
        let page = self.page_at(start)?;
        let entry = self.entry(block);
        let second = entry.flags() & block_flags::LOS_SECOND != 0;
        let starts = if page.is_multiple_of(PAGES_PER_BLOCK) {
            entry.state() == block_state::LOS_HEAD
        } else {
            second
        };
        if !starts {
            return None;
        }
        // Where two runs start in the block, the first ends at the second.
        if second && page.is_multiple_of(PAGES_PER_BLOCK) {
            return Some(1);
        }
        Some(entry.run_pages())
    }

    /// Record in its first block's entry that `run` holds an object.
    fn start_run(&self, run: Run) {
        let entry = self.entry(BlockIndex::new(run.page / PAGES_PER_BLOCK));
        if run.page.is_multiple_of(PAGES_PER_BLOCK) {
            debug_assert_eq!(entry.state(), block_state::LOS_TAIL, "{run:?} on a run");
            entry.set_state(block_state::LOS_HEAD);
            if entry.flags() & block_flags::LOS_SECOND != 0 {
                debug_assert_eq!(run.pages, 1, "{run:?} runs into the block's second run");
                return;
            }
        } else {
            debug_assert_eq!(entry.flags() & block_flags::LOS_SECOND, 0, "{run:?}");
            entry.set_flags(entry.flags() | block_flags::LOS_SECOND);
        }
        entry.set_run_pages(run.pages);
    }

    /// Undo [`Self::start_run`].
    fn end_run(&self, run: Run) {
        let entry = self.entry(BlockIndex::new(run.page / PAGES_PER_BLOCK));
        if run.page.is_multiple_of(PAGES_PER_BLOCK) {
            entry.set_state(block_state::LOS_TAIL);
        } else {
            entry.set_flags(entry.flags() & !block_flags::LOS_SECOND);
            // The run left at the first page, if any, is of one page, and
            // reads its own length again.
            entry.set_run_pages(1);
        }
    }
}

impl Spaces {
    /// The first byte of `bytes` new bytes for an object over 8 KiB, at the
    /// start of a run of pages of its own (§8 step 1; the module docs have
    /// where the pages come from). Its words are not initialized: the
    /// caller writes every one. The object's bytes are added to what `l`
    /// handed out, for the heap's `bytes_since_gc`. It never collects and
    /// never runs Scheme.
    ///
    /// # Panics
    ///
    /// If `bytes` is not a multiple of 16, or is 8 KiB or less, which is a
    /// small object's. Where no pages are left, the process stops (ruling
    /// T2-5 (a) on #1052); #1057 makes a request a program sized fallible.
    #[cold]
    #[inline(never)]
    pub fn alloc_large(&self, l: &LocalAllocator, bytes: usize) -> NonNull<u8> {
        assert!(
            bytes > SMALL_MAX && bytes.is_multiple_of(GRANULE),
            "a large allocation of {bytes} B"
        );
        let regions = self.regions();
        let pages = bytes.div_ceil(LARGE_PAGE);
        // More pages than the carve holds is more than a `u32` of them or
        // fewer: either way the pool refuses the blocks, and stops.
        if pages > regions.blocks() as usize * PAGES_PER_BLOCK as usize {
            regions.exhausted_by(pages.div_ceil(PAGES_PER_BLOCK as usize));
        }
        let pages = pages as u32;
        let cached = self.large.with(|large| large.free.take(pages));
        let run = cached.unwrap_or_else(|| self.pages_of_new_blocks(pages));
        regions.start_run(run);
        let granules = (bytes / GRANULE) as u32;
        self.large
            .with(|large| large.young.push(LargeObject { run, granules }));
        l.charge(bytes);
        regions.ptr(regions.page_addr(run.page))
    }

    /// `pages` pages at the start of contiguous blocks taken from the pool
    /// for the space, an odd last page left in the recycle cache.
    fn pages_of_new_blocks(&self, pages: u32) -> Run {
        let blocks = pages.div_ceil(PAGES_PER_BLOCK);
        let first = self.take_blocks(blocks, space_id::LOS, block_state::LOS_TAIL);
        let page = first.get() * PAGES_PER_BLOCK;
        let taken = blocks * PAGES_PER_BLOCK;
        if taken > pages {
            let rest = Run {
                page: page + pages,
                pages: taken - pages,
            };
            self.large.with(|large| large.free.insert(rest));
        }
        Run { page, pages }
    }

    /// Mark the large object at `start`, of `granules` granules, whose start
    /// byte validation read as `old`: as [`Self::mark_span`] marks a small
    /// one, but that no block counts it. Answers `old`, or `None`, changing
    /// nothing, where this major marked it already.
    pub(crate) fn mark_large(&self, start: Address, granules: u32, old: u8) -> Option<u8> {
        let regions = self.regions();
        let epoch = self.epoch().get();
        if old & STATE == epoch {
            return None;
        }
        let meta = regions.meta(start);
        debug_assert_eq!(meta.load(), old, "marked after its byte changed");
        meta.set_state(epoch);
        let last = start.get() + (granules as usize - 1) * GRANULE;
        regions.meta(Address::new(last)).fetch_or(END);
        Some(old)
    }

    /// Free the runs whose object this major did not mark, and bring the
    /// recycle cache back to its size. Run in the pause, after marking,
    /// what the epilogue reads by it, and the blocks' classification.
    pub(crate) fn sweep_large(&self) -> LargeSwept {
        let regions = self.regions();
        let epoch = self.epoch().get();
        let mut swept = LargeSwept::default();
        let mut returned = Vec::new();
        self.large.with(|large| {
            large.idle = large.free.fewest;
            // The run freed last, not filed yet (`FreeRuns::insert_after`).
            let mut freed = None;
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            {
                let free = &mut large.free;
                large.held.retain_mut(|(run, age)| {
                    *age += 1;
                    let held = *age < HELD_FOR;
                    if !held {
                        free.insert_after(&mut freed, *run);
                    }
                    held
                });
            }
            let LargeSpace {
                young,
                free,
                idle: _,
                #[cfg(any(debug_assertions, feature = "gc-check"))]
                held,
            } = large;
            young.retain(|object| {
                let start = regions.page_addr(object.run.page);
                if regions.meta(start).load() & STATE == epoch {
                    return true;
                }
                swept.freed += 1;
                swept.freed_bytes += object.granules as u64 * GRANULE as u64;
                // The two bytes a run's object uses. A page's others are
                // zero: the space's blocks are taken with their metadata
                // cleared, and nothing marks inside an object.
                // On a generational heap the mark armed the others too.
                if self.generational() {
                    self.disarm_large(start, object.granules);
                }
                regions.meta(start).store(0);
                let last = start.get() + (object.granules as usize - 1) * GRANULE;
                regions.meta(Address::new(last)).store(0);
                regions.end_run(object.run);
                #[cfg(any(debug_assertions, feature = "gc-check"))]
                {
                    regions.next_generation(start);
                    self.poison_pages(start, object.run.pages);
                    held.push((object.run, 0));
                }
                #[cfg(not(any(debug_assertions, feature = "gc-check")))]
                free.insert_after(&mut freed, object.run);
                false
            });
            if let Some(freed) = freed {
                free.insert(freed);
            }
            free.trim(CACHE_PAGES, |block| returned.push(block));
            free.begin_cycle();
        });
        swept.returned_blocks = returned.len() as u32;
        for block in returned {
            self.return_block(block, 0);
        }
        swept
    }

    /// Give the pool at most `most` blocks of the recycle cache, and no more
    /// than the last cycle left there unused, for the decommit to take: any
    /// free page serves as well as another, so it is the count that two
    /// majors found free, and the highest runs that go. With `after` 1, an
    /// idle collection's, all that the cache holds (5e.6, #1057).
    pub(super) fn return_idle_blocks(&self, most: u32, after: u8) {
        let mut returned = Vec::new();
        self.large.with(|large| {
            let mut idle = std::mem::take(&mut large.idle) / PAGES_PER_BLOCK;
            if after < DECOMMIT_AFTER {
                idle = large.free.pages() / PAGES_PER_BLOCK;
            }
            let keep = (large.free.pages()).saturating_sub(idle.min(most) * PAGES_PER_BLOCK);
            large.free.trim(keep, |block| returned.push(block));
        });
        for block in returned {
            self.return_block(block, DECOMMIT_AFTER);
        }
    }

    /// Fill `pages` pages from `start` with `GC_POISON`.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn poison_pages(&self, start: Address, pages: u32) {
        for page in 0..pages as usize {
            self.poison_words(
                Address::new(start.get() + page * LARGE_PAGE),
                LARGE_PAGE / 8,
            );
        }
    }

    /// The blocks' worth of pages the recycle cache holds.
    pub(super) fn large_cached_blocks(&self) -> u32 {
        self.large
            .with(|large| large.free.pages() / PAGES_PER_BLOCK)
    }

    /// The large-object space's size, between collections.
    pub fn large(&self) -> LargeCounts {
        self.large.with(|large| LargeCounts {
            objects: large.young.len() as u64,
            bytes: large
                .young
                .iter()
                .map(|object| object.granules as u64 * GRANULE as u64)
                .sum(),
            pages: large.young.iter().map(|object| object.run.pages).sum(),
            cached_pages: large.free.pages(),
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            held_pages: large.held.iter().map(|(run, _)| run.pages).sum(),
            #[cfg(not(any(debug_assertions, feature = "gc-check")))]
            held_pages: 0,
        })
    }

    /// Hand `f` the start of each large object, in the order allocated:
    /// right after a major, those it marked.
    pub(crate) fn each_large(&self, mut f: impl FnMut(Address)) {
        let regions = self.regions();
        self.large.with(|large| {
            for object in &large.young {
                f(regions.page_addr(object.run.page));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reservation::Reservation;
    use crate::space::mark::Refusal;
    use crate::space::sos::BumpBuffer;
    use crate::test_model::{Str, TABLE, Vector, init_headered};
    use crate::vm::VecBacked;
    use crate::word::Word;

    /// A vector of `VEC_1` elements takes one page and is large, and one of
    /// `VEC_2` two.
    const VEC_1: usize = LARGE_PAGE / 8 - 1;
    const VEC_2: usize = VEC_1 + 1;

    struct Space {
        spaces: Spaces,
        l: LocalAllocator,
        buf: BumpBuffer,
    }

    impl Space {
        fn new() -> Self {
            let size = 2 << 20;
            let reservation = Reservation::new_in(Box::new(VecBacked), size, size).unwrap();
            Self {
                spaces: Spaces::new(reservation).unwrap(),
                l: LocalAllocator::default(),
                buf: BumpBuffer::default(),
            }
        }

        fn alloc(&self, bytes: usize) -> Address {
            let p = self.spaces.alloc_slow(&self.buf, &self.l, bytes);
            Address::new(p.addr().get())
        }

        /// A vector of `len` fixnums 0, and its address.
        fn vector(&self, len: usize) -> (Word, Address) {
            let at = self.alloc(Vector::LAYOUT.size_for(len).unwrap());
            let p = self.spaces.regions().ptr(at);
            // SAFETY: the object's new bytes of the spaces' data, unread.
            unsafe { init_headered(p, Vector::KIND, len) };
            (self.word(at, Vector::LAYOUT.tag.bits()), at)
        }

        /// The reference with `tag` to what is at `at`, stamped in a check
        /// build.
        fn word(&self, at: Address, tag: u8) -> Word {
            let word = Word::from_raw(at.get() as u64 | u64::from(tag));
            self.spaces.regions().stamped(word)
        }

        fn page(&self, at: Address) -> u32 {
            self.spaces.regions().page_at(at).expect("a page's start")
        }

        fn locate(&self, word: Word) -> Result<(), Refusal> {
            self.spaces.regions().locate(&TABLE, word).map(|_| ())
        }

        fn state(&self, block: u32) -> (u8, u8) {
            let entry = self.spaces.regions().entry(BlockIndex::new(block));
            assert_eq!(entry.space(), space_id::LOS);
            (entry.state(), entry.flags())
        }
    }

    /// Where the heap holds more empty blocks than it keeps, as many of the
    /// cache's as it held at its smallest in the last cycle go to the pool
    /// and the system, in the slices after a major (5e.5, #1057): none that
    /// the cycle used, or only freed, and none that are kept.
    #[test]
    fn the_cache_gives_back_what_a_cycle_left_unused() {
        // Of 24 blocks, those each cycle uses, and those the last major keeps.
        let cases = [(6, 10u32), (0, 0), (0, 5), (6, 0), (6, 24)];
        // Miri takes a quarter of a minute over each.
        for &(used, keep) in &cases[..if cfg!(miri) { 2 } else { 5 }] {
            let mut s = Space::new();
            // Two blocks each.
            let vectors = |s: &Space, n: u32| {
                for _ in 0..n {
                    s.vector(2 * BLOCK / 8 - 1);
                }
            };
            let major = |s: &mut Space, keep: usize| {
                s.spaces.begin_major(&[(&s.buf, &s.l)]);
                let swept = s.spaces.sweep_large();
                s.spaces.end_major();
                while s.spaces.sweep_slice(keep) {}
                assert_eq!(swept.returned_blocks, 0);
            };
            vectors(&s, 12);
            for cycle in 0..8 {
                major(&mut s, usize::MAX);
                // A check build has the 24 back from its quarantine by then.
                if cycle >= 3 {
                    vectors(&s, used / 2);
                }
            }
            assert_eq!(s.spaces.pool().committed_blocks(), 24);
            major(&mut s, keep as usize * BLOCK);
            // A check build holds this cycle's and the last one's out of use.
            let checks = cfg!(any(debug_assertions, feature = "gc-check"));
            let cached = 24 - if checks { 2 * used } else { 0 };
            let goes = (cached - used).min(cached.saturating_sub(keep));
            let left = s.spaces.pool().committed_blocks();
            assert_eq!(24 - left, goes, "{used} used, {keep} kept");
            assert_eq!(s.spaces.large().cached_pages, 2 * (cached - goes));
        }
    }

    /// Pages the cache gained in the cycle, the ends of the blocks its
    /// objects were given, have been found free by one major and no more: they
    /// do not send as many others back.
    #[test]
    fn pages_a_cycle_leaves_over_are_not_idle() {
        let mut s = Space::new();
        for _ in 0..12 {
            s.vector(2 * BLOCK / 8 - 1);
        }
        let major = |s: &mut Space| {
            s.spaces.begin_major(&[(&s.buf, &s.l)]);
            s.spaces.sweep_large();
            s.spaces.end_major();
            while s.spaces.sweep_slice(0) {}
        };
        // The next major frees those 24 blocks, in a check build the third.
        if cfg!(any(debug_assertions, feature = "gc-check")) {
            major(&mut s);
            major(&mut s);
        }
        // Three pages each, of two blocks.
        for _ in 0..8 {
            s.vector(3 * LARGE_PAGE / 8 - 1);
        }
        assert_eq!(s.spaces.large().cached_pages, 8);
        major(&mut s);
        assert!(s.spaces.large().cached_pages >= 48 + 8);
        assert_eq!(s.spaces.bytes_decommitted(), 0);
    }

    /// The free runs against a bitmap of the pages: after every step the two
    /// hold the same pages, as maximal runs, and agree on the fewest there
    /// have been in the cycle, and a request is answered from
    /// the lowest run of its size class that fits, or the lowest of the next
    /// class that has one, and refused only where no run is long enough.
    #[test]
    fn free_runs_match_a_bitmap_of_the_pages() {
        const PAGES: usize = 64;
        let mut free = FreeRuns::default();
        let mut bits = [false; PAGES];
        // The pages held by no run: as if live.
        let mut live: Vec<Run> = vec![Run {
            page: 0,
            pages: PAGES as u32,
        }];
        let runs = |bits: &[bool; PAGES]| {
            let mut runs: Vec<(u32, u32)> = Vec::new();
            for (page, _) in bits.iter().enumerate().filter(|(_, free)| **free) {
                match runs.last_mut() {
                    Some((start, n)) if *start + *n == page as u32 => *n += 1,
                    _ => runs.push((page as u32, 1)),
                }
            }
            runs
        };
        let mut seed = 7u64;
        let mut below = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        let steps = if cfg!(miri) { 120 } else { 20_000 };
        let (mut opened, mut fewest) = (0, 0);
        for _ in 0..steps {
            if below(16) == 0 {
                // A major trims it, and a cycle begins.
                let keep = below(PAGES as u64) as u32;
                let mut given = Vec::new();
                free.trim(keep, |block| given.push(block.get()));
                for page in given.iter().map(|block| block * PAGES_PER_BLOCK) {
                    bits[page as usize..(page + PAGES_PER_BLOCK) as usize].fill(false);
                    live.push(Run {
                        page,
                        pages: PAGES_PER_BLOCK,
                    });
                }
                if below(2) == 0 {
                    free.begin_cycle();
                    fewest = free.pages();
                }
            } else if below(2) == 0 && !live.is_empty() {
                // Free part of a live run: its first pages.
                let i = below(live.len() as u64) as usize;
                let run = live.swap_remove(i);
                let pages = 1 + below(run.pages as u64) as u32;
                free.insert(Run { pages, ..run });
                bits[run.page as usize..(run.page + pages) as usize].fill(true);
                if pages < run.pages {
                    live.push(Run {
                        page: run.page + pages,
                        pages: run.pages - pages,
                    });
                }
            } else {
                let pages = 1 + below(12) as u32;
                let fits = runs(&bits).into_iter().filter(|r| r.1 >= pages);
                let want = fits.min_by_key(|&(page, n)| (class_of(n), page));
                let got = free.take(pages);
                assert_eq!(got.map(|r| (r.page, r.pages)), want.map(|w| (w.0, pages)));
                if let Some(run) = got {
                    bits[run.page as usize..(run.page + pages) as usize].fill(false);
                    live.push(run);
                }
            }
            let filed: Vec<_> = free.by_page.iter().map(|(&p, &n)| (p, n)).collect();
            let mut listed = filed.clone();
            listed.extend(free.open.map(|run| (run.page, run.pages)));
            listed.sort_unstable();
            assert_eq!(listed, runs(&bits));
            assert_eq!(free.pages() as usize, bits.iter().filter(|b| **b).count());
            fewest = fewest.min(free.pages());
            assert_eq!(free.fewest, fewest);
            opened += usize::from(free.open.is_some() && !filed.is_empty());
            let mut classed: Vec<_> = free
                .by_class
                .iter()
                .enumerate()
                .flat_map(|(class, starts)| starts.iter().map(move |&page| (page, class)))
                .collect();
            classed.sort_unstable();
            let want: Vec<_> = filed.iter().map(|&(p, n)| (p, class_of(n))).collect();
            assert_eq!(classed, want);
        }
        assert!(opened > 0, "no step had an open run beside filed ones");
    }

    #[test]
    #[should_panic(expected = "freed twice")]
    fn a_page_freed_twice_is_refused() {
        let mut free = FreeRuns::default();
        free.insert(Run { page: 4, pages: 4 });
        free.insert(Run { page: 7, pages: 2 });
    }

    /// Runs freed one after another are filed as one where each follows the
    /// last, and as [`FreeRuns::insert`] files them in any other order.
    #[test]
    fn runs_freed_in_order_are_filed_once() {
        let filed = |runs: &[(u32, u32)]| {
            let (mut free, mut last) = (FreeRuns::default(), None);
            for &(page, pages) in runs {
                free.insert_after(&mut last, Run { page, pages });
            }
            let before_the_last: Vec<_> = free.by_page.iter().map(|(&p, &n)| (p, n)).collect();
            free.insert(last.expect("a run was freed"));
            let all: Vec<_> = free.by_page.iter().map(|(&p, &n)| (p, n)).collect();
            (before_the_last, all)
        };
        assert_eq!(filed(&[(2, 1), (3, 2), (5, 1)]), (vec![], vec![(2, 4)]));
        assert_eq!(
            filed(&[(2, 1), (4, 1), (5, 2)]),
            (vec![(2, 1)], vec![(2, 1), (4, 3)])
        );
        // Out of order, and one that ends where the last began.
        assert_eq!(
            filed(&[(6, 1), (4, 2), (1, 1)]),
            (vec![(4, 3)], vec![(1, 1), (4, 3)])
        );
    }

    /// The cache's trim gives whole blocks back from the top, no more than
    /// bring it to its size, and leaves the half blocks at a run's ends.
    #[test]
    fn a_trim_gives_back_whole_blocks_from_the_top() {
        let trimmed = |runs: &[(u32, u32)], keep: u32| {
            let mut free = FreeRuns::default();
            for &(page, pages) in runs {
                free.insert(Run { page, pages });
            }
            let mut given = Vec::new();
            free.trim(keep, |block| given.push(block.get()));
            let left: Vec<_> = free.by_page.iter().map(|(&p, &n)| (p, n)).collect();
            (given, left)
        };
        // Within the size: nothing.
        assert_eq!(trimmed(&[(0, 8)], 8), (vec![], vec![(0, 8)]));
        // Two pages over: one block, the highest.
        assert_eq!(trimmed(&[(0, 8)], 6), (vec![3], vec![(0, 6)]));
        // One page over: a whole block all the same.
        assert_eq!(trimmed(&[(0, 8)], 7), (vec![3], vec![(0, 6)]));
        // A run of half blocks at both ends, given up but for them.
        assert_eq!(trimmed(&[(1, 6)], 0), (vec![2, 1], vec![(1, 1), (6, 1)]));
        // The highest run first, and one with no whole block passed over.
        assert_eq!(
            trimmed(&[(0, 4), (7, 2), (20, 3)], 3),
            (vec![10, 1, 0], vec![(7, 2), (22, 1)])
        );
        // The run last allocated from is trimmed with the others.
        let mut free = FreeRuns::default();
        free.insert(Run { page: 0, pages: 8 });
        assert_eq!(free.take(2), Some(Run { page: 0, pages: 2 }));
        let mut given = Vec::new();
        free.trim(4, |block| given.push(block.get()));
        assert_eq!((given, free.pages()), (vec![3], 4));
    }

    /// Where an object lands: each at the start of a page, two of one page
    /// in a block, an odd last page left for the next, and the entries
    /// telling where each run starts and how long it is.
    #[test]
    fn a_large_object_starts_a_run_of_pages() {
        let s = Space::new();
        let (_, a) = s.vector(VEC_2);
        assert_eq!((a.get() - s.spaces.regions().data_base().get()) % BLOCK, 0);
        let first = s.page(a) / PAGES_PER_BLOCK;
        assert_eq!(s.state(first), (block_state::LOS_HEAD, 0));
        // Three pages: two blocks, the second's last page free.
        let (_, b) = s.vector(2 * VEC_2);
        assert_eq!(s.page(b), s.page(a) + 2);
        assert_eq!(s.state(first + 2), (block_state::LOS_TAIL, 0));
        assert_eq!(s.spaces.large().cached_pages, 1);
        // One page: that one.
        let (_, c) = s.vector(VEC_1);
        assert_eq!(s.page(c), s.page(b) + 3);
        assert_eq!(
            s.state(first + 2),
            (block_state::LOS_TAIL, block_flags::LOS_SECOND)
        );
        let regions = s.spaces.regions();
        for (at, pages) in [(a, 2), (b, 3), (c, 1)] {
            let block = regions.block_of(at).unwrap();
            assert_eq!(regions.run_pages(at, block), Some(pages));
        }
        // Two of one page share a block.
        let (_, d) = s.vector(VEC_1);
        let (_, e) = s.vector(VEC_1);
        assert_eq!(s.page(e), s.page(d) + 1);
        let block = regions.block_of(d).unwrap();
        assert_eq!(regions.block_of(e), Some(block));
        assert_eq!(regions.run_pages(d, block), Some(1));
        assert_eq!(regions.run_pages(e, block), Some(1));
        let large = s.spaces.large();
        assert_eq!((large.objects, large.pages, large.cached_pages), (5, 8, 0));
    }

    /// The entries tell where every live run starts and how long it is,
    /// whatever runs before, after and beside it were allocated and freed,
    /// and in what order: random runs over eight blocks, each step held to
    /// the runs that are live.
    #[test]
    fn the_entries_tell_every_live_run() {
        const BLOCKS: u32 = 8;
        let s = Space::new();
        let regions = s.spaces.regions();
        let first = s
            .spaces
            .take_blocks(BLOCKS, space_id::LOS, block_state::LOS_TAIL);
        let base = first.get() * PAGES_PER_BLOCK;
        let mut free = FreeRuns::default();
        free.insert(Run {
            page: base,
            pages: BLOCKS * PAGES_PER_BLOCK,
        });
        let mut live: Vec<Run> = Vec::new();
        let mut seed = 3u64;
        let mut below = |n: u64| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) % n
        };
        for _ in 0..if cfg!(miri) { 60 } else { 10_000 } {
            let run = if below(2) == 0 {
                free.take(1 + below(4) as u32)
            } else {
                None
            };
            if let Some(run) = run {
                regions.start_run(run);
                live.push(run);
            } else if !live.is_empty() {
                let run = live.swap_remove(below(live.len() as u64) as usize);
                regions.end_run(run);
                free.insert(run);
            }
            for page in base..base + BLOCKS * PAGES_PER_BLOCK {
                let at = regions.page_addr(page);
                let block = regions.block_of(at).unwrap();
                let want = live.iter().find(|run| run.page == page);
                assert_eq!(regions.run_pages(at, block), want.map(|run| run.pages));
            }
        }
    }

    /// An object is charged its own bytes, which L counts it by, not its
    /// pages'; and the blocks of its run are committed, their metadata with
    /// them.
    #[test]
    fn a_large_object_is_charged_its_own_bytes() {
        let s = Space::new();
        let before = s.l.refilled();
        let bytes = SMALL_MAX + GRANULE;
        s.alloc(bytes);
        assert_eq!(s.l.refilled() - before, bytes);
        assert_eq!(s.spaces.large().bytes, bytes as u64);
        assert_eq!(s.spaces.pool().committed_blocks(), 1);
        s.alloc(3 * BLOCK);
        assert_eq!(s.l.refilled() - before, bytes + 3 * BLOCK);
        assert_eq!(s.spaces.pool().committed_blocks(), 4);
        assert_eq!(
            s.spaces.pool().metadata_bytes(),
            4 * crate::space::blocks::METADATA_PER_BLOCK
        );
    }

    /// The smallest and largest objects of one page, each side of the
    /// small-object space's and the next page's bound.
    #[test]
    fn the_bounds_of_a_large_object() {
        let s = Space::new();
        s.alloc(SMALL_MAX);
        assert_eq!(s.spaces.large().objects, 0);
        s.alloc(SMALL_MAX + GRANULE);
        s.alloc(LARGE_PAGE);
        assert_eq!(s.spaces.large().pages, 2);
        s.alloc(LARGE_PAGE + GRANULE);
        assert_eq!(s.spaces.large().pages, 4);
    }

    /// Validation admits a word to a large object's start, with its kind and
    /// its extent, and refuses every other word to its pages: another
    /// granule, another page's start, another tag.
    #[test]
    fn validation_admits_only_the_start_of_a_run() {
        let s = Space::new();
        let regions = s.spaces.regions();
        let (v, at) = s.vector(2 * VEC_2);
        let span = regions.locate(&TABLE, v).unwrap();
        assert!(span.is_large());
        assert_eq!((span.start, span.kind), (at, Vector::KIND));
        let granules = Vector::LAYOUT.size_for(2 * VEC_2).unwrap() / GRANULE;
        assert_eq!(regions.granules_of(&TABLE, &span), granules as u32);
        let tag = Vector::LAYOUT.tag.bits();
        for off in [GRANULE, SMALL_MAX, LARGE_PAGE, BLOCK, BLOCK + LARGE_PAGE] {
            // What the header would be, so that only the entry refuses it.
            let inside = Address::new(at.get() + off);
            let header = regions.slot(at).load();
            regions.slot(inside).store(header);
            assert_eq!(
                s.locate(s.word(inside, tag)),
                Err(Refusal::Other),
                "{off} in"
            );
        }
        assert_eq!(
            s.locate(s.word(at, Str::LAYOUT.tag.bits())),
            Err(Refusal::Other)
        );
    }

    /// A header whose size is not one the run's pages were taken for is no
    /// object: 8 KiB or less, or ending before or past the run's last page.
    /// So a scan of what validation admits stays inside the run.
    #[test]
    fn validation_refuses_a_size_the_run_was_not_taken_for() {
        let s = Space::new();
        let regions = s.spaces.regions();
        let (v, at) = s.vector(VEC_2);
        let code = regions.slot(at).load().raw() & 0xFFFF;
        let header = |len: usize| Word::from_raw((len as u64) << 16 | code);
        let small = SMALL_MAX / 8 - 1;
        let refused = [0, small, VEC_1, 2 * VEC_2, (1 << 48) - 1];
        for len in refused {
            regions.slot(at).store(header(len));
            assert_eq!(s.locate(v), Err(Refusal::Other), "a length of {len}");
        }
        for len in [VEC_2, 2 * LARGE_PAGE / 8 - 1] {
            regions.slot(at).store(header(len));
            assert_eq!(s.locate(v), Ok(()), "a length of {len}");
        }
        // A one-page run, whose size 8 KiB bounds below.
        let (w, at) = s.vector(VEC_1);
        regions.slot(at).store(header(small));
        assert_eq!(s.locate(w), Err(Refusal::Other));
        regions.slot(at).store(header(small + 1));
        assert_eq!(s.locate(w), Ok(()));
    }

    /// The environment variable that tells [`allocate_past_the_end`] to
    /// allocate.
    #[cfg(unix)]
    const ABORT_CHILD: &str = "PATINA_LOS_TEST_ABORT";

    /// The child of the test below, which runs it by name in a process of
    /// its own. Run with the rest (`--include-ignored`) it has nothing to
    /// do.
    #[test]
    #[cfg(unix)]
    #[ignore = "the child process of the test of a request past the reservation"]
    fn allocate_past_the_end() {
        if let Some(bytes) = std::env::var_os(ABORT_CHILD) {
            let s = Space::new();
            s.alloc(bytes.to_str().unwrap().parse().unwrap());
            println!("allocated");
        }
    }

    /// A request the reservation cannot hold stops the process, with the
    /// diagnostic of any exhausted heap (T2-5 (a) on #1052), however large
    /// it is; one it can hold does not.
    #[test]
    #[cfg(unix)]
    #[cfg_attr(miri, ignore = "Miri cannot run a process")]
    fn a_request_past_the_reservation_stops_the_process() {
        use std::os::unix::process::ExitStatusExt;

        let path = concat!(module_path!(), "::allocate_past_the_end");
        let (_crate, name) = path.split_once("::").expect("a path in a crate");
        let run = |bytes: usize| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--ignored", "--nocapture"])
                .env(ABORT_CHILD, bytes.to_string())
                .output()
                .unwrap()
        };
        assert!(run(1 << 20).status.success());
        for bytes in [2 << 20, 1 << 40, usize::MAX - (GRANULE - 1)] {
            let output = run(bytes);
            assert_eq!(output.status.signal(), Some(libc::SIGABRT), "{output:?}");
        }
    }
}
