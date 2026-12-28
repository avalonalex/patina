//! Test-only hooks into the VM, compiled only with the `test-support`
//! feature, which only `patina-tests`' [dev-dependencies] enable. Resolver 2
//! keeps a dev-dependency's features out of normal builds, so no build that
//! ships has any of this. Each hook but the last is a switch per test
//! thread, which a check build's positive control turns on to make the
//! machine do what the check exists to catch; the last does it on a machine
//! of its own.

use std::cell::Cell;

thread_local! {
    static DROP_HIGHEST_LIVE: Cell<bool> = const { Cell::new(false) };
    static POLL_IN_WINDOW: Cell<Option<WindowEnd>> = const { Cell::new(None) };
    static UNROOTED_LOAD_COPY: Cell<bool> = const { Cell::new(false) };
    static COLLECT_AT_RETURNS: Cell<bool> = const { Cell::new(false) };
}

/// The wrong-map switch behind the `DEAD_SLOT` controls (#625,
/// `crates/patina-tests/tests/retired_registers.rs`). While one is alive,
/// the walk of the frames on this thread, a collection's and a capture's,
/// treats the highest register each per-pc liveness map calls live as dead,
/// which is what a wrong map does: the register is not reported, and is
/// filled although it is still to be read. In a check build that read
/// panics; elsewhere it reads `UNSPECIFIED` and the program goes wrong
/// somewhere unrelated, or not at all.
///
/// Thread-local, because the test harness runs tests in parallel and an
/// interpreter runs on the thread that drives it.
pub struct DropHighestLive(());

impl DropHighestLive {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        DROP_HIGHEST_LIVE.set(true);
        Self(())
    }
}

impl Drop for DropHighestLive {
    fn drop(&mut self) {
        DROP_HIGHEST_LIVE.set(false);
    }
}

/// The register the switch drops from `roots`: the highest one it calls
/// live inside the frame's window, if the switch is on.
pub(crate) fn dropped(roots: &[u64], num_regs: u16) -> Option<usize> {
    if !DROP_HIGHEST_LIVE.get() {
        return None;
    }
    (0..num_regs as usize)
        .rev()
        .find(|&reg| roots.get(reg / 64).copied().unwrap_or(0) & (1 << (reg % 64)) != 0)
}

/// The switch behind the controls of the load windows' extent (#836,
/// `docs/GC_DESIGN.md` §7, the windows S1 and S2, in
/// `crates/patina-tests/tests/gc_protocol.rs`). While one is alive, the
/// machine on this thread makes the check every poll makes first (#864) at
/// the last point one of the windows covers, as a poll added there would:
/// just before `execute` or `execute_nested` pushes a loaded unit's frame
/// (S1, `push_top_frame`), or just before `set_suspension` writes an
/// `eval`'s unit's descriptor into the stub frame's `CALLEE` register (S2). A test
/// can turn it on from inside a running form, so that the first frame
/// pushed with it on is a nested loop's. In a check build it panics, since
/// the window is still open there; a window closed before that point lets
/// it pass, which is what a window closed early leaves, with no poll in
/// the gap to see it. Thread-local, as [`DropHighestLive`] is.
pub struct PollInWindow(());

/// Where [`PollInWindow`] checks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum WindowEnd {
    FramePush,
    CalleeWrite,
}

impl PollInWindow {
    /// Check just before a loaded unit's frame is pushed (S1).
    pub fn before_frame_push() -> Self {
        POLL_IN_WINDOW.set(Some(WindowEnd::FramePush));
        Self(())
    }

    /// Check just before an `eval`'s descriptor is written into `CALLEE`
    /// (S2).
    pub fn before_callee_write() -> Self {
        POLL_IN_WINDOW.set(Some(WindowEnd::CalleeWrite));
        Self(())
    }
}

impl Drop for PollInWindow {
    fn drop(&mut self) {
        POLL_IN_WINDOW.set(None);
    }
}

/// Whether [`PollInWindow`] checks before a loaded unit's frame is pushed.
pub(crate) fn poll_before_frame_push() -> bool {
    POLL_IN_WINDOW.get() == Some(WindowEnd::FramePush)
}

/// Whether [`PollInWindow`] checks before an `eval`'s descriptor is
/// written.
pub(crate) fn poll_before_callee_write() -> bool {
    POLL_IN_WINDOW.get() == Some(WindowEnd::CalleeWrite)
}

/// The switch behind the control of a holder under a collecting nested loop
/// (#948, `a_check_build_refuses_an_unrooted_load_copy_across_a_collecting_load`
/// in `crates/patina-tests/tests/gc_vm.rs`). While one is alive, a load
/// stub's `LoadLibraryAtCall` on this thread keeps its copy of the
/// primitive's state as a raw word, which no root sees, rather than through
/// a handle: what a frame that holds a value in a Rust local across the
/// lent loop, which may collect, would leave. Where a continuation
/// displaces the stub frame, the copy is the state's only place, and a
/// collection in the lent loop frees it; a check build refuses the read of
/// it that finishes the call. Thread-local, as [`DropHighestLive`] is.
pub struct UnrootedLoadCopy(());

impl UnrootedLoadCopy {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        UNROOTED_LOAD_COPY.set(true);
        Self(())
    }
}

impl Drop for UnrootedLoadCopy {
    fn drop(&mut self) {
        UNROOTED_LOAD_COPY.set(false);
    }
}

/// Whether [`UnrootedLoadCopy`] has the load keep its copy raw.
pub(crate) fn unrooted_load_copy() -> bool {
    UNROOTED_LOAD_COPY.get()
}

/// The switch behind the detector of a return that collects (#1205,
/// `crates/patina-tests/tests/gc_vm.rs`). While one is alive, every return
/// on this thread that lands in a frame its loop runs, where the loop may
/// collect, posts a collection and runs it, as one that waited past the
/// bound would be run: what a collection there would miss, a value the
/// return left only in Rust or a register the frame's map calls dead, a
/// check build then refuses. Thread-local, as [`DropHighestLive`] is.
pub struct CollectAtReturns(());

impl CollectAtReturns {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        COLLECT_AT_RETURNS.set(true);
        Self(())
    }
}

impl Drop for CollectAtReturns {
    fn drop(&mut self) {
        COLLECT_AT_RETURNS.set(false);
    }
}

/// Whether [`CollectAtReturns`] has every return collect.
pub(crate) fn collect_at_returns() -> bool {
    COLLECT_AT_RETURNS.get()
}

/// The switch behind the control of the placeholders a link table keeps
/// (#836, `a_check_build_refuses_a_placeholder_the_pass_dropped_while_linked`
/// in `crates/patina-tests/tests/gc_vm.rs`). While one is alive, a
/// collection on this thread passes over every unit's link table its code
/// descriptors reach (#943, the switch is the collector's,
/// `patina_core::test_switches`), and with it the placeholders and weak
/// read-through records nothing else marks, which the pass at the sweep's
/// start then drops and the sweep frees, although the unit is kept and its
/// code can read them. A check build refuses the next read through such an
/// entry as a read of a freed or reused pair. The table's namespace goes
/// unmarked from it too, which the control does not notice: its namespace
/// is the global one, which the machine roots. Thread-local, as
/// [`DropHighestLive`] is.
pub struct SkipLinkEntries(());

impl SkipLinkEntries {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        patina_core::test_switches::set_skip_link_entries(true);
        Self(())
    }
}

impl Drop for SkipLinkEntries {
    fn drop(&mut self) {
        patina_core::test_switches::set_skip_link_entries(false);
    }
}

/// How an activation was given its window, for
/// [`read_an_unwritten_register`].
#[derive(Clone, Copy, Debug)]
pub enum Reuse {
    /// A call, where another's window was.
    Call,
    /// The same, with a collection between the two calls.
    CallAfterACollection,
    /// A tail call to other code (`tail_replace`).
    TailCall,
    /// A self tail call (`restart_closure`).
    SelfTailCall,
    /// A stub frame's next round (`restart_stub`).
    StubRestart,
}

/// The control of the fill of a window (#714, the
/// `an_unwritten_register_…` tests in
/// `crates/patina-tests/tests/retired_registers.rs`): run hand-assembled
/// code in which an activation given a window by `after` first reads
/// a register it never wrote, one the window's earlier occupant wrote 99
/// into, and answer what the read found. A check build panics at the read,
/// which finds the fill, `DEAD_SLOT`. A plain release build fills a stub's
/// next round and answers the fill, `NULL`, after one. It fills no window of a
/// call or a tail call (`fill_unwritten`), and answers 99 after either, or
/// zero, the fixnum, where a collection cleared the stack before the call. A
/// machine of its own, so no switch, and nothing another test's thread sees.
pub fn read_an_unwritten_register(after: Reuse) -> patina_core::TaggedValue {
    crate::runtime::vm_state::read_an_unwritten_register(after)
}

/// The control of the check that refuses a frame at a pc with no register
/// map (#905, `a_check_build_refuses_a_frame_at_an_unmapped_pc` in
/// `crates/patina-tests/tests/retired_registers.rs`): push a frame of code
/// whose map index has no map at the frame's pc, as a compiler that missed
/// a suspension point would leave, and collect. A check build panics where
/// the collection's walk of the frames meets the frame. A plain release
/// build keeps every register of the frame, though the code's one map calls
/// them all dead; this answers whether they all still hold what they held.
/// A machine of its own, so no switch, and nothing another test's thread
/// sees.
pub fn collect_with_a_frame_at_an_unmapped_pc() -> bool {
    crate::runtime::vm_state::collect_with_a_frame_at_an_unmapped_pc()
}
