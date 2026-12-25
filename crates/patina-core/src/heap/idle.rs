//! When a program that starts to wait is collected for (5e.6, #1057;
//! `PRD/GC_PRD.md` §17.1, SD7: the owner's ruling of 2026-12-25).
//!
//! A program that drops its data and then waits allocates nothing, so no
//! trigger comes to find the drop, and the memory stays its for as long as
//! the wait lasts. So where one is about to wait, at the REPL's prompt, in a
//! read of standard input that has nothing to read, or where the program or
//! its host says so (`(notify-idle)`, `Backend::notify_idle`), the heap runs
//! one collection first, an **idle** one, if its footprint is over
//! [`WORTH`] and the back-off lets it ([`Backoff`]).
//!
//! It is a major like any other, but that all of its sweep runs before the
//! wait, and that a block goes back to the system though one major alone
//! found it empty (`Heap::finish_idle`). It says nothing of how the trigger
//! paces, so it neither raises nor ends the pacing's boost
//! (`GcController::collect`).

use super::Heap;
use std::sync::OnceLock;

/// The footprint, in bytes, that an idle collection starts at, and the least
/// return that is worth one.
const WORTH: usize = 64 << 20;

/// How often a wait may bring an idle collection. After each, a number of
/// paced majors must come before the next: 1, and twice as many again each
/// time one returns less than [`WORTH`], or than a quarter of the footprint
/// it found. So over P paced majors a program whose live bytes never fall
/// pays for at most log₂ P + 1 of them.
///
/// The number is 1 again once an idle collection returns that much, or once
/// a paced major finds half as much again live as there was when the number
/// last doubled: that heap has grown since, and may have more to give back.
#[derive(Clone, Copy, Debug)]
pub(super) struct Backoff {
    /// The paced majors between an idle collection and the next.
    every: u32,
    /// Those still to come.
    left: u32,
    /// L when `every` last doubled.
    doubled_at: usize,
    /// A primitive was told to have an idle collection run first
    /// ([`Heap::idle_first`]), and is still to be called again.
    asked: bool,
}

impl Backoff {
    pub(super) const START: Self = Self {
        every: 1,
        left: 0,
        doubled_at: 0,
        asked: false,
    };

    /// A paced major found `live` bytes live.
    pub(super) fn paced(&mut self, live: usize) {
        if self.every > 1 && live > self.doubled_at.saturating_add(self.doubled_at / 2) {
            self.every = 1;
            self.left = self.left.min(1);
        }
        self.left = self.left.saturating_sub(1);
    }

    /// An idle collection took the footprint from `before` to `after`, and
    /// found `live` bytes live.
    pub(super) fn ran(&mut self, before: usize, after: usize, live: usize) {
        if before.saturating_sub(after) >= WORTH.max(before / 4) {
            self.every = 1;
        } else {
            self.every = self.every.saturating_mul(2);
            self.doubled_at = live;
        }
        self.left = self.every;
    }
}

/// Whether `PATINA_DETERMINISTIC=1` asks for collections that depend on
/// nothing outside the program: whether a read finds anything to read
/// depends on when a writer's bytes arrive, so none collects then.
pub(super) fn deterministic() -> bool {
    static ASKED: OnceLock<bool> = OnceLock::new();
    *ASKED.get_or_init(|| match std::env::var("PATINA_DETERMINISTIC").as_deref() {
        Ok("1") => true,
        Ok("" | "0") | Err(std::env::VarError::NotPresent) => false,
        Ok(other) => panic!("PATINA_DETERMINISTIC={other}: the values are `1`, and `0` or unset"),
        Err(e) => panic!("PATINA_DETERMINISTIC: {e}"),
    })
}

impl Heap {
    /// The memory the heap holds (`PRD/GC_PRD.md` §17): what its objects
    /// have, and what is held outside it for them.
    pub(super) fn footprint(&self) -> usize {
        self.committed_bytes().saturating_add(self.external_bytes())
    }

    /// Whether a wait that starts now should collect first. The modes that
    /// count polls (`PATINA_GC_STRESS`, zeal) say yes to every wait, so that
    /// their lanes try the point; the ones that never collect unasked say
    /// no.
    pub(super) fn idle_due(&self) -> bool {
        let threshold = self.gc_threshold();
        threshold.polls != usize::MAX
            || threshold.bytes != usize::MAX
                && self.account.shared.idle.get().left == 0
                && self.footprint() > WORTH
    }

    /// Whether a primitive's call should have an idle collection first, if
    /// `waits` says that a wait begins there. Said once: the call the machine
    /// makes again after the collection is told no.
    pub(super) fn idle_first(&self, waits: impl FnOnce() -> bool) -> bool {
        let shared = &self.account.shared;
        let mut idle = shared.idle.get();
        idle.asked = !idle.asked
            && self.mutator().driver_out()
            && self.mutator().no_gc_depth() == 0
            && self.idle_due()
            && waits();
        shared.idle.set(idle);
        idle.asked
    }

    /// The end of an idle collection that started at a footprint of
    /// `before`: the rest of its sweep, its empty blocks given back at once
    /// but for what the program may allocate before the next collection
    /// ([`Heap::empty_bytes_kept`]), and what came of it noted for the
    /// back-off.
    ///
    /// `target` is that allocation, without the pacing's boost: the trigger
    /// keeps it, since an idle collection says nothing of how it paces, but
    /// a program that grew to its peak and dropped it would hold half as
    /// much memory again for as long as it waits.
    pub(super) fn finish_idle(&self, before: usize, target: usize) {
        self.sweep_timed(|region| {
            region.sweep_now(self.empty_bytes_kept(target));
            false
        });
        let mut idle = self.account.shared.idle.get();
        idle.ran(before, self.footprint(), self.live_bytes());
        self.account.shared.idle.set(idle);
    }

    /// A paced major's part of the back-off.
    pub(super) fn note_paced(&self) {
        let mut idle = self.account.shared.idle.get();
        idle.paced(self.live_bytes());
        self.account.shared.idle.set(idle);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: usize = 1 << 20;

    /// The paced majors, each finding `live` bytes live, until the next idle
    /// collection may run.
    fn paced_until_due(idle: &mut Backoff, live: usize) -> u32 {
        let mut majors = 0;
        while idle.left != 0 {
            idle.paced(live);
            majors += 1;
        }
        majors
    }

    /// Each idle collection that returns too little doubles the paced majors
    /// before the next; one that returns enough starts the count again.
    #[test]
    fn a_useless_idle_collection_doubles_the_wait_for_the_next() {
        let mut idle = Backoff::START;
        assert_eq!(idle.left, 0, "the first wait may collect");
        let live = 100 * MIB;
        for expected in [2, 4, 8, 16] {
            idle.ran(300 * MIB, 299 * MIB, live);
            assert_eq!(paced_until_due(&mut idle, live), expected);
        }
        idle.ran(300 * MIB, 200 * MIB, live);
        assert_eq!(paced_until_due(&mut idle, live), 1);
        idle.ran(300 * MIB, 300 * MIB, live);
        assert_eq!(paced_until_due(&mut idle, live), 2);
    }

    /// What is worth it: 64 MiB, and a quarter of a footprint over 256 MiB.
    #[test]
    fn a_return_is_judged_against_the_footprint() {
        let every = |before: usize, returned: usize| {
            let mut idle = Backoff {
                every: 8,
                ..Backoff::START
            };
            idle.ran(before, before - returned, MIB);
            idle.every
        };
        assert_eq!(every(100 * MIB, 64 * MIB), 1);
        assert_eq!(every(100 * MIB, 64 * MIB - 1), 16);
        assert_eq!(every(1024 * MIB, 256 * MIB), 1);
        assert_eq!(every(1024 * MIB, 256 * MIB - 1), 16);
    }

    /// A heap that grows by more than half since the number last doubled
    /// may collect at the next wait after one paced major.
    #[test]
    fn a_heap_that_has_grown_starts_the_count_again() {
        let mut idle = Backoff {
            every: 16,
            ..Backoff::START
        };
        idle.ran(300 * MIB, 300 * MIB, 100 * MIB);
        idle.paced(150 * MIB);
        assert_eq!(
            (idle.every, idle.left),
            (32, 31),
            "half as much again is not over it"
        );
        idle.paced(150 * MIB + 1);
        assert_eq!((idle.every, idle.left), (1, 0));
    }

    /// Over P paced majors a heap that never shrinks pays for at most
    /// log₂ P + 1 idle collections, however often it waits.
    #[test]
    fn a_heap_that_never_shrinks_pays_a_logarithm() {
        let mut idle = Backoff::START;
        let mut ran = 0;
        for paced in 1..=5000u32 {
            if idle.left == 0 {
                idle.ran(300 * MIB, 300 * MIB, 100 * MIB);
                ran += 1;
            }
            assert!(ran <= paced.ilog2() + 1, "{ran} by the major {paced}");
            idle.paced(100 * MIB);
        }
        assert_eq!(ran, 12);
    }
}
