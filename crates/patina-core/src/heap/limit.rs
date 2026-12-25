//! The heap's limit (5e.7, #1057; `PRD/GC_PRD.md` §17.3): the most a heap
//! may hold, 4 GiB unless `HeapConfig::max_heap`, `--heap-max` or
//! `PATINA_HEAP_MAX` sets another.
//!
//! **What it counts** ([`Heap::held_bytes`]): the blocks that hold memory,
//! their metadata, and the external bytes. Not the VM's stack, which has a
//! cap of its own, nor the calls the tree-walker has pending, which nothing
//! counts (ruling 6 on #782).
//!
//! **How a heap keeps to it.** A collection is posted a [`RESERVE`] short of
//! the limit, which is what the program may allocate before the safe point
//! that runs it. Three things post it. The byte trigger is held to what the
//! limit leaves above L ([`Heap::within_limit`]): near the limit a heap
//! collects more often. Since a block can hold more memory than objects, a
//! refill that finds the heap has taken another block looks at what it holds
//! now ([`Heap::note_growth`]). And since the heap keeps free blocks, what is
//! charged outside it can bring the two there with less than that allocated
//! (`SharedCounts::take_external_room`): the collection it posts gives those
//! blocks' memory back ([`Heap::check_limit`]).
//!
//! **Where it cannot**, the process stops with a message that names the
//! limit: where what it holds is past the limit once every free block's
//! memory has been given back, at a refill or a collection's end; and after
//! a collection that leaves the program less than a 64th of the limit to
//! allocate in, which would otherwise collect again and again for next to
//! nothing. A request too large for the reserve is not yet retried after a
//! collection (5e.8), and nothing is raised that a program could catch
//! (5e.9).

use super::Heap;
use super::account::GcThreshold;
use super::budget::MemoryLimits;
use super::config::HeapConfig;
use patina_gc::space::blocks::{BLOCK, METADATA_PER_BLOCK};
use patina_gc::space::sos::Spaces;

/// What is kept of the limit for the allocation between a collection's post
/// and its safe point: 64 MiB, or a 16th of a limit under 1 GiB. One call of
/// a primitive has no safe point in it, and may make a list of millions.
const RESERVE: usize = 64 << 20;

/// The collections' worth of allocation a heap may hold at once. A check
/// build keeps what a collection freed out of reuse for two more (5b.1,
/// #1054).
const HELD_OVER: usize = if super::GC_CHECK { 3 } else { 1 };

/// The data bytes a block's metadata takes one byte beside.
const DATA_PER_METADATA: usize = BLOCK / METADATA_PER_BLOCK;

/// A heap's limit, set when it is made.
#[derive(Clone, Copy, Debug)]
pub(super) struct Limit {
    bytes: usize,
    /// [`MemoryLimits::memory_budget`], for `(gc-stats)`.
    budget: Option<usize>,
}

impl Limit {
    /// No limit: an account's before its heap has set its own.
    pub(super) const NONE: Self = Self {
        bytes: usize::MAX,
        budget: None,
    };

    /// The limit `config` asks for on a machine of `limits`, held to what
    /// the reservation of `spaces` can hold: the system may have granted
    /// less than was asked.
    pub(super) fn new(config: &HeapConfig, limits: &MemoryLimits, spaces: &Spaces) -> Self {
        let bytes = |size: u64| usize::try_from(size).unwrap_or(usize::MAX);
        let holds = spaces.regions().blocks() as usize * (BLOCK + METADATA_PER_BLOCK);
        Self {
            bytes: bytes(config.heap_limit_in(limits)).min(holds),
            budget: limits.memory_budget().map(bytes),
        }
    }

    /// Where a collection is posted.
    fn posted_at(self) -> usize {
        self.bytes - RESERVE.min(self.bytes / 16)
    }
}

impl Heap {
    /// The heap's limit in bytes: `(gc-stats)`'s `heap-limit`.
    pub fn heap_limit(&self) -> usize {
        self.account.shared.limit.get().bytes
    }

    /// The memory the process may use, as the heap read it when it was made
    /// ([`MemoryLimits::memory_budget`]): `(gc-stats)`'s `memory-budget`.
    pub fn memory_budget(&self) -> Option<usize> {
        self.account.shared.limit.get().budget
    }

    /// What the limit counts, now.
    fn held_bytes(&self) -> usize {
        self.footprint().saturating_add(self.metadata_bytes())
    }

    /// What the limit leaves to allocate before the next collection must be
    /// posted, as the collection just run found the heap: with L in as few
    /// blocks as hold it, since the free room in the others is allocated in
    /// before the heap grows.
    fn room_above_live(&self) -> usize {
        let live = self.live_bytes();
        let in_blocks = live.saturating_sub(self.external_bytes());
        let needed = live.saturating_add(in_blocks / DATA_PER_METADATA);
        let room = self.account.shared.limit.get().posted_at();
        let room = room.saturating_sub(needed);
        room - room / DATA_PER_METADATA
    }

    /// `threshold`, its byte trigger no further off than the limit leaves
    /// room for. Only right after a collection.
    pub(super) fn within_limit(&self, threshold: GcThreshold) -> GcThreshold {
        if threshold.bytes == usize::MAX {
            return threshold;
        }
        GcThreshold {
            bytes: threshold.bytes.min(self.room_above_live() / HELD_OVER),
            ..threshold
        }
    }

    /// A refill's look at whether the heap has taken a block since the last
    /// refill: only then can it have come nearer its limit with no bytes
    /// charged for it. An object's memory is not written yet, so a heap past
    /// its limit stops here before it takes the pages.
    #[inline]
    pub(super) fn note_growth(&self) {
        let Some(region) = self.region.as_ref() else {
            return;
        };
        let blocks = region.spaces().pool().committed_blocks();
        if blocks > self.account.shared.blocks_seen.replace(blocks) {
            self.grew();
        }
    }

    /// [`Self::note_growth`], of a heap that has taken a block.
    #[cold]
    #[inline(never)]
    fn grew(&self) {
        self.keep_to_limit();
        // Not where nothing collects unasked, as under `PATINA_GC=0`: such a
        // heap grows to its limit.
        if self.near_limit() && self.gc_threshold() != GcThreshold::NEVER {
            self.raise_pending();
        }
    }

    /// Where the heap holds more than its limit, or what is held outside it
    /// posted a collection since the last look, give back the memory of its
    /// free blocks, and stop the process if it still holds more.
    fn keep_to_limit(&self) {
        let shared = &self.account.shared;
        let limits = shared.limit.get();
        let limit = limits.bytes;
        if shared.external_over.take() || self.held_bytes() > limit {
            self.sweep_timed(|region| {
                region.sweep_now(0);
                false
            });
        }
        let held = self.held_bytes();
        if held > limit {
            stop(Full::Holds { held }, limit);
        }
        // Up to where a collection is posted, or to the limit for a heap so
        // scattered that it is past that: not one for every charge.
        let up_to = match limits.posted_at() {
            posted_at if held <= posted_at => posted_at,
            _ => limit,
        };
        shared.external_room.set(match self.gc_threshold() {
            GcThreshold::NEVER => isize::MAX,
            _ => (up_to - held) as isize,
        });
    }

    /// Whether a collection is due for the limit's sake, for the reason the
    /// log gives.
    pub(super) fn near_limit(&self) -> bool {
        self.held_bytes() > self.account.shared.limit.get().posted_at()
    }

    /// The end of a collection: stop the process if it found too much live
    /// for the limit, and keep to it otherwise.
    pub(super) fn check_limit(&self) {
        let limit = self.account.shared.limit.get().bytes;
        if self.room_above_live() < limit / 64 {
            let live = self.live_bytes();
            stop(Full::Live { live }, limit);
        }
        self.keep_to_limit();
    }
}

/// Why a heap is full.
enum Full {
    /// It holds more than its limit.
    Holds { held: usize },
    /// A collection found too much live.
    Live { live: usize },
}

/// Stop the process with one line on stderr. An abort and not a panic, for
/// the reasons `Reservation::ensure_within` gives, whose end of the heap this
/// one comes before; it skips the exit flush of the open file ports, as that
/// does (5e.8 writes them out).
#[cold]
#[inline(never)]
fn stop(why: Full, limit: usize) -> ! {
    use std::io::Write as _;
    let what = match why {
        Full::Holds { held } => format!("it needs {held} bytes"),
        Full::Live { live } => format!("{live} bytes of it are in use after a collection"),
    };
    let _ = writeln!(
        std::io::stderr(),
        "patina: the heap is full: {what}, and its limit is {limit} \
         (--heap-max or PATINA_HEAP_MAX sets another)"
    );
    std::process::abort()
}

// The limits under test are far under the reservation a heap gets here, and
// over the one it gets under Miri.
#[cfg(all(test, not(miri)))]
mod tests {
    use super::*;
    use crate::TaggedValue;
    use crate::heap::gc::{GcController, GcMode};
    use crate::heap::telemetry::CollectReason;
    use crate::heap::{SharedHeap, new_shared_heap_with};
    use std::cell::RefCell;
    use std::time::Duration;

    const MIB: usize = 1 << 20;

    /// A heap of `mib` MiB and its controller, wired up as a backend's are.
    fn limited(mib: u64, mode: GcMode) -> (SharedHeap, RefCell<GcController>) {
        let shared = new_shared_heap_with(HeapConfig::new().max_heap(mib << 20));
        let gc = RefCell::new(GcController::new(mode));
        shared
            .borrow()
            .set_gc_threshold(gc.borrow().current_threshold());
        (shared, gc)
    }

    /// Collect with nothing rooted but what the heap holds itself, and
    /// answer what brought it, as the machine and the log have it.
    fn collect(shared: &SharedHeap, gc: &RefCell<GcController>) -> CollectReason {
        gc.borrow_mut().collect(&mut shared.borrow_mut(), &[], None);
        let reason = shared.borrow().telemetry.with(|telemetry| {
            let record = telemetry.unfinished.as_ref();
            record.expect("the collection just run").reason
        });
        GcController::finish_collection(gc, shared, Duration::ZERO);
        reason
    }

    /// Pairs, in blocks of their own, until a collection is posted.
    fn pairs_until_posted(heap: &Heap) {
        while !heap.mutator().gc_posted() {
            heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        }
    }

    #[test]
    fn a_heap_has_the_limit_its_configuration_gives() {
        assert_eq!(limited(32, GcMode::On).0.borrow().heap_limit(), 32 * MIB);
        assert_eq!(limited(1, GcMode::On).0.borrow().heap_limit(), 16 * MIB);
        let limits = MemoryLimits::detect();
        let heap = Heap::new();
        assert_eq!(
            heap.memory_budget(),
            limits.memory_budget().map(|b| b as usize)
        );
        // A reservation too small for the default, as in a small address
        // space, cuts the limit too.
        let default = limits.default_heap_limit();
        if limits.heap_reservation_bytes() >= limits.heap_reservation_for(default) {
            assert_eq!(heap.heap_limit() as u64, limits.default_heap_limit());
        }
    }

    /// A heap with 30 MiB live collects at 2L more, 60 MiB, unless its limit
    /// leaves less: 64 MiB leaves 30, less the metadata of blocks to hold it.
    #[test]
    fn the_byte_trigger_is_held_to_what_the_limit_leaves() {
        for (mib, expected) in [(1024, None), (64, Some(27 * MIB..=28 * MIB))] {
            let (shared, gc) = limited(mib, GcMode::On);
            let kept = shared.borrow().external_bytes_handle();
            kept.charge(30 * MIB);
            collect(&shared, &gc);
            let heap = shared.borrow();
            let live = heap.live_bytes();
            assert!(live >= 30 * MIB);
            let trigger = heap.gc_threshold().bytes;
            match expected {
                Some(range) => assert!(range.contains(&(trigger * HELD_OVER)), "{trigger}"),
                None => assert_eq!(trigger, 2 * live),
            }
            kept.release(30 * MIB);
        }
    }

    /// A heap that comes near its limit before its byte trigger posts a
    /// collection, and has the reserve left when it does. One that never
    /// collects unasked is let grow to the limit.
    #[test]
    fn a_heap_that_grows_near_its_limit_posts_a_collection() {
        let (shared, gc) = limited(32, GcMode::On);
        let late = GcThreshold::bytes(60 * MIB);
        shared.borrow().set_gc_threshold(late);
        pairs_until_posted(&shared.borrow());
        let held = shared.borrow().held_bytes();
        assert!((30 * MIB..=30 * MIB + 2 * BLOCK).contains(&held), "{held}");
        // Past there, what is held outside may still take it to the limit.
        let room = shared.borrow().account.shared.external_room.get();
        assert_eq!(room, (32 * MIB - held) as isize);
        assert_eq!(collect(&shared, &gc), CollectReason::Limit);
        assert!(!shared.borrow().mutator().gc_posted());

        let (shared, _) = limited(32, GcMode::Off);
        let heap = shared.borrow();
        while heap.held_bytes() <= 31 * MIB {
            heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        }
        assert!(!heap.mutator().gc_posted());
    }

    /// Every charge of what is held outside the heap posts a collection
    /// where it brings the heap within the reserve of its limit, and a
    /// release makes room.
    #[test]
    fn what_is_held_outside_posts_a_collection_near_the_limit() {
        type Charge = fn(&Heap, usize);
        let charges: [(&str, Charge); 3] = [
            ("external bytes", |heap, bytes| {
                heap.charge_external_bytes(bytes)
            }),
            ("a captured frame", Heap::note_frames),
            ("a frame's growth", |heap, bytes| {
                heap.external_bytes_handle().charge_frame_growth(bytes);
            }),
        ];
        for (name, charge) in charges {
            let (shared, _) = limited(32, GcMode::On);
            let heap = shared.borrow();
            heap.set_gc_threshold(GcThreshold::bytes(60 * MIB));
            // The first block, at which the heap looks what it holds.
            heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
            let room = 30 * MIB - heap.held_bytes();
            heap.charge_external_bytes(MIB);
            heap.release_external_bytes(MIB);
            charge(&heap, room);
            assert!(!heap.mutator().gc_posted(), "{name}");
            charge(&heap, 1);
            assert!(heap.mutator().gc_posted(), "{name}");
        }
    }

    /// What is held outside the heap can bring the two to the limit while
    /// the heap keeps blocks that a collection emptied: the collection it
    /// posts gives them back, though what brought it was dead by then. A
    /// heap past where one is posted has the reserve still.
    #[test]
    fn external_bytes_near_the_limit_take_the_free_blocks() {
        let (shared, gc) = limited(32, GcMode::On);
        shared
            .borrow()
            .set_gc_threshold(GcThreshold::bytes(60 * MIB));
        pairs_until_posted(&shared.borrow());
        // A check build frees what it freed two collections later.
        for _ in 0..3 {
            collect(&shared, &gc);
        }
        let external = shared.borrow().external_bytes_handle();
        let committed = shared.borrow().committed_bytes();
        assert!(committed > 24 * MIB, "blocks kept: {committed}");
        shared
            .borrow()
            .set_gc_threshold(GcThreshold::bytes(60 * MIB));
        let mut charged = 0;
        while !shared.borrow().mutator().gc_posted() {
            external.charge(64 << 10);
            charged += 64 << 10;
            assert!(shared.borrow().held_bytes() <= 32 * MIB + (64 << 10));
        }
        assert!(charged < 8 * MIB, "{charged}");
        external.release(charged);
        collect(&shared, &gc);
        let committed = shared.borrow().committed_bytes();
        assert!(committed < 2 * MIB, "{committed}");
    }
}
