//! A positive control's switch that reaches into the collector, compiled
//! only with the `test-support` feature, which only [dev-dependencies]
//! enable, and patina-vm's `test-support` feature, for `patina-tests`'
//! [dev-dependencies]. Resolver 2 keeps a dev-dependency's features out of
//! normal builds, so no build that ships has any of this. Without the feature each switch is a
//! constant, and the test that reads it folds away.

#[cfg(feature = "test-support")]
mod on {
    use std::cell::Cell;

    thread_local! {
        static SKIP_LINK_ENTRIES: Cell<bool> = const { Cell::new(false) };
    }

    /// The switch behind the control of the placeholders a link table
    /// keeps (#836, `patina_vm::test_support::SkipLinkEntries`, which turns
    /// it on): while it is on, a collection on this thread passes over
    /// every VM unit's link table its descriptors reach (#943), and with it
    /// the placeholders and weak read-through records nothing else marks.
    /// Thread-local, because the test harness runs tests in parallel and an
    /// interpreter runs on the thread that drives it.
    pub fn set_skip_link_entries(on: bool) {
        SKIP_LINK_ENTRIES.set(on);
    }

    /// Whether the switch is on.
    #[inline]
    pub(crate) fn skip_link_entries() -> bool {
        SKIP_LINK_ENTRIES.get()
    }
}

#[cfg(feature = "test-support")]
pub use on::set_skip_link_entries;
#[cfg(feature = "test-support")]
pub(crate) use on::skip_link_entries;

/// Whether a collection passes over the VM units' link tables: never.
#[cfg(not(feature = "test-support"))]
#[inline(always)]
pub(crate) fn skip_link_entries() -> bool {
    false
}
