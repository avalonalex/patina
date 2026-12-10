//! The `Mutator`: the words one carrier of Scheme code owns, at the offsets
//! other tiers read (#699; `PRD/GC_PRD.md` §12 and §14, additions C1 and
//! C10).
//!
//! A JIT keeps the `Mutator` in a pinned register and reads its words at
//! fixed offsets, so its layout is an ABI. The offsets, the size and the
//! 128-byte alignment are asserted at compile time below, and they freeze
//! after stage 6's spike. Under M:1 a heap has one `Mutator`, in its
//! [`Carrier`] beside the interrupt cell that points posters at it, and the
//! carrier's drop is the teardown that keeps them off the freed words
//! (`heap/interrupt.rs`, #701).
//!
//! **Live words.** Today only the event words are live:
//! - `reg_limit`, the poll word, which a post zeroes. While nothing is
//!   posted it holds the VM's stack limit (#907), so a frame entry makes
//!   one compare for both: the stack's top against this word. The limit is
//!   an address since #908's 7c, where the stack is a reservation that
//!   never moves: the address its top has at the limit. The limit to put
//!   back after a post is serviced is the [`Carrier`]'s, since every word
//!   here is spoken for;
//! - `pending`, the events the owner posts;
//! - `event`, the events posted from anywhere else: signal handlers, timers,
//!   profilers, and later other carriers.
//!
//! **Rust's words.** Three words in the line's spare bytes are read by Rust
//! alone, never by generated code:
//! - `no_gc_depth`, the open [`NoGcScope`](crate::NoGcScope)s: nested
//!   entries and holders, beneath which nothing collects (#702);
//! - `driver_out`, whether the carrier's [`GcDriver`](crate::GcDriver), the
//!   capability to collect, is held (#702);
//! - `live_cx`, the live [`Cx`](crate::Cx)s, counted in check builds, where
//!   every collection asserts there are none (#703).
//!
//! **Reserved words.** The rest stay zero until the stage that needs each:
//! - the allocation buffer, `ap` and `alloc_limit`, at 5a;
//! - the barrier's words, `meta_bias`, `remset_cur` and `remset_soft`, at 7;
//! - the register stack's `reg_top`, still reserved after 4d.6 and after
//!   4d.7 (decision A4 on #782): the interpreter keeps the stack's top
//!   beside its words;
//! - `ticks` with SRFI 18's deterministic scheduler;
//! - the words C1 and C10 reserve, so that adding them later breaks no ABI:
//!   `fenced_ap`, `quiesce_epoch` and `handshake`.
//!
//! **The protocol** (§12, OCaml's `domain.c`):
//! - **Owner posts** (allocation, `(gc)` where it cannot collect, finalizers,
//!   decommit): `pending |= bit`, then `reg_limit = 0`.
//! - **Remote posts:** `event.fetch_or(bit)`, then `reg_limit = 0`, both
//!   `SeqCst`.
//! - **Servicing.** A poll whose `reg_limit` reads 0 services what is
//!   posted, then restores the limit through [`Mutator::set_limit`]. Its
//!   fence makes a Dekker pair with a remote post, so no request is ever lost.
//!
//! **Under `threaded`** (#711, `PRD/GC_PRD.md` §18.1), the owner's words are
//! atomics too, read and written relaxed, at the same offsets: [`words`].

use std::cell::Cell;
use std::ops::Deref;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering, fence};

use super::interrupt::{InterruptCell, InterruptHandle};

/// The types of the words only their carrier writes. In the default build
/// each is a `Cell`. Under `threaded` it is an atomic of the same size and
/// alignment, read and written relaxed, with the `Cell`'s methods, so the
/// layout the offset assertions check is the same in either build. No lane
/// runs the threaded build before stage 9 (§18.1), and `--all-features`
/// clippy lints it.
#[cfg(not(feature = "threaded"))]
mod words {
    pub type Usize = std::cell::Cell<usize>;
    pub type U32 = std::cell::Cell<u32>;
    pub type I32 = std::cell::Cell<i32>;
    pub type Bool = std::cell::Cell<bool>;
    pub type Ptr<T> = std::cell::Cell<*mut T>;
}

#[cfg(feature = "threaded")]
#[allow(
    dead_code,
    reason = "the reserved words' accessors, used as each word's stage takes it up"
)]
mod words {
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU32, AtomicUsize, Ordering};

    macro_rules! word {
        ($name:ident, $atomic:ty, $t:ty) => {
            #[derive(Debug, Default)]
            #[repr(transparent)]
            pub struct $name($atomic);

            impl $name {
                pub const fn new(value: $t) -> Self {
                    Self(<$atomic>::new(value))
                }

                #[inline]
                pub fn get(&self) -> $t {
                    self.0.load(Ordering::Relaxed)
                }

                #[inline]
                pub fn set(&self, value: $t) {
                    self.0.store(value, Ordering::Relaxed);
                }

                #[inline]
                pub fn replace(&self, value: $t) -> $t {
                    self.0.swap(value, Ordering::Relaxed)
                }
            }
        };
    }

    word!(Usize, AtomicUsize, usize);
    word!(U32, AtomicU32, u32);
    word!(I32, AtomicI32, i32);
    word!(Bool, AtomicBool, bool);

    #[derive(Debug)]
    #[repr(transparent)]
    pub struct Ptr<T>(AtomicPtr<T>);

    impl<T> Ptr<T> {
        pub const fn new(value: *mut T) -> Self {
            Self(AtomicPtr::new(value))
        }

        #[inline]
        pub fn get(&self) -> *mut T {
            self.0.load(Ordering::Relaxed)
        }

        #[inline]
        pub fn set(&self, value: *mut T) {
            self.0.store(value, Ordering::Relaxed);
        }
    }
}

/// The events a poll services, one bit each (`PRD/GC_PRD.md` §12). Today
/// only [`GC_MAJOR`](event::GC_MAJOR) is posted; the others are named here
/// for the stages that post them.
pub mod event {
    /// A minor collection: generational heaps, stage 7.
    pub const GC_MINOR: u32 = 1 << 0;
    /// A full collection: what every collection of today's collector is.
    pub const GC_MAJOR: u32 = 1 << 1;
    /// A green-thread switch: SRFI 18's scheduler.
    pub const PREEMPT: u32 = 1 << 2;
    /// A signal a host or a handler posted: Ctrl-C (#701).
    pub const SIGNAL: u32 = 1 << 3;
    /// A debugger stop.
    pub const DEBUGGER: u32 = 1 << 4;
    /// A thread's termination: SRFI 18.
    pub const TERMINATE: u32 = 1 << 5;
    /// Reserved: a stop-the-world handshake under N carriers.
    pub const HANDSHAKE: u32 = 1 << 6;
    /// Finalizers queued by a collection, run after its pause (§9.6).
    pub const FINALIZERS_PENDING: u32 = 1 << 7;
    /// Empty memory to return, after a pause (§7).
    pub const DECOMMIT_PENDING: u32 = 1 << 8;
    /// An allocation dipped into the emergency reserve (§8, §17.3).
    pub const HEAP_EXHAUSTED: u32 = 1 << 9;
    /// A register stack to grow (§11.1).
    pub const STACK_GROW: u32 = 1 << 10;

    /// Either collection.
    pub const GC: u32 = GC_MINOR | GC_MAJOR;
}

/// One carrier's words, at the offsets of `PRD/GC_PRD.md` §14's table.
///
/// Its address is stable: its [`Carrier`] is made pinned in the `Rc` that the
/// heap and the machines share, and is `!Unpin`, so safe code cannot move it
/// out (#1096); the heap's interrupt handles point at it (#701). Every word another thread may write is atomic: `reg_limit`, `event`,
/// `safepoint_state` and `handshake`. Relaxed loads and stores of those
/// compile to plain ones, so the atomics cost the owner nothing.
#[repr(C, align(128))]
#[derive(Debug)]
pub struct Mutator {
    /// 0x00. The allocation buffer's next free byte (5a).
    ap: words::Usize,
    /// 0x08. The allocation buffer's end (5a).
    alloc_limit: words::Usize,
    /// 0x10. The metadata table's bias, a per-heap constant the barrier's
    /// fast path loads once (7).
    meta_bias: usize,
    /// 0x18. The store buffer's next free entry (7).
    remset_cur: words::Ptr<usize>,
    /// 0x20. The store buffer's soft limit (7).
    remset_soft: words::Ptr<usize>,
    /// 0x28. The running green thread's register-stack top (4d).
    reg_top: words::Ptr<u64>,
    /// 0x30. The poll word: zero while an event is posted. A frame entry
    /// compares the address of the stack's top against it (§12, #907; an
    /// address since #908's 7c), so it is the stack's limit otherwise: the
    /// address of the VM's soft limit, of its cap while a handler has the
    /// reserve, and [`Mutator::NO_LIMIT`] where a machine has no cap, as
    /// the tree-walker has none. Non-zero values are written only by the
    /// owner, through [`Mutator::set_limit`].
    reg_limit: AtomicUsize,
    /// 0x38. Events posted from outside the owner, by `fetch_or`.
    event: AtomicU32,
    /// 0x3C. Events the owner posted.
    pending: words::U32,
    /// 0x40. Tick mode's poll count (SRFI 18's deterministic scheduler).
    ticks: words::I32,
    /// 0x44. The barrier's mode, read by slow paths only (7).
    barrier_mode: u8,
    /// 0x45. `Running`, `AtSafepoint` or `InSafeRegion`, for the
    /// stop-the-world protocol under N carriers.
    safepoint_state: AtomicU8,
    /// 0x48. The running green thread (9).
    thread: words::Ptr<()>,
    /// 0x50. The heap's shared part, for helpers (5a).
    heap: *const (),
    /// 0x58. A `Leaf` helper's error, and the `Oom` status (§8).
    status: words::U32,
    /// 0x60. Reserved (C1): rule 4's standalone-fence variant, if stage 6
    /// chooses it (§18.2).
    fenced_ap: usize,
    /// 0x68. Reserved (C10): deferred code-memory reuse under N carriers.
    quiesce_epoch: u64,
    /// 0x70. Reserved (C10): the stop-the-world handshake under N carriers.
    handshake: AtomicU32,
    /// 0x74. The open [`NoGcScope`](crate::NoGcScope)s. A collection runs
    /// only at depth 0 (`PRD/GC_PRD.md` §11.3). Rust's alone.
    no_gc_depth: words::U32,
    /// 0x78. Whether the carrier's [`GcDriver`](crate::GcDriver) is held:
    /// one per carrier (C2). Rust's alone.
    driver_out: words::Bool,
    /// 0x7C. The live [`Cx`](crate::Cx)s, counted in check builds only
    /// ([`GC_CHECK`](crate::GC_CHECK)). Rust's alone.
    live_cx: words::U32,
}

// The ABI (§14): each offset, the size and the alignment, checked as the
// crate compiles, so moving a word fails the build.
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(offset_of!(Mutator, ap) == 0x00);
    assert!(offset_of!(Mutator, alloc_limit) == 0x08);
    assert!(offset_of!(Mutator, meta_bias) == 0x10);
    assert!(offset_of!(Mutator, remset_cur) == 0x18);
    assert!(offset_of!(Mutator, remset_soft) == 0x20);
    assert!(offset_of!(Mutator, reg_top) == 0x28);
    assert!(offset_of!(Mutator, reg_limit) == 0x30);
    assert!(offset_of!(Mutator, event) == 0x38);
    assert!(offset_of!(Mutator, pending) == 0x3C);
    assert!(offset_of!(Mutator, ticks) == 0x40);
    assert!(offset_of!(Mutator, barrier_mode) == 0x44);
    assert!(offset_of!(Mutator, safepoint_state) == 0x45);
    assert!(offset_of!(Mutator, thread) == 0x48);
    assert!(offset_of!(Mutator, heap) == 0x50);
    assert!(offset_of!(Mutator, status) == 0x58);
    assert!(offset_of!(Mutator, fenced_ap) == 0x60);
    assert!(offset_of!(Mutator, quiesce_epoch) == 0x68);
    assert!(offset_of!(Mutator, handshake) == 0x70);
    assert!(offset_of!(Mutator, no_gc_depth) == 0x74);
    assert!(offset_of!(Mutator, driver_out) == 0x78);
    assert!(offset_of!(Mutator, live_cx) == 0x7C);
    assert!(size_of::<Mutator>() == 0x80);
    assert!(align_of::<Mutator>() == 128);
};

impl Mutator {
    /// The offset of `reg_limit`, which a poll reads (`GcAttrs::poll`).
    pub const REG_LIMIT_OFFSET: u16 = std::mem::offset_of!(Mutator, reg_limit) as u16;

    /// `reg_limit` while nothing is posted and the machine has no stack
    /// limit: the largest value, so that a frame entry's `top >= reg_limit`
    /// never
    /// fires on it.
    pub const NO_LIMIT: usize = usize::MAX;

    /// A carrier with nothing posted and every reserved word zero.
    pub fn new() -> Self {
        Self {
            ap: words::Usize::new(0),
            alloc_limit: words::Usize::new(0),
            meta_bias: 0,
            remset_cur: words::Ptr::new(std::ptr::null_mut()),
            remset_soft: words::Ptr::new(std::ptr::null_mut()),
            reg_top: words::Ptr::new(std::ptr::null_mut()),
            reg_limit: AtomicUsize::new(Self::NO_LIMIT),
            event: AtomicU32::new(0),
            pending: words::U32::new(0),
            ticks: words::I32::new(0),
            barrier_mode: 0,
            safepoint_state: AtomicU8::new(0),
            thread: words::Ptr::new(std::ptr::null_mut()),
            heap: std::ptr::null(),
            status: words::U32::new(0),
            fenced_ap: 0,
            quiesce_epoch: 0,
            handshake: AtomicU32::new(0),
            no_gc_depth: words::U32::new(0),
            driver_out: words::Bool::new(false),
            live_cx: words::U32::new(0),
        }
    }

    /// Whether a poll has work: `reg_limit` reads zero, so something is
    /// posted. The one load a poll's fast path makes.
    #[inline]
    pub fn poll_due(&self) -> bool {
        self.reg_limit.load(Ordering::Relaxed) == 0
    }

    /// Post `bits` from the owner: an allocation that crossed its threshold,
    /// a collection asked for where it cannot run.
    #[inline]
    pub fn post(&self, bits: u32) {
        self.pending.set(self.pending.get() | bits);
        self.reg_limit.store(0, Ordering::Relaxed);
    }

    /// Post `bits` from anywhere: a signal handler, a timer, a profiler.
    /// Lock-free, allocation-free and panic-free, so a signal handler may
    /// call it.
    pub fn post_remote(&self, bits: u32) {
        self.event.fetch_or(bits, Ordering::SeqCst);
        self.reg_limit.store(0, Ordering::SeqCst);
    }

    /// [`post_remote`](Self::post_remote) through a pointer, for a poster
    /// on another thread ([`InterruptHandle::post`]): the events already
    /// posted from elsewhere and not yet taken. It reaches the two atomic
    /// words without forming a `&Mutator`, whose other words are the owner's
    /// alone.
    ///
    /// # Safety
    ///
    /// `this` points at a live `Mutator`.
    pub(super) unsafe fn post_remote_at(this: *const Self, bits: u32) -> u32 {
        // SAFETY: `this` is live, by the caller's guarantee. Each borrow is
        // of one atomic word, which any thread may write through `&`, and
        // none is of the whole `Mutator`.
        let (event, reg_limit) = unsafe { (&(*this).event, &(*this).reg_limit) };
        let before = event.fetch_or(bits, Ordering::SeqCst);
        reg_limit.store(0, Ordering::SeqCst);
        before
    }

    /// Restore the poll word to `limit` once a poll has serviced what it
    /// could, unless something is still posted. The fence orders the store
    /// before the re-read, against a remote post's two stores, so a post
    /// that lands in between is never lost (§12).
    pub fn set_limit(&self, limit: usize) {
        self.reg_limit.store(limit, Ordering::Relaxed);
        fence(Ordering::SeqCst);
        if self.pending.get() != 0 || self.event.load(Ordering::Relaxed) != 0 {
            self.reg_limit.store(0, Ordering::Relaxed);
        }
    }

    /// The poll word as a frame entry reads it: zero while something is
    /// posted, and otherwise the stack's limit, an address, which is
    /// [`Mutator::NO_LIMIT`] where the machine has none (#907).
    #[inline]
    pub fn limit(&self) -> usize {
        self.reg_limit.load(Ordering::Relaxed)
    }

    /// Take what was posted from elsewhere, at a poll whose word read 0:
    /// whether a [`SIGNAL`](event::SIGNAL) was among it, for the machine to
    /// raise `&interrupt` (#701). A collection posted from elsewhere joins
    /// the owner's posts, for the poll that may run it; an event no stage
    /// services yet is dropped. The poll word is restored to `limit` unless
    /// something is still posted ([`Carrier::take_signal`] passes the
    /// carrier's stack limit).
    ///
    /// Any poll may take a signal, under a `NoGcScope` too, where a
    /// collection stays posted.
    #[cold]
    fn take_signal_restoring(&self, limit: usize) -> bool {
        if self.event.load(Ordering::Relaxed) == 0 {
            return false;
        }
        let remote = self.event.swap(0, Ordering::SeqCst);
        self.pending.set(self.pending.get() | (remote & event::GC));
        self.set_limit(limit);
        remote & event::SIGNAL != 0
    }

    /// Whether a collection is posted.
    #[inline]
    pub fn gc_posted(&self) -> bool {
        self.pending.get() & event::GC != 0
    }

    /// A collection ran: take its posts, and restore the poll word to
    /// `limit` unless something else is still posted ([`Carrier::collected`]
    /// passes the carrier's stack limit).
    fn collected_restoring(&self, limit: usize) {
        self.pending.set(self.pending.get() & !event::GC);
        self.set_limit(limit);
    }

    /// The open [`NoGcScope`](crate::NoGcScope)s: zero where a collection
    /// may run.
    #[inline]
    pub fn no_gc_depth(&self) -> u32 {
        self.no_gc_depth.get()
    }

    /// A `NoGcScope` opened: the depth before it.
    pub(crate) fn enter_no_gc(&self) -> u32 {
        let depth = self.no_gc_depth.get();
        self.no_gc_depth.set(depth + 1);
        depth
    }

    /// A `NoGcScope` closed: the depth after it. Checked in every build, not
    /// only in check builds: it runs once per scope, off every hot path, and
    /// a release build that underflowed here would wrap to `u32::MAX` and
    /// never collect again, with no report.
    pub(crate) fn exit_no_gc(&self) -> u32 {
        let depth = self.no_gc_depth.get();
        assert!(
            depth > 0,
            "unbalanced GC defer: exit without a matching enter"
        );
        self.no_gc_depth.set(depth - 1);
        depth - 1
    }

    /// Take the carrier's [`GcDriver`](crate::GcDriver): whether it was free.
    pub(crate) fn take_driver(&self) -> bool {
        !self.driver_out.replace(true)
    }

    /// Give the carrier's driver back.
    pub(crate) fn return_driver(&self) {
        self.driver_out.set(false);
    }

    /// The live [`Cx`](crate::Cx)s, in a check build; zero otherwise.
    #[inline]
    pub fn live_cx(&self) -> u32 {
        self.live_cx.get()
    }

    /// A `Cx` was made, in a check build.
    #[inline]
    pub(crate) fn enter_cx(&self) {
        if crate::GC_CHECK {
            self.live_cx.set(self.live_cx.get() + 1);
        }
    }

    /// A `Cx` was dropped, in a check build.
    #[inline]
    pub(crate) fn exit_cx(&self) {
        if crate::GC_CHECK {
            self.live_cx.set(self.live_cx.get() - 1);
        }
    }
}

impl Default for Mutator {
    fn default() -> Self {
        Self::new()
    }
}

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
    /// What the poll word holds while nothing is posted: the stack's limit,
    /// as the address the stack's top has there. The owner's alone.
    stack_limit: Cell<usize>,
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
        let carrier = Rc::pin(Self {
            mutator: Mutator::new(),
            interrupt: Arc::new(InterruptCell::new()),
            _pin: std::marker::PhantomPinned,
            stack_limit: Cell::new(Mutator::NO_LIMIT),
            stack_cap: Cell::new(0),
            stack_committed: Cell::new(0),
        });
        carrier.interrupt.attach(&carrier.mutator);
        carrier
    }

    /// A handle that posts to this carrier from any thread, or from a
    /// signal handler, until the carrier is dropped.
    pub fn interrupt_handle(&self) -> InterruptHandle {
        InterruptHandle::new(&self.interrupt)
    }

    /// Set the stack's limit, as the address its top has there: what the
    /// poll word holds from now on while nothing is posted, and what a
    /// frame entry compares the top's address with. The machine's alone to
    /// call: at its construction, when it raises `&stack-exhausted` (the
    /// limit becomes the cap, so that the handler has the reserve), and
    /// when it arms the soft limit again.
    pub fn set_stack_limit(&self, limit: usize) {
        self.stack_limit.set(limit);
        self.mutator.set_limit(limit);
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
        self.mutator.take_signal_restoring(self.stack_limit.get())
    }

    /// A collection ran: take its posts, and put the poll word back to the
    /// stack limit unless something else is still posted.
    pub(crate) fn collected(&self) {
        self.mutator.collected_restoring(self.stack_limit.get());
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
    use super::{Mutator, event};

    #[test]
    fn a_post_makes_the_poll_due_until_it_is_serviced() {
        let m = Mutator::new();
        assert!(!m.poll_due() && !m.gc_posted());
        m.post(event::GC_MAJOR);
        assert!(m.poll_due() && m.gc_posted());
        m.collected_restoring(Mutator::NO_LIMIT);
        assert!(!m.poll_due() && !m.gc_posted());
    }

    #[test]
    fn servicing_one_event_leaves_the_poll_due_for_another() {
        let m = Mutator::new();
        m.post(event::GC_MAJOR | event::FINALIZERS_PENDING);
        m.collected_restoring(Mutator::NO_LIMIT);
        assert!(!m.gc_posted());
        assert!(m.poll_due(), "the finalizers are still posted");
    }

    #[test]
    fn a_signal_is_taken_once_and_a_remote_collection_joins_the_owners() {
        let m = Mutator::new();
        assert!(!m.take_signal_restoring(Mutator::NO_LIMIT));
        m.post_remote(event::SIGNAL | event::GC_MAJOR);
        assert!(m.take_signal_restoring(Mutator::NO_LIMIT));
        assert!(!m.take_signal_restoring(Mutator::NO_LIMIT), "taken once");
        assert!(
            m.gc_posted() && m.poll_due(),
            "the collection is still posted"
        );
        m.collected_restoring(Mutator::NO_LIMIT);
        assert!(!m.poll_due());
        m.post_remote(event::DEBUGGER);
        assert!(!m.take_signal_restoring(Mutator::NO_LIMIT));
        assert!(!m.poll_due(), "an event nothing services is dropped");
    }

    /// The stack limit (#907): the poll word reads it while nothing is
    /// posted and zero while something is, and servicing a post puts it
    /// back, a signal's and a collection's alike.
    #[test]
    fn servicing_a_post_puts_the_stack_limit_back() {
        use super::Carrier;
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

    #[test]
    fn a_remote_post_survives_the_limit_being_restored() {
        let m = Mutator::new();
        m.post_remote(event::SIGNAL);
        m.set_limit(Mutator::NO_LIMIT);
        assert!(
            m.poll_due(),
            "set_limit re-reads the events after storing the limit"
        );
    }
}
