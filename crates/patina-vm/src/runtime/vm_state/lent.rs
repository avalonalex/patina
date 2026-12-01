//! The driver a stub frame's load instruction lends to the load it starts
//! (4e.8b, #948; Q3 on #782).
//!
//! Every nested loop runs with no driver under a `NoGcScope`, and collects
//! nothing, for good, with one exception: the loops of a library's load that
//! a load stub's `LoadLibraryAtCall` started, at dispatch level, with the
//! stub frame on top, suspended at a pc whose map keeps its every register,
//! and every frame beneath it at a call's return pc. That instruction lends
//! the dispatching loop's driver to the load as a [`LentDriver`], which only
//! [`lend_for_load`] makes, and which goes back to the dispatching loop
//! however the load ends. The load's body loops run with it
//! (`LoopDriver::Lent`), and so may collect; a loop the body enters any other
//! way has none, as before.
//!
//! What every Rust frame between the dispatching loop and the lent loop holds
//! across a collection, and what keeps each value, is `docs/GC_DESIGN.md` §7,
//! "Loads at a call".

use patina_core::{GC_CHECK, GcDriver};

use super::VmState;
use crate::runtime::control::{LOAD_STUB_LOAD_PC, resume_step};

/// The driver of a dispatching loop, lent by a load stub's
/// `LoadLibraryAtCall` to the loads it starts, for their body loops
/// (`LoopDriver::Lent`) and for the collections the machine's loader asks
/// for between them. Made only by [`lend_for_load`], whose closure is handed
/// it by a borrow it cannot keep; not `Clone`, since the capability is
/// unique. Empty while a lent loop holds the driver on `VmState::driver`.
pub(crate) struct LentDriver {
    driver: Option<GcDriver>,
}

impl LentDriver {
    /// The driver, for a lent loop to install (`run_loop_until_outcome`).
    /// Panics if a loop already holds it: lent loops nest only through a
    /// fresh lend, which takes the driver from `VmState::driver`.
    pub(in crate::runtime) fn take(&mut self) -> GcDriver {
        self.driver
            .take()
            .expect("a lent driver is installed by one loop at a time")
    }

    /// The driver back from the lent loop that installed it.
    pub(in crate::runtime) fn give_back(&mut self, driver: GcDriver) {
        debug_assert!(self.driver.is_none(), "a lent driver given back twice");
        self.driver = Some(driver);
    }

    /// The driver, for a collection the loader asks for outside any loop (a
    /// read that ran out of descriptors, #783).
    pub(in crate::runtime) fn driver_mut(&mut self) -> &mut GcDriver {
        self.driver
            .as_mut()
            .expect("a lent driver is out only while a loop runs")
    }
}

/// Lend the dispatching loop's driver to the load `f` runs: the one way a
/// [`LentDriver`] is made, called only by `load_at_call`, the
/// `LoadLibraryAtCall` instruction of the load stub's frame at `base`
/// (`reentry_lint_control.rs` holds it to that one call).
///
/// `f` is handed `None` where the dispatching loop has no driver, a nested
/// loop's, beneath whose `NoGcScope` the load stays deferred, as every load
/// did until 4e.8b; otherwise the driver, which comes back to
/// `VmState::driver` when `f` returns, whatever it returns. A panic drops it,
/// which gives it back to the carrier.
///
/// In a check build ([`GC_CHECK`]) it asserts what makes the lend sound
/// before it lends: the stub frame on top at `base`, suspended at the pc
/// past its load instruction, whose map keeps every register; nothing in
/// the machine's Rust-held buffers (`scratch_args`, a parked escape or
/// transfer); no `AssertNoGc` window open; and the dispatching loop's running
/// code the stub's, which `VmState::resume_codes` roots for the machine's
/// life. It does not assert depth 0: beneath a `NoGcScope` the collection
/// itself refuses to run.
pub(in crate::runtime) fn lend_for_load<R>(
    state: &mut VmState,
    base: usize,
    f: impl FnOnce(&mut VmState, Option<&mut LentDriver>) -> R,
) -> R {
    let Some(driver) = state.driver.take() else {
        return f(state, None);
    };
    if GC_CHECK {
        assert_lendable(state, base);
    }
    let mut lent = LentDriver {
        driver: Some(driver),
    };
    let result = f(state, Some(&mut lent));
    let driver = lent
        .driver
        .take()
        .expect("the lent driver comes back before the instruction ends");
    state.driver = Some(driver);
    result
}

/// Whether [`lend_for_load`] would lend a driver here: whether the
/// dispatching loop holds one.
pub(in crate::runtime) fn would_lend(state: &VmState) -> bool {
    state.driver.is_some()
}

/// The load stub's descriptor, which the lend's assertions and the lent
/// loop's compare with.
pub(in crate::runtime) fn load_stub_desc(state: &VmState) -> Option<patina_core::TaggedValue> {
    state.resume_codes[resume_step::LOAD]
}

/// [`lend_for_load`]'s check-build assertions.
#[cold]
#[inline(never)]
fn assert_lendable(state: &VmState, base: usize) {
    let load = load_stub_desc(state);
    let top = state.execution.top_frame();
    let (desc, pc, top_base) = top
        .as_ref()
        .map(|f| (Some(f.desc), f.pc, f.register_base))
        .unwrap_or((None, 0, usize::MAX));
    assert!(
        load.is_some() && desc == load && top_base == base,
        "a driver is lent only by the load stub's frame on top (#948)"
    );
    assert_eq!(
        pc, LOAD_STUB_LOAD_PC,
        "a driver is lent only from the pc past the load instruction (#948)"
    );
    let code = state
        .code_ref(desc.expect("asserted above"))
        .expect("the load stub's code");
    let kept = code
        .register_roots
        .as_ref()
        .and_then(|maps| maps.at(pc))
        .and_then(|map| map.first().copied())
        .unwrap_or(0);
    let all = (1u64 << resume_step::NUM_REGS) - 1;
    assert_eq!(
        kept & all,
        all,
        "the load stub's map at its load keeps every register (#948)"
    );
    assert!(
        state.scratch_args.is_empty() && state.pending_escape.is_none() && !state.pending_transfer,
        "a driver is lent with nothing held in the machine's Rust buffers (#948)"
    );
    state.assert_no_gc.assert_none_open();
    assert_eq!(
        Some(state.execution.running()),
        load,
        "the dispatching loop's running code is the load stub's (#948)"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lend's check-build assertion (#948): a driver lent where the top
    /// frame is not the load stub's, here with no frame at all, panics
    /// before `f` runs. The load stub's map at its load instruction is
    /// `stub_map_tests::every_stub_keeps_every_register_at_every_pc`'s. A
    /// debug build is a check build; a plain release one asserts nothing.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "a driver is lent only by the load stub's frame on top")]
    fn a_lend_from_another_frame_panics_in_a_check_build() {
        let mut state = VmState::on_a_fresh_heap();
        state.driver = GcDriver::acquire(&state.heap);
        assert!(state.driver.is_some(), "a fresh heap's driver is free");
        lend_for_load(&mut state, 0, |_, _| unreachable!("the lend refused"));
    }

    /// With no driver, as in a nested loop, nothing is lent and nothing is
    /// asserted: the load stays deferred beneath that loop's scope.
    #[test]
    fn a_dispatching_loop_with_no_driver_lends_none() {
        let mut state = VmState::on_a_fresh_heap();
        let lent = lend_for_load(&mut state, 0, |_, lent| lent.is_some());
        assert!(!lent);
    }
}
