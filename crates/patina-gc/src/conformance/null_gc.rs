//! `NullGc`, the suite's collector that frees nothing (`PRD/GC_PRD.md`
//! §14; 5a.8 on #1053): it retires every buffer it is lent, runs each step
//! of the epilogue as an empty one, and reports no collection complete, so
//! it keeps every object, breaks no ephemeron and queues nothing. It is
//! sound and never complete: the suite's soundness checks bind it, and its
//! completeness checks, which a complete collection alone answers to, do
//! not.

use super::{Outcome, UnderTest};
use crate::collector::MutatorSet;
use crate::collector::WeakRegistry;
use crate::mark_region::STEPS;
use crate::reservation::Reservation;
use crate::roots::Roots;
use crate::space::sos::Spaces;
use crate::test_model::TestModel;
use crate::weak::test_table::TestHosts;
use crate::word::Word;

/// A collector that frees nothing.
pub(crate) struct NullGc {
    spaces: Spaces,
}

impl UnderTest for NullGc {
    const COMPLETES: bool = false;
    const LINEAR: bool = true;
    const MARKS: bool = false;

    fn with_reservation(reservation: Reservation) -> Self {
        Self {
            spaces: Spaces::new(reservation).expect("a block"),
        }
    }

    fn spaces(&self) -> &Spaces {
        &self.spaces
    }

    fn collect(
        &mut self,
        mutators: &mut MutatorSet,
        roots: &Roots<'_, TestModel>,
        _: &mut WeakRegistry,
        _: &mut TestHosts,
    ) -> Outcome {
        assert!(roots.ready());
        // Clause 4: every buffer retired, though nothing is freed.
        for mutator in mutators.mutators() {
            let (buf, l) = self.spaces.local(mutator);
            self.spaces.retire(buf, l);
        }
        Outcome {
            complete: false,
            steps: STEPS.to_vec(),
            ephemeron_work: None,
        }
    }

    fn kept(&self, _: Word) -> bool {
        true
    }
}
