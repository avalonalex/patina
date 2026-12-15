//! What a collector reports of its collections (`PRD/GC_PRD.md` §14's
//! `collect -> GcStats`, §15): moved here from core with the contract's
//! other types (5a.3, #1053). Core re-exports each at its old path
//! (`patina_core::GcStats`, `patina_core::ArenaCounts` and
//! `patina_core::heap::telemetry::PhaseTimes`).
//!
//! The counts are still the arenas': slots found live and slots reclaimed.
//! The record is reshaped with the first collector that implements the
//! contract, which reports blocks and bytes (§15's fold at 5a.12c); until
//! then 5a.6's `MarkRegion` reports its marking beside it, in
//! `MarkStats`.

use std::time::Duration;

/// Per-arena slot counts.
#[derive(Debug, Clone, Copy, Default)]
pub struct ArenaCounts {
    pub pairs: usize,
    pub vectors: usize,
    pub strings: usize,
    pub objects: usize,
}

impl ArenaCounts {
    pub fn total(&self) -> usize {
        self.pairs + self.vectors + self.strings + self.objects
    }
}

/// Cumulative collector statistics plus a snapshot of the last collection.
#[derive(Debug, Clone, Copy, Default)]
pub struct GcStats {
    /// Number of collections performed.
    pub collections: u64,
    /// Slots found live in the last collection.
    pub last_marked: ArenaCounts,
    /// Slots reclaimed in the last collection.
    pub last_swept: ArenaCounts,
    /// Duration of the last collection in microseconds: its marking and
    /// sweep, without the work after it.
    pub last_pause_micros: u128,
    /// The phases of the last collection (#648); `after` is the drain's and
    /// the backend's, which the record adds
    /// (`GcController::finish_collection` in core).
    pub last_phases: PhaseTimes,
    /// Whether the last collection was complete (`PRD/GC_PRD.md` §14's
    /// completeness obligation): it found every unreachable object, so it
    /// broke every ephemeron whose key was dead and queued every registered
    /// object that was unreachable. A minor is not (stage 7). `false`
    /// before the first collection; every collection the arenas run is
    /// complete, since each marks the whole heap.
    pub complete: bool,
}

/// The phases of one collection's pause.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PhaseTimes {
    /// The root providers' `trace_roots`.
    pub roots: Duration,
    /// Marking from the roots (`GcVisitor::drain`), the walks of the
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
        assert_eq!(stats.last_marked.total(), 0);
        assert_eq!(stats.last_phases.total(), Duration::ZERO);
    }
}
