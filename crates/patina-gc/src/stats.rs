//! What a collector reports of its collections (`PRD/GC_PRD.md` §14's
//! `collect -> GcStats`, §15): moved here from core with the contract's
//! other types (5a.3, #1053). Core re-exports each at its old path
//! (`patina_core::GcStats` and `patina_core::heap::telemetry::PhaseTimes`).
//!
//! The counts are objects of every kind together; the four groups the arenas
//! had went at 5e.3 (#1057). `MarkRegion` reports its marking beside them, in
//! bytes and blocks (`MarkStats`), and by kind (`MarkRegion::last_marked_of`).

use std::time::Duration;

/// Cumulative collector statistics plus a snapshot of the last collection.
#[derive(Debug, Clone, Copy, Default)]
pub struct GcStats {
    /// Number of collections performed.
    pub collections: u64,
    /// Objects found live in the last collection.
    pub last_marked: usize,
    /// Objects reclaimed in the last collection, in a build that counts the
    /// objects it allocates: core's check builds and its census's. 0 in any
    /// other, where an allocation counts nothing (5e.4, #1057).
    pub last_swept: usize,
    /// Duration of the last collection in microseconds: its marking and
    /// sweep, without the work after it.
    pub last_pause_micros: u128,
    /// The phases of the last collection (#648); `after` is the drain's and
    /// the backend's, which the record adds
    /// (`GcController::finish_collection` in core).
    pub last_phases: PhaseTimes,
    /// The work the last collection did in its pause, counted.
    pub last_work: PauseWork,
    /// Whether the last collection was complete (`PRD/GC_PRD.md` §14's
    /// completeness obligation): it found every unreachable object, so it
    /// broke every ephemeron whose key was dead and queued every registered
    /// object that was unreachable. A minor is not (stage 7). `false`
    /// before the first collection; every collection so far is complete,
    /// since each marks the whole heap.
    pub complete: bool,
}

/// What one collection did in its pause, in counts that do not depend on the
/// machine (SS3, `PRD/GC_PRD.md` §17.1; 5e.5, #1057): a program whose live
/// data stays bounded must not see them grow.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PauseWork {
    /// The bytes of the objects it marked, each a whole number of granules.
    pub marked_bytes: u64,
    /// The words the root providers reported, a stack's live registers among
    /// them, whatever each held.
    pub root_words: u64,
    /// The blocks and the large objects it went over: what the slices after
    /// the last collection left of that one's sweep, a block once for each
    /// of its two walks; the blocks scanned again because the mark stack was
    /// full; and each large object, live or dead.
    pub blocks: u64,
}

/// The phases of one collection's pause.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhaseTimes {
    /// The root providers' `trace_roots`.
    pub roots: Duration,
    /// Marking from the roots, the walks of the
    /// structures shared off the heap that the roots reported among it:
    /// since 5a.3 (#1053) an environment a root provider reports is queued
    /// in `trace_roots` and walked here.
    pub mark: Duration,
    /// The ephemeron fixpoint, and breaking the ephemerons it left; in
    /// core's driver since 5a.12b (#609) the fixpoint runs inside `mark`, an
    /// ephemeron resolved when its key is marked, and this is the breaking
    /// alone. Until
    /// 4e.5 (#945) the fixpoint took the VM's continuation ids too, and a
    /// phase of its own, `prune`, followed: the providers' `sweep_weak`,
    /// which dropped the dead entries of the VM's weak continuation tables.
    pub weak: Duration,
    /// The heap's sweep.
    pub sweep: Duration,
    /// The work after the collection: the drain of its finalizers (#785),
    /// then the backend's (the VM's code release).
    pub after: Duration,
}

impl PhaseTimes {
    /// The pause: every phase.
    pub fn total(&self) -> Duration {
        self.roots + self.mark + self.weak + self.sweep + self.after
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No collection has run, so none was complete; the counts are zero.
    #[test]
    fn no_collection_is_complete_before_the_first() {
        let stats = GcStats::default();
        assert!(!stats.complete);
        assert_eq!(stats.collections, 0);
        assert_eq!(stats.last_marked, 0);
        assert_eq!(stats.last_phases.total(), Duration::ZERO);
    }
}
