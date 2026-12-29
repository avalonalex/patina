//! The `Mutator`: the words one carrier of Scheme code owns, at the offsets
//! other tiers read (#699; `PRD/GC_PRD.md` §12 and §14, additions C1 and
//! C10). Moved from core with the collector's contract (5a.3, #1053); core
//! re-exports it, with [`event`], at its old paths, and keeps the carrier
//! that holds it.
//!
//! A JIT keeps the `Mutator` in a pinned register and reads its words at
//! fixed offsets, so its layout is an ABI. The offsets, the size and the
//! 128-byte alignment are asserted at compile time below, and they freeze
//! after stage 6's spike. Under M:1 a heap has one `Mutator`, in core's
//! `Carrier` beside the interrupt cell that points posters at it, and the
//! carrier's drop is the teardown that keeps them off the freed words
//! (core's `heap/interrupt.rs`, #701).
//!
//! **Live words.** Today only the event words are live:
//! - `reg_limit`, the poll word, which a post zeroes. While nothing is
//!   posted it holds the VM's stack limit (#907), so a frame entry makes
//!   one compare for both: the stack's top against this word. The limit is
//!   an address since #908's 7c, where the stack is a reservation that
//!   never moves: the address its top has at the limit. The limit to put
//!   back after a post is serviced is the carrier's, since every word here
//!   is spoken for;
//! - `pending`, the events the owner posts;
//! - `event`, the events posted from anywhere else: signal handlers, timers,
//!   profilers, and later other carriers;
//! - `ticks`, the polls left until one is due that is counted, not posted
//!   (5e.4, #1057): stress's interval (`PATINA_GC_STRESS`), 0 in every other
//!   mode. SRFI 18's deterministic scheduler counts its quantum in it too.
//!
//! **The embedder's words** (D8 (b) on #1053). Three words in the line's
//! spare bytes are read by Rust alone, never by generated code. This crate
//! stores them; only the embedder, core's carrier, writes them, through
//! [`Mutator::embedder_words`]:
//! - `no_gc_depth`, the open no-collection scopes (core's `NoGcScope`):
//!   nested entries and holders, beneath which nothing collects (#702);
//! - `driver_out`, whether the embedder's one driver (core's `GcDriver`),
//!   the capability to collect, is held (#702);
//! - `live_cx`, the live contexts (core's `Cx`), counted in core's check
//!   builds, where every collection asserts there are none (#703).
//!
//! The balance protocol over them is the embedder's, so no crate above the
//! embedder can unbalance it.
//!
//! **Reserved words.** The rest stay zero until the stage that needs each:
//! - the allocation buffer at 0x00 and the record at 0x50, at 5a: each
//!   collector's to write (Q-N2 (b) on #1053), `MarkRegion`'s through its
//!   space's `bind` once a carrier is bound to it;
//! - the barrier's words, `meta_bias`, `remset_cur` and `remset_soft`, at 7,
//!   and its mode, a cell so a collector can set it through `&Mutator`
//!   (5a.3);
//! - the register stack's `reg_top`, still reserved after 4d.6 and after
//!   4d.7 (decision A4 on #782): the interpreter keeps the stack's top
//!   beside its words;
//! - the words C1 and C10 reserve, so that adding them later breaks no ABI:
//!   `fenced_ap`, `quiesce_epoch` and `handshake`.
//!
//! **The protocol** (§12, OCaml's `domain.c`):
//! - **Owner posts** (allocation, `(gc)` where it cannot collect, finalizers,
//!   decommit): `pending |= bit`, then `reg_limit = 0`.
//! - **Remote posts:** `event.fetch_or(bit)`, then `reg_limit = 0`, both
//!   `SeqCst`.
//! - **Counting.** While `ticks` is not zero, each poll takes one from it
//!   ([`Mutator::tick`]), and the poll that takes the last is due. A check
//!   build's polls count before they read the poll word, which goes on
//!   holding the stack's limit, so that a poll in compiled code can count
//!   as well and return to no slow path for it. A plain build's polls have
//!   no code to count with: there the poll word is held at zero while
//!   `ticks` is not, and the slow path counts.
//! - **Servicing.** A poll whose `reg_limit` reads 0 services what is
//!   posted, then restores the limit through [`Mutator::set_limit`]. Its
//!   fence makes a Dekker pair with a remote post, so no request is ever lost.
//!
//! **Under `threaded`** (#711, `PRD/GC_PRD.md` §18.1), the owner's words are
//! atomics too, read and written relaxed, at the same offsets (`cells`).

use std::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize, Ordering, fence};

use crate::cells::{Bool, I32, Ptr, U8, U32};
use crate::space::sos::BumpBuffer;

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
    /// Empty memory to return, after a pause (§7). Not posted: the slices of
    /// [`Self::SWEEP_PENDING`] end with it (5e.5, #1057).
    pub const DECOMMIT_PENDING: u32 = 1 << 8;
    /// An allocation dipped into the emergency reserve (§8, §17.3).
    pub const HEAP_EXHAUSTED: u32 = 1 << 9;
    /// A register stack to grow (§11.1).
    pub const STACK_GROW: u32 = 1 << 10;
    /// Slices left of the last major's sweep, after its pause (§9.1; 5e.5,
    /// #1057).
    pub const SWEEP_PENDING: u32 = 1 << 11;

    /// Either collection.
    pub const GC: u32 = GC_MINOR | GC_MAJOR;
}

/// One carrier's words, at the offsets of `PRD/GC_PRD.md` §14's table.
///
/// Its address is stable: its embedder holds it at an address that never
/// moves while a poster may reach it, and keeps its holder `!Unpin` (core's
/// `Carrier`, made pinned in the `Rc` the heap and the machines share,
/// #1072, #1096); the heap's interrupt handles point at it (#701). Every
/// word another thread may write is atomic: `reg_limit`, `event`,
/// `safepoint_state` and `handshake`. Relaxed loads and stores of those
/// compile to plain ones, so the atomics cost the owner nothing.
#[repr(C, align(128))]
#[derive(Debug)]
pub struct Mutator {
    /// 0x00. The allocation buffer: its next free byte at 0x00, its end at
    /// 0x08 (5a), the words the inline fast path bumps. One
    /// [`BumpBuffer`] since Q-N2 (b) on #1053, so the space's allocator
    /// takes the carrier's own buffer.
    buffer: BumpBuffer,
    /// 0x10. The metadata table's bias, a per-heap constant the barrier's
    /// fast path loads once (7).
    meta_bias: usize,
    /// 0x18. The store buffer's next free entry (7).
    remset_cur: Ptr<usize>,
    /// 0x20. The store buffer's soft limit (7).
    remset_soft: Ptr<usize>,
    /// 0x28. The running green thread's register-stack top (4d).
    reg_top: Ptr<u64>,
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
    pending: U32,
    /// 0x40. The polls left until a counted one is due, 0 where none is
    /// counted: [`Mutator::tick`].
    ticks: I32,
    /// 0x44. The barrier's mode, read by slow paths only (7): a cell since
    /// 5a.3's PR 5 (D7 (a) on #1053), so a collector sets it through the
    /// `&Mutator` that [`MutatorSet`](crate::MutatorSet) yields.
    barrier_mode: U8,
    /// 0x45. `Running`, `AtSafepoint` or `InSafeRegion`, for the
    /// stop-the-world protocol under N carriers.
    safepoint_state: AtomicU8,
    /// 0x48. The running green thread (9). Until then, the machine whose
    /// compiled code runs (#1441), for what that code calls.
    thread: Ptr<()>,
    /// 0x50. The carrier's record in its collector (Q-N2 (b) on #1053):
    /// what Rust alone reads of its allocation state, and later the heap's
    /// shared part, for helpers. Untyped (D9), so a collector names its own
    /// record; null until [`Collector::bind_mutator`](crate::Collector::bind_mutator)
    /// writes it and after `unbind_mutator` clears it, on a carrier not
    /// shared. A carrier dropped while bound frees it ([`Mutator`]'s drop):
    /// core's carrier is shared with the machines, and outlives its heap's
    /// collector, so nothing can unbind it (5b.5, #1054).
    record: *const (),
    /// 0x58. A `Leaf` helper's error, and the `Oom` status (§8).
    status: U32,
    /// 0x5C. The [`Mutator::mark_redefined`] marks, which compiled code tests
    /// (#1441).
    redefined: U32,
    /// 0x60. Reserved (C1): rule 4's standalone-fence variant, if stage 6
    /// chooses it (§18.2).
    fenced_ap: usize,
    /// 0x68. Reserved (C10): deferred code-memory reuse under N carriers.
    quiesce_epoch: u64,
    /// 0x70. Reserved (C10): the stop-the-world handshake under N carriers.
    handshake: AtomicU32,
    /// 0x74–0x7F. The embedder's words (D8 (b)): Rust's alone.
    embedder: EmbedderWords,
}

/// The words the embedder keeps in its [`Mutator`] for its balance
/// protocol, §14's rows 0x74–0x7C. Reached only through
/// [`Mutator::embedder_words`]; only [`Mutator::new`] makes one.
#[doc(hidden)]
#[repr(C)]
#[derive(Debug)]
pub struct EmbedderWords {
    /// 0x74. The open no-collection scopes. A collection runs only at
    /// depth 0 (`PRD/GC_PRD.md` §11.3).
    no_gc_depth: U32,
    /// 0x78. Whether the embedder's driver is held: one per carrier (C2).
    driver_out: Bool,
    /// 0x7C. The live contexts, where the embedder counts them.
    live_cx: U32,
}

impl EmbedderWords {
    /// The open no-collection scopes.
    #[inline]
    pub fn no_gc_depth(&self) -> u32 {
        self.no_gc_depth.get()
    }

    /// Set the open no-collection scopes.
    #[inline]
    pub fn set_no_gc_depth(&self, depth: u32) {
        self.no_gc_depth.set(depth);
    }

    /// Whether the driver is held.
    #[inline]
    pub fn driver_out(&self) -> bool {
        self.driver_out.get()
    }

    /// Set whether the driver is held.
    #[inline]
    pub fn set_driver_out(&self, out: bool) {
        self.driver_out.set(out);
    }

    /// Set whether the driver is held, answering what it was: one swap
    /// under `threaded`.
    #[inline]
    pub fn replace_driver_out(&self, out: bool) -> bool {
        self.driver_out.replace(out)
    }

    /// The live contexts.
    #[inline]
    pub fn live_cx(&self) -> u32 {
        self.live_cx.get()
    }

    /// Set the live contexts.
    #[inline]
    pub fn set_live_cx(&self, live: u32) {
        self.live_cx.set(live);
    }
}

// The ABI (§14): each offset, the size and the alignment, checked as the
// crate compiles, so moving a word fails the build.
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(offset_of!(Mutator, buffer) == 0x00);
    // `ap` at 0x00 and the limit at 0x08: `BumpBuffer`'s own asserts.
    assert!(size_of::<BumpBuffer>() == 16);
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
    assert!(offset_of!(Mutator, record) == 0x50);
    assert!(offset_of!(Mutator, status) == 0x58);
    assert!(offset_of!(Mutator, redefined) == 0x5C);
    assert!(offset_of!(Mutator, fenced_ap) == 0x60);
    assert!(offset_of!(Mutator, quiesce_epoch) == 0x68);
    assert!(offset_of!(Mutator, handshake) == 0x70);
    assert!(offset_of!(Mutator, embedder) == 0x74);
    assert!(offset_of!(Mutator, embedder.no_gc_depth) == 0x74);
    assert!(offset_of!(Mutator, embedder.driver_out) == 0x78);
    assert!(offset_of!(Mutator, embedder.live_cx) == 0x7C);
    assert!(size_of::<EmbedderWords>() == 12 && align_of::<EmbedderWords>() == 4);
    // The barrier mode is one byte as a cell too, in either build.
    assert!(size_of::<U8>() == 1 && align_of::<U8>() == 1);
    assert!(size_of::<Mutator>() == 0x80);
    assert!(align_of::<Mutator>() == 128);
};

// Never give `Mutator` a method named `take_driver`, `return_driver`,
// `enter_no_gc`, `exit_no_gc`, `enter_cx` or `exit_cx`. Core's `Carrier`
// keeps those `pub(crate)`, and a crate above core that calls one on a
// carrier gets E0624; with a `pub` method of the same name here, auto-deref
// would reach it instead, and bypass core's balance protocol in silence.
impl Mutator {
    /// The offset of `reg_limit`, which a poll reads (`GcAttrs::poll`).
    pub const REG_LIMIT_OFFSET: u16 = std::mem::offset_of!(Mutator, reg_limit) as u16;

    /// The offsets of the allocation buffer's next free byte and of its end,
    /// which compiled code bumps for a pair (#1441).
    pub const BUFFER_OFFSETS: [u16; 2] = [0x00, 0x08];

    /// The offset of the metadata table's bias, for the write barrier (§10).
    pub const META_BIAS_OFFSET: u16 = std::mem::offset_of!(Mutator, meta_bias) as u16;

    /// The offset of the store buffer's next free entry (§10).
    pub const REMSET_CUR_OFFSET: u16 = std::mem::offset_of!(Mutator, remset_cur) as u16;

    /// The offset of the store buffer's soft limit (§10).
    pub const REMSET_SOFT_OFFSET: u16 = std::mem::offset_of!(Mutator, remset_soft) as u16;

    /// The offset of the events the owner posted, 32 bits.
    pub const PENDING_OFFSET: u16 = std::mem::offset_of!(Mutator, pending) as u16;

    /// The offset of the count of [`Self::ticks`], 32 bits.
    pub const TICKS_OFFSET: u16 = std::mem::offset_of!(Mutator, ticks) as u16;

    /// The offset of the marks of [`Self::mark_redefined`], 32 bits.
    pub const REDEFINED_OFFSET: u16 = std::mem::offset_of!(Mutator, redefined) as u16;

    /// `reg_limit` while nothing is posted and the machine has no stack
    /// limit: the largest value, so that a frame entry's `top >= reg_limit`
    /// never fires on it.
    pub const NO_LIMIT: usize = usize::MAX;

    /// A carrier with nothing posted and every reserved word zero.
    #[inline]
    pub fn new() -> Self {
        Self {
            buffer: BumpBuffer::new(),
            meta_bias: 0,
            remset_cur: Ptr::new(std::ptr::null_mut()),
            remset_soft: Ptr::new(std::ptr::null_mut()),
            reg_top: Ptr::new(std::ptr::null_mut()),
            reg_limit: AtomicUsize::new(Self::NO_LIMIT),
            event: AtomicU32::new(0),
            pending: U32::default(),
            ticks: I32::default(),
            barrier_mode: U8::default(),
            safepoint_state: AtomicU8::new(0),
            thread: Ptr::new(std::ptr::null_mut()),
            record: std::ptr::null(),
            status: U32::default(),
            redefined: U32::default(),
            fenced_ap: 0,
            quiesce_epoch: 0,
            handshake: AtomicU32::new(0),
            embedder: EmbedderWords {
                no_gc_depth: U32::default(),
                driver_out: Bool::default(),
                live_cx: U32::default(),
            },
        }
    }

    /// Set `marks` for good, of operations that compiled code has in line: the
    /// program has given another value to a binding of one (#1441). The
    /// embedder says which bit is whose.
    pub fn mark_redefined(&self, marks: u32) {
        self.redefined.set(self.redefined.get() | marks);
    }

    /// The marks set so far.
    pub fn redefined(&self) -> u32 {
        self.redefined.get()
    }

    /// Say which machine runs compiled code: its address, which the embedder
    /// alone reads as more than a number.
    #[inline(always)]
    pub fn set_machine(&self, machine: *const ()) {
        self.thread.set(machine.cast_mut());
    }

    /// The machine that [`Self::set_machine`] was last given.
    #[inline(always)]
    pub fn machine(&self) -> *const () {
        self.thread.get()
    }

    /// The allocation buffer at 0x00, which the inline fast path bumps: a
    /// collector's to refill and retire, through `&Mutator`, since its
    /// words are cells (the `Collector` contract's seventh clause).
    #[inline(always)]
    pub fn buffer(&self) -> &BumpBuffer {
        &self.buffer
    }

    /// The record at 0x50, null where none is bound.
    #[inline(always)]
    pub(crate) fn record(&self) -> *const () {
        self.record
    }

    /// Write the record at 0x50: a plain word, so only through `&mut`, on
    /// a carrier not yet shared (bind before share, D7 (a)).
    #[inline]
    pub(crate) fn set_record(&mut self, record: *const ()) {
        self.record = record;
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
    #[inline]
    pub fn post_remote(&self, bits: u32) {
        self.event.fetch_or(bits, Ordering::SeqCst);
        self.reg_limit.store(0, Ordering::SeqCst);
    }

    /// [`post_remote`](Self::post_remote) through a pointer, for a poster
    /// on another thread (core's `InterruptHandle::post`): the events
    /// already posted from elsewhere and not yet taken. It reaches the two
    /// atomic words without forming a `&Mutator`, whose other words are the
    /// owner's alone.
    ///
    /// # Safety
    ///
    /// - `this` points at a live `Mutator` for the length of the call, and
    ///   carries provenance over the whole of it: it was derived from a
    ///   reference to the `Mutator`, or to a value that holds it.
    /// - Nothing holds a reference to the `Mutator` that claims unique
    ///   access while the call runs: no `&mut Mutator`, and no `&mut` to an
    ///   `Unpin` value that holds it. An embedder that tears down under
    ///   `&mut`, in its `drop`, keeps the holder `!Unpin` while it waits out
    ///   posts in flight, as core's `Carrier` does (#1072). That a `&mut` to
    ///   a `!Unpin` type claims no unique access is what the compiler and
    ///   Miri do today, not a guarantee of the language until
    ///   `UnsafePinned` is stable (core's `Carrier::_pin` says more).
    #[inline]
    pub unsafe fn post_remote_at(this: *const Self, bits: u32) -> u32 {
        // SAFETY: `this` is live, by the caller's guarantee, and nothing
        // claims unique access to it. Each borrow is of one atomic word,
        // which any thread may write through `&`, and none is of the whole
        // `Mutator`.
        let (event, reg_limit) = unsafe { (&(*this).event, &(*this).reg_limit) };
        let before = event.fetch_or(bits, Ordering::SeqCst);
        reg_limit.store(0, Ordering::SeqCst);
        before
    }

    /// Restore the poll word to `limit` once a poll has serviced what it
    /// could, unless something is still posted. The fence orders the store
    /// before the re-read, against a remote post's two stores, so a post
    /// that lands in between is never lost (§12).
    ///
    /// Held at zero in a plain build too while polls are counted
    /// ([`Mutator::set_ticks`]).
    #[inline]
    pub fn set_limit(&self, limit: usize) {
        self.reg_limit.store(limit, Ordering::Relaxed);
        fence(Ordering::SeqCst);
        if self.pending.get() != 0
            || self.event.load(Ordering::Relaxed) != 0
            || (!crate::GC_CHECK && self.ticks.get() != 0)
        {
            self.reg_limit.store(0, Ordering::Relaxed);
        }
    }

    /// Count polls from here on: the `polls`th is due ([`Mutator::tick`]).
    /// 0 counts none. The embedder's to call, where it installs what brings
    /// a collection.
    pub fn set_ticks(&self, polls: i32) {
        debug_assert!(polls >= 0, "a count of polls");
        self.ticks.set(polls);
        if !crate::GC_CHECK && polls != 0 {
            self.reg_limit.store(0, Ordering::Relaxed);
        }
    }

    /// The polls left until a counted one is due, or 0 where none is.
    #[inline]
    pub fn ticks(&self) -> i32 {
        self.ticks.get()
    }

    /// Count one poll, where polls are counted: whether it is the one that
    /// is due, for the caller to post what the count was for.
    #[inline]
    pub fn tick(&self) -> bool {
        let left = self.ticks.get();
        if left == 0 {
            return false;
        }
        self.ticks.set(left - 1);
        left == 1
    }

    /// The poll word as a frame entry reads it: zero while something is
    /// posted, and otherwise the stack's limit, an address, which is
    /// [`Mutator::NO_LIMIT`] where the machine has none (#907).
    #[inline]
    pub fn limit(&self) -> usize {
        self.reg_limit.load(Ordering::Relaxed)
    }

    /// The barrier's mode (`PRD/GC_PRD.md` §14): 0, generational, the only
    /// one before stage 7, which names the others (incremental update,
    /// SATB).
    #[inline]
    pub fn barrier_mode(&self) -> u8 {
        self.barrier_mode.get()
    }

    /// Set the barrier's mode, through the shared reference a collector
    /// holds ([`Collector`](crate::Collector)'s seventh clause).
    ///
    /// # Safety
    ///
    /// The caller is the collector this carrier is bound to
    /// ([`Collector::bind_mutator`](crate::Collector::bind_mutator)), and
    /// sets a mode its barrier's slow paths implement: a slow path trusts
    /// the mode it reads to say which stores it must log. Nothing reads
    /// the mode before stage 7, which may make this method safe.
    #[inline]
    pub unsafe fn set_barrier_mode(&self, mode: u8) {
        self.barrier_mode.set(mode);
    }

    /// Take what was posted from elsewhere, at a poll whose word read 0:
    /// whether a [`SIGNAL`](event::SIGNAL) was among it, for the machine to
    /// raise `&interrupt` (#701). A collection posted from elsewhere joins
    /// the owner's posts, for the poll that may run it; an event no stage
    /// services yet is dropped. The poll word is restored to `limit` unless
    /// something is still posted (core's `Carrier::take_signal` passes the
    /// carrier's stack limit).
    ///
    /// Any poll may take a signal, under a no-collection scope too, where a
    /// collection stays posted.
    #[doc(hidden)]
    #[cold]
    #[inline]
    pub fn take_signal_restoring(&self, limit: usize) -> bool {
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
    /// `limit` unless something else is still posted (core's
    /// `Carrier::collected` passes the carrier's stack limit).
    ///
    /// The embedder's, after the collection it ran. A call from anywhere
    /// else drops a posted collection, which the next allocation over the
    /// threshold posts again.
    #[doc(hidden)]
    #[inline]
    pub fn collected_restoring(&self, limit: usize) {
        self.pending.set(self.pending.get() & !event::GC);
        self.set_limit(limit);
    }

    /// Whether the last major's sweep has slices left.
    #[inline]
    pub fn sweep_posted(&self) -> bool {
        self.pending.get() & event::SWEEP_PENDING != 0
    }

    /// The last slice of a major's sweep ran: take its post, and restore the
    /// poll word as [`Mutator::collected_restoring`] does.
    #[doc(hidden)]
    #[inline]
    pub fn swept_restoring(&self, limit: usize) {
        self.pending.set(self.pending.get() & !event::SWEEP_PENDING);
        self.set_limit(limit);
    }

    /// The open no-collection scopes, as the embedder counts them: zero
    /// where a collection may run.
    #[inline]
    pub fn no_gc_depth(&self) -> u32 {
        self.embedder.no_gc_depth.get()
    }

    /// The live contexts, as the embedder counts them. Core counts them in
    /// its check builds only, so this reads zero in its release builds.
    #[inline]
    pub fn live_cx(&self) -> u32 {
        self.embedder.live_cx.get()
    }

    /// The words the embedder keeps here for its balance protocol, §14's
    /// 0x74–0x7F.
    ///
    /// # Safety
    ///
    /// Only the embedder that owns this `Mutator` (core's `Carrier`) calls
    /// it, and every write through the answer keeps the embedder's
    /// protocol:
    ///
    /// - `no_gc_depth` counts the open scopes beneath which nothing
    ///   collects;
    /// - `driver_out` is set exactly while the one driver lives;
    /// - `live_cx` counts the live contexts, where the embedder counts them.
    ///
    /// The embedder's safe API rests on the first two. Lowering
    /// `driver_out` while a driver lives hands out a second one, and
    /// lowering `no_gc_depth` under an open scope lets a collection run
    /// beneath a nested loop or a holder whose values no root reaches.
    /// Raising either costs liveness only, and `live_cx` feeds only the
    /// embedder's check-build assertion.
    #[doc(hidden)]
    #[inline]
    pub unsafe fn embedder_words(&self) -> &EmbedderWords {
        &self.embedder
    }
}

/// A carrier dropped while still bound frees its record, which only its
/// collector's `unbind` frees otherwise (Q-N2 (b) on #1053). Core's carrier
/// is shared by a pinned `Rc` with the machines and may outlive its heap's
/// collector, so nothing holds it exclusively to unbind it (5b.5, #1054).
/// The record is a box of the collector's, which reads nothing of the
/// spaces as it drops; a buffer it held simply goes with them.
impl Drop for Mutator {
    fn drop(&mut self) {
        if !self.record.is_null() {
            // SAFETY: a non-null record is one `Spaces::bind` made and
            // nothing has freed (`unbind` clears the word as it frees it),
            // and the drop's `&mut` excludes every other reader.
            unsafe { crate::space::sos::free_record(self.record) };
        }
    }
}

impl Default for Mutator {
    fn default() -> Self {
        Self::new()
    }
}

/// A carrier on the heap held by a raw pointer, for the tests' heaps: a
/// holder that moves retags nothing, so the pointer a
/// [`MutatorSet`](crate::MutatorSet) holds stays valid. A `Box<Mutator>`
/// would not do: moving the struct that holds it retags the box unique,
/// which [`MutatorSet::register`](crate::MutatorSet::register)'s contract
/// forbids, and Miri reports.
#[cfg(test)]
pub(crate) struct TestCarrier(std::ptr::NonNull<Mutator>);

#[cfg(test)]
impl TestCarrier {
    pub(crate) fn new() -> Self {
        Self(std::ptr::NonNull::from(Box::leak(Box::new(Mutator::new()))))
    }

    /// The carrier, shared.
    pub(crate) fn get(&self) -> &Mutator {
        // SAFETY: the box `new` leaked, freed only by `drop`.
        unsafe { self.0.as_ref() }
    }

    /// The pointer to register.
    pub(crate) fn ptr(&self) -> std::ptr::NonNull<Mutator> {
        self.0
    }

    /// The carrier, exclusively: to bind it before it is registered, or
    /// unbind it once its set is cleared.
    ///
    /// # Safety
    ///
    /// No reference a set yielded from the pointer is still in use.
    pub(crate) unsafe fn get_mut(&mut self) -> &mut Mutator {
        // SAFETY: the box `new` leaked; the caller keeps the rest.
        unsafe { self.0.as_mut() }
    }
}

#[cfg(test)]
impl Drop for TestCarrier {
    fn drop(&mut self) {
        // SAFETY: the box `new` leaked, freed here once.
        drop(unsafe { Box::from_raw(self.0.as_ptr()) });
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

    /// The poll that takes the last tick is due, once, and none is counted
    /// after it until the count is set again (5e.4, #1057). A check build
    /// leaves the poll word alone meanwhile; a plain one holds it at zero,
    /// whatever restores the limit, so that every poll reaches its slow path.
    #[test]
    fn the_nth_poll_counted_is_due_once() {
        let m = Mutator::new();
        assert!(!m.tick(), "none counted");
        m.set_ticks(3);
        assert_eq!(m.poll_due(), !crate::GC_CHECK);
        m.set_limit(4096);
        assert_eq!(m.limit(), if crate::GC_CHECK { 4096 } else { 0 });
        assert_eq!([m.tick(), m.tick(), m.tick()], [false, false, true]);
        assert_eq!((m.tick(), m.ticks()), (false, 0), "due once");
        m.set_limit(4096);
        assert_eq!(m.limit(), 4096, "nothing is counted");
    }

    /// The remote post through a pointer, the moved `unsafe fn`'s own test
    /// (under Miri too): it answers what was posted before it, and leaves
    /// the poll due with the signal to take.
    #[test]
    fn a_post_through_a_pointer_reaches_the_two_words() {
        let m = Box::new(Mutator::new());
        let p: *const Mutator = &raw const *m;
        // SAFETY: the box is live for both calls, `p` was derived from a
        // reference to the whole `Mutator`, and no `&mut` to it exists.
        let (first, second) = unsafe {
            (
                Mutator::post_remote_at(p, event::SIGNAL),
                Mutator::post_remote_at(p, event::SIGNAL),
            )
        };
        assert_eq!((first, second), (0, event::SIGNAL));
        assert!(m.poll_due());
        assert!(m.take_signal_restoring(Mutator::NO_LIMIT));
        assert!(!m.poll_due());
    }

    /// The barrier mode is a one-byte cell at 0x44, written through a
    /// shared reference (D7 (a) on #1053).
    #[test]
    fn the_barrier_mode_is_a_one_byte_cell_written_through_a_shared_reference() {
        let m = Mutator::new();
        assert_eq!(m.barrier_mode(), 0);
        let r = &m;
        // SAFETY: test-only. Nothing reads the mode as a barrier's: no
        // slow path runs here.
        unsafe { r.set_barrier_mode(2) };
        assert_eq!(m.barrier_mode(), 2);
        // SAFETY: 0x44 is within the `Mutator`, which is 0x80 bytes, and
        // the pointer comes from the local itself; a `Cell<u8>`, or under
        // `threaded` an `AtomicU8`, is a `u8` in layout, and nothing writes
        // it during the read.
        let byte = unsafe { (&raw const m).cast::<u8>().add(0x44).read() };
        assert_eq!(byte, 2);
    }

    /// What the embedder writes through `embedder_words` is what the safe
    /// readers read, and the driver's swap answers what it was.
    #[test]
    fn the_embedder_words_are_the_readers_words() {
        let m = Mutator::new();
        // SAFETY: this test owns the `Mutator` and is its only embedder; it
        // puts every word back before it ends.
        let words = unsafe { m.embedder_words() };
        assert_eq!(
            (m.no_gc_depth(), m.live_cx(), words.driver_out()),
            (0, 0, false)
        );
        words.set_no_gc_depth(3);
        words.set_live_cx(2);
        assert!(!words.replace_driver_out(true));
        assert!(words.replace_driver_out(true));
        assert_eq!(
            (m.no_gc_depth(), m.live_cx(), words.driver_out()),
            (3, 2, true)
        );
        assert_eq!((words.no_gc_depth(), words.live_cx()), (3, 2));
        words.set_no_gc_depth(0);
        words.set_live_cx(0);
        words.set_driver_out(false);
        assert_eq!(
            (m.no_gc_depth(), m.live_cx(), words.driver_out()),
            (0, 0, false)
        );
    }
}
