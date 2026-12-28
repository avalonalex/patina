//! The heap's carrier (#699, #701): the [`Mutator`] its machines poll,
//! held where it never moves, with the interrupt cell that points posters
//! at it and the stack limit a serviced post puts back.
//!
//! The `Mutator` itself, its words and their offsets, the [`event`] bits
//! and the posting protocol, are `patina-gc`'s since 5a.3 (#1053),
//! re-exported here and at the crate root at their old paths.
//!
//! **The balance protocol** (D8 (b) on #1053). Three of the `Mutator`'s
//! words are Rust's alone: the open [`NoGcScope`](crate::NoGcScope)s, which
//! a collection waits for to reach zero (#702); whether the carrier's
//! [`GcDriver`](crate::GcDriver), the capability to collect, is held
//! (#702); and the live [`Cx`](crate::Cx)s, counted in check builds, where
//! every collection asserts there are none (#703). `patina-gc` stores them,
//! and only the carrier writes them, through its `pub(crate)` methods
//! below, which core's guards call in balanced pairs. So no crate above
//! core can take a second driver, or lower the depth beneath an open scope.

use std::cell::Cell;
use std::ops::Deref;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use patina_gc::mutator::EmbedderWords;
pub use patina_gc::mutator::{Mutator, event};

use super::interrupt::{InterruptCell, InterruptHandle};

/// The heap's carrier: the [`Mutator`] its machines poll, and the interrupt
/// cell that points posters at it (#701, `heap/interrupt.rs`).
///
/// The heap, its byte account, the machines and every driver and
/// `NoGcScope` share it by a pinned `Rc`, and it derefs to its `Mutator`,
/// which is its first field, so the words are at the carrier's address. It
/// is made only in its `Rc` ([`Carrier::new`]), and the `Rc` is pinned, so
/// safe code cannot move it out (`Rc::try_unwrap`, `Rc::into_inner`, or
/// `Rc::get_mut` and a swap): the address the cell records is the one it
/// keeps until it drops (#1096). The pin holds only while the carrier is
/// `!Unpin`, which its `_pin` field makes it, so moving it out of its `Rc`
/// does not compile:
///
/// ```compile_fail,E0277
/// let carrier = std::pin::Pin::into_inner(patina_core::Carrier::new());
/// ```
///
/// What does compile: the pinned `Rc`, a handle taken from it, and the
/// carrier's drop, after which the handle's post does nothing.
///
/// ```
/// let carrier: std::pin::Pin<std::rc::Rc<patina_core::Carrier>> =
///     patina_core::Carrier::new();
/// let handle = carrier.interrupt_handle();
/// drop(carrier);
/// assert!(!handle.post(patina_core::event::SIGNAL));
/// ```
///
/// **The balance protocol is core's** (D8 (b) on #1053): a crate above core
/// cannot lower the carrier's words, so it cannot hand out a second driver
/// or let a collection run beneath an open scope. The two calls that lower
/// a word are refused outside core: giving the driver back,
///
/// ```compile_fail,E0624
/// patina_core::Carrier::new().return_driver();
/// ```
///
/// and closing a scope.
///
/// ```compile_fail,E0624
/// patina_core::Carrier::new().exit_no_gc();
/// ```
///
/// What does compile: the same carrier, read through its public readers.
///
/// ```
/// let carrier = patina_core::Carrier::new();
/// assert_eq!(carrier.no_gc_depth(), 0);
/// ```
///
/// **Its drop is the teardown** of `PRD/GC_PRD.md` §12: the cell lets go of
/// the `Mutator` and waits out any post in flight, and only then is the
/// memory freed. Whichever holder drops the last `Rc`, an
/// [`InterruptHandle`] that outlives the heap posts nothing.
///
/// **The stack limit** (#907). The poll word doubles as the VM's stack
/// limit (§12): a frame entry compares the stack's top with it, so it reads
/// zero while something is posted and the limit otherwise. Servicing a post
/// has to put the limit back, and the `Mutator`'s words are all spoken for,
/// so the limit to put back is kept here, beside them: the machine sets it
/// ([`Carrier::set_stack_limit`]), and [`Carrier::take_signal`] and
/// [`Carrier::collected`] restore the poll word to it. It is
/// [`Mutator::NO_LIMIT`] until a machine sets one, and for good on the
/// tree-walker, which has no cap.
#[repr(C)]
#[derive(Debug)]
pub struct Carrier {
    mutator: Mutator,
    interrupt: Arc<InterruptCell>,
    /// Makes the carrier `!Unpin`, so that a `&mut Carrier` claims no unique
    /// access to it (#1072): the teardown runs in `drop`, under the
    /// `&mut Carrier` of the drop glue, while it waits for a poster on
    /// another thread to finish writing the mutator's two atomic words
    /// ([`Mutator::post_remote_at`]). The compiler marks no `&mut` to a
    /// `!Unpin` type `noalias`, and Miri's two borrow models take it for a
    /// shared pointer; without the field both report the poster's write as
    /// undefined behaviour. This is what the compiler does today, not a
    /// guarantee of the language: once `UnsafePinned` is stable the two
    /// words go in one. Miri checks the rule only as its pinned nightly
    /// has it (`scripts/run_miri_core_subset.sh`), so a bump of
    /// `rust-toolchain.toml` bumps that pin too and runs it again.
    _pin: std::marker::PhantomPinned,
    /// The stack's limit, as the address the stack's top has there: what the
    /// poll word holds while nothing is posted, but for `stack_granted`. The
    /// owner's alone.
    stack_limit: Cell<usize>,
    /// The first address that a stack's top cannot have before the stack is
    /// granted more room. The poll word is never above it, so compiled code
    /// (#1441), which compares a new frame's end with that word alone, writes
    /// nothing past what was granted.
    stack_granted: Cell<usize>,
    /// The stack's cap in bytes, for `(gc-stats)`'s `stack-limit`: what the
    /// machine was built with, or the size of its stack's reservation where
    /// the system gave less, and 0 where it has none, as the tree-walker
    /// has none. The limit above moves under it: the soft limit while it is
    /// armed, the cap while a handler has the reserve.
    stack_cap: Cell<usize>,
    /// The bytes of its register stack the machine holds committed, for
    /// `(gc-stats)`'s `committed-stack-bytes` (#909): what the stack has
    /// been given room to write and has not given back, 0 where the
    /// machine keeps no such stack, as the tree-walker keeps none. The
    /// stack's buffer writes it where the figure moves.
    stack_committed: Cell<usize>,
}

impl Carrier {
    /// A carrier with nothing posted, its interrupt cell pointing at it.
    /// Pinned, since the cell holds its address (#1096); the carrier is
    /// `!Unpin`, so nothing in safe code moves it out of its `Rc`.
    pub fn new() -> Pin<Rc<Self>> {
        Self::pinned(Rc::new(Self::unattached()))
    }

    /// A carrier bound to `region` (5b.5, #1054), the heap's collector,
    /// which its pairs are allocated for: bound through `&mut` before it is
    /// pinned and shared (bind before share, D7 (a) on #1053). Nothing
    /// unbinds it: its drop frees its record (`Mutator`'s drop), with or
    /// after its heap's.
    pub(crate) fn new_bound(
        region: &patina_gc::MarkRegion<super::layouts::CoreModel>,
    ) -> Pin<Rc<Self>> {
        let mut carrier = Rc::new(Self::unattached());
        let unshared = Rc::get_mut(&mut carrier).expect("a carrier just made, unshared");
        region.bind_mutator(&mut unshared.mutator);
        Self::pinned(carrier)
    }

    /// A carrier with nothing posted, not yet in its pinned `Rc`.
    fn unattached() -> Self {
        Self {
            mutator: Mutator::new(),
            interrupt: Arc::new(InterruptCell::new()),
            _pin: std::marker::PhantomPinned,
            stack_limit: Cell::new(Mutator::NO_LIMIT),
            stack_granted: Cell::new(Mutator::NO_LIMIT),
            stack_cap: Cell::new(0),
            stack_committed: Cell::new(0),
        }
    }

    /// `carrier`, pinned, with its interrupt cell pointing at it.
    fn pinned(carrier: Rc<Self>) -> Pin<Rc<Self>> {
        // SAFETY: what `Rc::pin` does: the carrier is moved into its `Rc`
        // already, and the `Rc` goes nowhere but into the `Pin`, which
        // hands out no `&mut`; nothing moves it out before it drops.
        let carrier = unsafe { Pin::new_unchecked(carrier) };
        carrier.interrupt.attach(&carrier.mutator);
        carrier
    }

    /// A handle that posts to this carrier from any thread, or from a
    /// signal handler, until the carrier is dropped.
    pub fn interrupt_handle(&self) -> InterruptHandle {
        InterruptHandle::new(&self.interrupt)
    }

    /// Set the stack's limit, as the address its top has there: what the
    /// poll word holds from now on while nothing is posted and the stack was
    /// granted as much, and what a frame entry compares the top's address with. The machine's alone to
    /// call: at its construction, when it raises `&stack-exhausted` (the
    /// limit becomes the cap, so that the handler has the reserve), and
    /// when it arms the soft limit again.
    pub fn set_stack_limit(&self, limit: usize) {
        self.stack_limit.set(limit);
        self.mutator.set_limit(self.quiet_limit());
    }

    /// The stack was granted the room below the address `end`, or had its grant
    /// brought down to there. The stack's buffer calls it wherever that moves.
    pub fn set_stack_granted(&self, end: usize) {
        // A top at the end itself still fits.
        self.stack_granted.set(end + 1);
        self.mutator.set_limit(self.quiet_limit());
    }

    /// What the poll word holds while nothing is posted.
    fn quiet_limit(&self) -> usize {
        self.stack_limit.get().min(self.stack_granted.get())
    }

    /// The words themselves, for compiled code (#1441), which takes their
    /// address.
    pub fn words(&self) -> &Mutator {
        &self.mutator
    }

    /// The stack's limit as last set, whatever is posted:
    /// [`Mutator::limit`] reads zero while something is.
    #[inline]
    pub fn stack_limit(&self) -> usize {
        self.stack_limit.get()
    }

    /// Record the stack's cap, in bytes, for [`Carrier::stack_cap`]. The
    /// machine calls it once, when it is given its cap.
    pub fn set_stack_cap(&self, cap: usize) {
        self.stack_cap.set(cap);
    }

    /// The stack's cap in bytes, or 0 where the machine keeps none.
    pub fn stack_cap(&self) -> usize {
        self.stack_cap.get()
    }

    /// Record the bytes of the register stack that are committed, for
    /// [`Carrier::stack_committed`] (#909). The stack's buffer calls it
    /// where it takes room past what it had, and where it gives pages
    /// back after a collection.
    pub fn set_stack_committed(&self, bytes: usize) {
        self.stack_committed.set(bytes);
    }

    /// The bytes of the register stack that are committed, or 0 where the
    /// machine keeps no such stack.
    pub fn stack_committed(&self) -> usize {
        self.stack_committed.get()
    }

    /// Count a poll, before it reads the poll word: whether it is the one
    /// `PATINA_GC_STRESS`'s interval makes due (5e.4, #1057), for the poll
    /// to post a collection. A check build's polls; nothing in a plain one,
    /// whose poll word is held at zero while polls are counted, so that they
    /// reach [`Carrier::count_held_poll`].
    #[inline]
    pub fn count_poll(&self) -> bool {
        patina_gc::GC_CHECK && self.mutator.tick()
    }

    /// Count a poll on its slow path, in a plain build: what
    /// [`Carrier::count_poll`] does before it in a check build.
    #[inline]
    pub fn count_held_poll(&self) -> bool {
        !patina_gc::GC_CHECK && self.mutator.tick()
    }

    /// Take what was posted from elsewhere, at a poll whose word read 0:
    /// whether a [`SIGNAL`](event::SIGNAL) was among it, for the machine to
    /// raise `&interrupt` (#701). A collection posted from elsewhere joins
    /// the owner's posts, for the poll that may run it; an event no stage
    /// services yet is dropped. The poll word goes back to the stack limit
    /// unless something is still posted.
    ///
    /// Any poll may take a signal, under a `NoGcScope` too, where a
    /// collection stays posted.
    #[cold]
    pub fn take_signal(&self) -> bool {
        self.mutator.take_signal_restoring(self.quiet_limit())
    }

    /// A collection ran: take its posts, and put the poll word back to the
    /// stack limit unless something else is still posted.
    pub(crate) fn collected(&self) {
        self.mutator.collected_restoring(self.quiet_limit());
    }

    /// A major is over, and its sweep the polls' from here (5e.5, #1057;
    /// `GcController::sweep_slice`).
    pub fn post_sweep(&self) {
        self.mutator.post(event::SWEEP_PENDING);
    }

    /// The last major's sweep is through: take its post, and put the poll
    /// word back to the stack limit unless something else is still posted.
    pub(crate) fn swept(&self) {
        self.mutator.swept_restoring(self.quiet_limit());
    }

    /// Core's handle on the words its `Mutator` keeps for the protocol
    /// below. Private, so the six methods that follow are the only code
    /// that reaches the words.
    #[inline]
    fn embedder(&self) -> &EmbedderWords {
        // SAFETY: core is this mutator's embedder: the carrier owns it, by
        // value, as its first field. The six methods below are the only
        // code that reaches these words, since this function is private to
        // the module, and each keeps its word's invariant: `enter_no_gc`
        // and `exit_no_gc` move the depth by one, and `exit_no_gc` asserts
        // before it lowers it; `take_driver` and `return_driver` set and
        // clear the driver's word; `enter_cx` and `exit_cx` move the count
        // of contexts by one, in check builds. Core's callers keep each
        // pair balanced, from its guard's construction and drop
        // (`GcDriver`, `NoGcScope`, `cx::enter` and `Cx`'s drop).
        unsafe { self.mutator.embedder_words() }
    }

    /// A `NoGcScope` opened: the depth before it.
    #[inline]
    pub(crate) fn enter_no_gc(&self) -> u32 {
        let words = self.embedder();
        let depth = words.no_gc_depth();
        words.set_no_gc_depth(depth + 1);
        depth
    }

    /// A `NoGcScope` closed: the depth after it. Checked in every build, not
    /// only in check builds: it runs once per scope, off every hot path, and
    /// a release build that underflowed here would wrap to `u32::MAX` and
    /// never collect again, with no report.
    #[inline]
    pub(crate) fn exit_no_gc(&self) -> u32 {
        let words = self.embedder();
        let depth = words.no_gc_depth();
        assert!(
            depth > 0,
            "unbalanced GC defer: exit without a matching enter"
        );
        words.set_no_gc_depth(depth - 1);
        depth - 1
    }

    /// Take the carrier's [`GcDriver`](crate::GcDriver): whether it was free.
    #[inline]
    pub(crate) fn take_driver(&self) -> bool {
        !self.embedder().replace_driver_out(true)
    }

    /// Give the carrier's driver back.
    #[inline]
    pub(crate) fn return_driver(&self) {
        self.embedder().set_driver_out(false);
    }

    /// Whether the carrier's driver is out.
    #[inline]
    pub(crate) fn driver_out(&self) -> bool {
        self.embedder().driver_out()
    }

    /// The contexts alive over the heap, which only a check build counts.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) fn live_cx(&self) -> u32 {
        self.embedder().live_cx()
    }

    /// A `Cx` was made, in a check build ([`GC_CHECK`](crate::GC_CHECK),
    /// the one the collection's assertion reads).
    #[inline]
    pub(crate) fn enter_cx(&self) {
        if crate::GC_CHECK {
            let words = self.embedder();
            words.set_live_cx(words.live_cx() + 1);
        }
    }

    /// A `Cx` was dropped, in a check build.
    #[inline]
    pub(crate) fn exit_cx(&self) {
        if crate::GC_CHECK {
            let words = self.embedder();
            words.set_live_cx(words.live_cx() - 1);
        }
    }
}

impl Deref for Carrier {
    type Target = Mutator;

    #[inline]
    fn deref(&self) -> &Mutator {
        &self.mutator
    }
}

impl Drop for Carrier {
    fn drop(&mut self) {
        self.interrupt.detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Carrier, Mutator, event};

    /// The stack limit (#907): the poll word reads it while nothing is
    /// posted and zero while something is, and servicing a post puts it
    /// back, a signal's and a collection's alike.
    #[test]
    fn servicing_a_post_puts_the_stack_limit_back() {
        let carrier = Carrier::new();
        assert_eq!(carrier.limit(), Mutator::NO_LIMIT);
        assert_eq!(carrier.stack_limit(), Mutator::NO_LIMIT);

        carrier.set_stack_limit(1 << 20);
        assert_eq!((carrier.limit(), carrier.stack_limit()), (1 << 20, 1 << 20));
        assert!(!carrier.poll_due());

        carrier.post(event::GC_MAJOR);
        assert_eq!((carrier.limit(), carrier.stack_limit()), (0, 1 << 20));
        carrier.collected();
        assert_eq!(carrier.limit(), 1 << 20);

        carrier.post_remote(event::SIGNAL);
        assert_eq!(carrier.limit(), 0);
        assert!(carrier.take_signal());
        assert_eq!(carrier.limit(), 1 << 20);

        // A limit set while something is posted waits for it.
        carrier.post(event::GC_MAJOR);
        carrier.set_stack_limit(2 << 20);
        assert_eq!((carrier.limit(), carrier.stack_limit()), (0, 2 << 20));
        carrier.collected();
        assert_eq!(carrier.limit(), 2 << 20);
    }
}
