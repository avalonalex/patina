//! A reservation of address space (#908, `PRD/GC_PRD.md` §11.1 and §17.3,
//! K13): one range of memory that never moves, takes physical pages as they
//! are written, and gives them back a range at a time.
//!
//! The VM's register stack lives in one, so that a frame's address holds
//! for the frame's life (#908's 7c: `patina-vm`'s `types/frame_stack.rs`),
//! and each heap holds one since 5a.2's third PR, placed between 2³⁶ and
//! 2⁴⁸ ([`Reservation::placed`]), from which objects are allocated once
//! pairs move into blocks at stage 5b (#1054; 5a.5's spaces are tested on a
//! model first). The module moved here
//! from `patina-core`, which re-exports it at its old path, at 5a.2
//! (#1053), and makes its calls of the system through
//! [`VirtualMemory`] since: a mapping, [`crate::vm::Mmap`], or an
//! allocation, [`crate::vm::VecBacked`], as [`default_vm`] picks.
//!
//! - **Reserving** makes one private anonymous mapping, read-write, with
//!   `MAP_NORESERVE` on Linux, where the kernel's heuristic would refuse a
//!   mapping larger than memory and swap that asked to be accounted.
//!   Nothing is committed: a page becomes the process's when it is first
//!   written, and reads as zero until then. Where the system refuses the
//!   size asked for (a soft `RLIMIT_AS`, strict overcommit, an address
//!   space already full), the reservation is made at half of it, and half
//!   again, down to a floor, rather than fail: [`Reservation::size`] says
//!   what there is. By halves, since what a smaller reservation leaves is
//!   for the allocations that follow it (the heap's arenas are `malloc`'d
//!   until stage 5e).
//! - **Decommitting** a range gives back the whole pages inside it, which
//!   read as zero the next time they are touched. On Linux it is
//!   `madvise(MADV_DONTNEED)`, which splits no mapping. Elsewhere on unix
//!   it is a fresh mapping placed over the range, `mmap(MAP_FIXED)`, the
//!   one call that returns the pages on macOS (measured below).
//! - **No guard page.** Whoever writes into a reservation checks its end
//!   first (`PRD/GC_PRD.md` §11.1's frame-entry check).
//! - **Targets other than unix**, which CI does not build, and Miri get one
//!   zeroed allocation of the size, and a decommit there zeroes the pages
//!   and gives nothing back. The tests run that backing on unix too.
//!
//! **What returns pages on macOS.** 256 MiB written in an 8 GiB mapping,
//! then one call over the 256 MiB, on macOS 27.2 (an M4 Pro; 2026-11-24).
//! The footprint is `proc_pid_rusage`'s `ri_phys_footprint`, which
//! `(gc-stats)` reports as `resident-bytes`:
//!
//! | call | footprint | resident size | pages `mincore` finds | contents |
//! |---|---|---|---|---|
//! | none | 257.3 MiB | 257.7 MiB | all 16,384 | kept |
//! | `madvise(MADV_DONTNEED)` | 257.3 MiB | 257.7 MiB | all | kept |
//! | `madvise(MADV_FREE)` | 257.3 MiB | 257.7 MiB | all | kept |
//! | `madvise(MADV_FREE_REUSABLE)` | 1.3 MiB | 257.7 MiB | all | kept |
//! | `mmap(MAP_FIXED)` over the range | 1.1 MiB | 1.7 MiB | none | zero |
//!
//! `MADV_FREE_REUSABLE` takes the pages out of the footprint and leaves
//! them out when they are written again (1.3 MiB after the 256 MiB was
//! rewritten), until a `MADV_FREE_REUSE` says they are back in use, which
//! every push into them would owe the kernel. The fresh mapping took 1.7 ms
//! for the 256 MiB, and writing the range again 12 ms, 47 µs a MiB, against
//! 0.1 ms for pages still there. An 8 GiB mapping is 64 map entries there
//! from the start, and 75 after a thousand such calls at as many places.

use crate::vm::{VirtualMemory, default_vm};
use crate::word::Address;
use std::io;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A range of address space that is this value's until it is dropped: the
/// same address throughout, readable and writable from end to end, zero
/// where it has not been written since it was reserved or decommitted.
///
/// It hands out no reference: a user reads and writes through
/// [`Self::base`], in unsafe code that keeps to [`Self::size`], and that
/// holds no reference into a range across a [`Self::decommit`] of it.
#[derive(Debug)]
pub struct Reservation {
    base: NonNull<u8>,
    size: usize,
    /// What the range came from, which gives it back.
    vm: Box<dyn VirtualMemory>,
}

impl Reservation {
    /// Reserve `wanted` bytes, rounded up to a whole number of pages, or as
    /// much of that as the system gives: on a refusal half the size is
    /// tried, and half of that, and at last `floor`, which is also what is
    /// reserved where less than it is wanted. An error is the system's
    /// refusal of the floor. The memory is [`default_vm`]'s.
    pub fn new(wanted: usize, floor: usize) -> io::Result<Self> {
        Self::new_in(default_vm(), wanted, floor)
    }

    /// [`Self::new`] from `vm`, at the first size it does not refuse:
    /// `wanted`, then halves while above `floor`, then `floor`, each a whole
    /// number of pages. Safe for any `vm`: [`VirtualMemory`] is an unsafe trait,
    /// whose implementations promise what a reservation's users rely on.
    ///
    /// # Panics
    ///
    /// If `vm`'s page is outside [`VirtualMemory`]'s bounds, which no
    /// implementation keeping its contract answers.
    pub fn new_in(vm: Box<dyn VirtualMemory>, wanted: usize, floor: usize) -> io::Result<Self> {
        let page = checked_page(&*vm);
        let (base, size) = reserve_with(wanted, floor, page, |size| vm.reserve(size, None))?;
        Ok(Self::made(base, size, vm))
    }

    /// [`Self::new_in`], placed (5a.2, #1053; `PRD/study/gc/design/DESIGN.md`
    /// Appendix E.5): the heap's reservation, whose base is at least
    /// [`PLACEMENT_LOWEST`] and whose end is at most [`PLACEMENT_END`].
    ///
    /// At each size [`Self::new_in`] tries, it asks for the region at a hint, up to
    /// [`PLACEMENT_TRIES`] times: [`PLACEMENT_START`] and a whole number of
    /// sizes past it, below [`PLACEMENT_HINT_END`], the number taken from a
    /// cursor of the process's, so that heaps made on many threads at once
    /// ask for different places. A region outside the window is given back
    /// and the next hint tried. After the hinted tries one region is asked
    /// for with no hint, and taken if it is inside the window. A refusal of
    /// a size moves to the next, as [`Self::new_in`] does.
    ///
    /// A memory that does not honour hints ([`VirtualMemory::honours_hints`],
    /// an allocation) is not placed: the region is [`Self::new_in`]'s, where
    /// the allocator puts it. So is a reservation on a target whose
    /// addresses are not 64 bits wide.
    ///
    /// # Errors
    ///
    /// [`ReserveError::Refused`], the system's refusal of the floor;
    /// [`ReserveError::Misplaced`], where the unhinted try at a size also
    /// fell outside the window.
    ///
    /// # Panics
    ///
    /// As [`Self::new_in`].
    pub fn placed(
        vm: Box<dyn VirtualMemory>,
        wanted: usize,
        floor: usize,
    ) -> Result<Self, ReserveError> {
        let page = checked_page(&*vm);
        if !vm.honours_hints() || cfg!(not(target_pointer_width = "64")) {
            return Self::new_in(vm, wanted, floor).map_err(ReserveError::Refused);
        }
        let mut counts = PlacementStats::default();
        let made = place_with(
            wanted,
            floor,
            page,
            || CURSOR.fetch_add(1, Ordering::Relaxed),
            |size, hint| vm.reserve(size, hint),
            |base, size| {
                // SAFETY: a region `vm.reserve` just answered for `size`
                // bytes, outside the window, which nothing has used; it is
                // given back once, here, and dropped.
                unsafe { vm.release(base, size) }
            },
            &mut counts,
        );
        counts.add_to_process();
        let (base, size) = made?;
        Ok(Self::made(base, size, vm))
    }

    /// A reservation of the region `vm` answered, counted live until it is
    /// dropped.
    fn made(base: NonNull<u8>, size: usize, vm: Box<dyn VirtualMemory>) -> Self {
        LIVE.fetch_add(1, Ordering::Relaxed);
        Self { base, size, vm }
    }

    /// The first byte: aligned to its memory's page, so at least to a word
    /// ([`MIN_PAGE`]), and the same for the reservation's life. The pointer
    /// is tied to no borrow of the reservation: a user who makes a
    /// reference from it ends it before a [`Self::decommit`] of a
    /// range it covers, and before the reservation is dropped.
    #[inline]
    pub fn base(&self) -> NonNull<u8> {
        self.base
    }

    /// The reservation's size in bytes, a whole number of pages: what was
    /// asked for, or less where the system refused that.
    #[inline]
    pub fn size(&self) -> usize {
        self.size
    }

    /// Whether `address` is one of the reservation's bytes.
    #[inline]
    pub fn contains(&self, address: Address) -> bool {
        address.get().wrapping_sub(self.base.addr().get()) < self.size
    }

    /// Returns where `end`, in bytes from the base, is within the
    /// reservation; past it, stops the process with one line on stderr (ruling T2-5 (a)
    /// on #1052: filling the heap's reservation aborts with a diagnostic
    /// until stage 5e fits it). Whatever claims room in the heap's
    /// reservation checks the claim's end here first (5a.5's frontier);
    /// the diagnostic names the heap's. The VM's register stack does not
    /// call it: it refuses a frame at limits of its own (`StackExhausted`,
    /// which a handler may catch, then `StackOverflow` at its hard cap).
    ///
    /// An abort, not a panic: a `catch_unwind` above the claim would go on
    /// with the claim half made. So the diagnostic is written with its
    /// error dropped, where `eprintln!` would panic on one (a broken pipe,
    /// with `SIGPIPE` ignored as Rust ignores it). It skips the exit flush
    /// of the file ports a program left open (#786), as any abort does.
    #[inline]
    pub fn ensure_within(&self, end: usize) {
        if end > self.size {
            reservation_full(self.size, end)
        }
    }

    /// Give back the whole pages inside `range`, which is in bytes from
    /// the base: what they held is gone, and they read as zero. A page the
    /// range covers only in part keeps its bytes, so a range with no whole
    /// page in it does nothing. It takes the reservation exclusively:
    /// nothing may be reading a page while it goes.
    ///
    /// An error is the system's. After one, each page of the range is as
    /// it was or reads as zero: the call may have given some back first.
    ///
    /// # Panics
    ///
    /// If the range ends past the reservation or before it starts.
    pub fn decommit(&mut self, range: Range<usize>) -> io::Result<()> {
        assert!(
            range.start <= range.end && range.end <= self.size,
            "decommit of {range:?} in a reservation of {} bytes",
            self.size
        );
        let page = self.vm.page_size();
        debug_assert!(page.is_power_of_two(), "a page of {page} bytes");
        let start = range.start.next_multiple_of(page);
        let end = range.end & !(page - 1);
        if start >= end {
            return Ok(());
        }
        // SAFETY: `start < end <= self.size`, so the address is inside the
        // reservation.
        let first = unsafe { self.base.add(start) };
        // SAFETY: `start` and `end` are multiples of the page, the same on
        // every call by `VirtualMemory`'s contract, inside the region
        // `self.vm` reserved, which is live while `self` is. No reference
        // into the range is live: the reservation hands out none, a user
        // who made one from `base` ended it first (`base`'s contract), and
        // `&mut self` keeps this call from overlapping a read or write
        // through `&self`.
        unsafe { self.vm.decommit(first, end - start) }
    }

    /// Make the whole pages inside `range`, in bytes from the base,
    /// inaccessible where `access` is false, so that a read or write of
    /// them faults and stops the process; or readable and writable again,
    /// with what they held, where it is true. A page the range covers only
    /// in part is left as it is. The check builds protect wholly free runs
    /// of blocks with it (5b.1, #1054). An error is the system's, or
    /// [`io::ErrorKind::Unsupported`] from a memory that cannot protect
    /// ([`crate::vm::VecBacked`]); after one, each page is as it was or
    /// changed.
    ///
    /// # Safety
    ///
    /// While a page of the range is inaccessible, nothing reads or writes
    /// it and no reference into it is live: unlike [`Self::decommit`],
    /// which takes the reservation exclusively, this takes it shared, so
    /// the caller keeps the rule.
    ///
    /// # Panics
    ///
    /// If the range ends past the reservation or before it starts.
    pub unsafe fn protect(&self, range: Range<usize>, access: bool) -> io::Result<()> {
        assert!(
            range.start <= range.end && range.end <= self.size,
            "protect of {range:?} in a reservation of {} bytes",
            self.size
        );
        let page = self.vm.page_size();
        let start = range.start.next_multiple_of(page);
        let end = range.end & !(page - 1);
        if start >= end {
            return Ok(());
        }
        // SAFETY: `start < end <= self.size`, so the address is inside the
        // reservation.
        let first = unsafe { self.base.add(start) };
        // SAFETY: whole pages inside the region `self.vm` reserved, live
        // while `self` is; the caller's contract keeps every reference out
        // of them while they are inaccessible.
        unsafe { self.vm.protect(first, end - start, access) }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        // SAFETY: `base` and `size` are the region `self.vm` reserved, given
        // back here once, and nothing reads it after its owner is dropped.
        unsafe { self.vm.release(self.base, self.size) }
        LIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

/// `vm`'s page, checked within [`VirtualMemory`]'s bounds.
///
/// # Panics
///
/// If it is outside them, which no implementation keeping its contract
/// answers.
fn checked_page(vm: &dyn VirtualMemory) -> usize {
    let page = vm.page_size();
    assert!(
        page.is_power_of_two() && (MIN_PAGE..=MAX_PAGE).contains(&page),
        "a page of {page} bytes"
    );
    page
}

/// The diagnostic [`Reservation::ensure_within`] stops the process with:
/// `end` bytes from the base asked for, in a reservation of `size`. How the
/// size was chosen is core's (`heap::reservation::heap_reservation`), and
/// differs with the memory, so the line gives the two numbers alone.
struct Full {
    size: usize,
    end: usize,
}

impl std::fmt::Display for Full {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { size, end } = self;
        write!(
            f,
            "patina: the heap's address-space reservation is full: {end} bytes \
             needed, {size} reserved; the heap cannot grow past it until stage \
             5e (#1057)"
        )
    }
}

/// Out of line and cold, so that the check inlined at every claim is a
/// compare and a branch.
#[cold]
#[inline(never)]
fn reservation_full(size: usize, end: usize) -> ! {
    use std::io::Write as _;
    // The error is dropped: the process stops either way, and `eprintln!`
    // would unwind instead (`ensure_within`).
    let _ = writeln!(io::stderr(), "{}", Full { size, end });
    std::process::abort()
}

/// The least page a [`VirtualMemory`] may answer: a word's alignment, so
/// that a page-aligned base is aligned for the words its users keep there.
pub const MIN_PAGE: usize = align_of::<u64>();

/// The greatest page a [`VirtualMemory`] may answer: 1 GiB, the largest
/// page any system maps, and far below the size past which a reservation
/// would have no positive whole number of pages to try.
pub const MAX_PAGE: usize = 1 << 30;

/// Reserve through `map`, which answers the address of a size or the
/// system's refusal of it, at the first of [`sizes`] it does not refuse.
/// The address and the size it was given at, or the refusal of the floor.
fn reserve_with(
    wanted: usize,
    floor: usize,
    page: usize,
    mut map: impl FnMut(usize) -> io::Result<NonNull<u8>>,
) -> io::Result<(NonNull<u8>, usize)> {
    let mut refusal = None;
    for size in sizes(wanted, floor, page) {
        match map(size) {
            Ok(base) => return Ok((base, size)),
            Err(error) => refusal = Some(error),
        }
    }
    Err(refusal.expect("at least the floor is tried"))
}

/// The sizes a reservation is tried at, in order: `wanted`, then half of
/// the size before while that is above `floor`, then `floor`. Each is a
/// positive whole number of pages of `page` bytes, a power of two, and at
/// most the largest an allocation may be, `isize::MAX` rounded down to a
/// page; `wanted` and `floor` are rounded up to one, a half down.
fn sizes(wanted: usize, floor: usize, page: usize) -> impl Iterator<Item = usize> {
    let largest = isize::MAX.unsigned_abs() & !(page - 1);
    let pages = |bytes: usize| {
        bytes
            .max(1)
            .checked_next_multiple_of(page)
            .map_or(largest, |bytes| bytes.min(largest))
    };
    let floor = pages(floor);
    std::iter::successors(Some(pages(wanted).max(floor)), move |&size| {
        (size > floor).then(|| ((size / 2) & !(page - 1)).max(floor))
    })
}

/// Where [`Reservation::placed`] asks first: 1 TiB.
pub const PLACEMENT_START: u64 = 1 << 40;

/// The end of the range the hints walk: 128 TiB, the top of x86-64 Linux's
/// 47-bit user address space.
pub const PLACEMENT_HINT_END: u64 = 1 << 47;

/// The least base a placed reservation is taken at: 64 GiB. An arena
/// reference is `index << 3 | tag`, below 2³⁵, and stages 5b–5e tell a block
/// address from one by `raw ≥ 2³⁶` (DESIGN Appendix E.5's transitional
/// encoding), while unasked 2 MiB and 64 MiB mappings landed below 2³⁵ on
/// macOS (DESIGN's probe). The rule goes with the arenas at 5e.
pub const PLACEMENT_LOWEST: u64 = 1 << 36;

/// The greatest end a placed reservation is taken at: 256 TiB, a 48-bit
/// address space.
pub const PLACEMENT_END: u64 = 1 << 48;

/// The hinted tries at each size before the one unhinted try.
pub const PLACEMENT_TRIES: u32 = 16;

/// The number of the next hint, shared by every heap of the process: an aid
/// to placement, not the collector's state. It wraps through the hints'
/// range ([`hint`]).
static CURSOR: AtomicUsize = AtomicUsize::new(0);

/// The reservations alive in the process, of every kind: the teardown test's
/// count ([`live_reservations`]).
static LIVE: AtomicUsize = AtomicUsize::new(0);

/// The process's [`PlacementStats`], each a running total.
static PLACED_HINTED: AtomicUsize = AtomicUsize::new(0);
static PLACED_AT_HINT: AtomicUsize = AtomicUsize::new(0);
static PLACED_UNHINTED: AtomicUsize = AtomicUsize::new(0);
static MISSES: AtomicUsize = AtomicUsize::new(0);
static REFUSED: AtomicUsize = AtomicUsize::new(0);

/// How [`Reservation::placed`] has fared in this process: the instrument the
/// `many_heaps` example prints, which shows whether a system honours the
/// hints at 2⁴⁰ (#1053). Each field is a total since the process began.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlacementStats {
    /// Reservations taken from a hinted try.
    pub placed_hinted: usize,
    /// Of those, the ones placed at the hint itself.
    pub placed_at_hint: usize,
    /// Reservations taken from the unhinted try.
    pub placed_unhinted: usize,
    /// Regions given back for falling outside the window.
    pub misses: usize,
    /// Sizes the system refused: each refusal moves to the next smaller
    /// size, but for the floor's, which ends the search.
    pub refused: usize,
}

impl PlacementStats {
    /// Add these counts to the process's.
    fn add_to_process(&self) {
        for (total, count) in [
            (&PLACED_HINTED, self.placed_hinted),
            (&PLACED_AT_HINT, self.placed_at_hint),
            (&PLACED_UNHINTED, self.placed_unhinted),
            (&MISSES, self.misses),
            (&REFUSED, self.refused),
        ] {
            total.fetch_add(count, Ordering::Relaxed);
        }
    }
}

/// The process's placement counts so far.
#[doc(hidden)]
pub fn placement_stats() -> PlacementStats {
    PlacementStats {
        placed_hinted: PLACED_HINTED.load(Ordering::Relaxed),
        placed_at_hint: PLACED_AT_HINT.load(Ordering::Relaxed),
        placed_unhinted: PLACED_UNHINTED.load(Ordering::Relaxed),
        misses: MISSES.load(Ordering::Relaxed),
        refused: REFUSED.load(Ordering::Relaxed),
    }
}

/// How many reservations of any kind are alive in the process: made and not
/// yet dropped.
#[doc(hidden)]
pub fn live_reservations() -> usize {
    LIVE.load(Ordering::Relaxed)
}

/// Why [`Reservation::placed`] made no reservation.
#[derive(Debug)]
pub enum ReserveError {
    /// The system refused the floor: the last refusal.
    Refused(io::Error),
    /// The unhinted try at `size` answered `base`, outside the window, after
    /// every hinted try at that size had too.
    Misplaced {
        /// The size tried, in bytes.
        size: usize,
        /// Where the system put it.
        base: usize,
    },
}

impl std::fmt::Display for ReserveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(error) => write!(f, "the system refused the reservation: {error}"),
            Self::Misplaced { size, base } => write!(
                f,
                "no place for a reservation of {size} bytes between {PLACEMENT_LOWEST:#x} and \
                 {PLACEMENT_END:#x}: {PLACEMENT_TRIES} hints were not honoured, and the system \
                 put it at {base:#x} unasked"
            ),
        }
    }
}

impl std::error::Error for ReserveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Refused(error) => Some(error),
            Self::Misplaced { .. } => None,
        }
    }
}

/// The hint of number `k` for a region of `size` bytes: [`PLACEMENT_START`]
/// and a whole number of sizes past it, so that the hints of one size never
/// overlap, wrapping so that the region ends at or below
/// [`PLACEMENT_HINT_END`]. A size larger than the whole range is asked for
/// at its start.
fn hint(k: usize, size: usize) -> usize {
    let (start, end) = (PLACEMENT_START as usize, PLACEMENT_HINT_END as usize);
    let slots = ((end - start) / size).max(1);
    start + (k % slots) * size
}

/// Whether a region at `base` of `size` bytes lies in the window.
fn in_window(base: usize, size: usize) -> bool {
    base as u64 >= PLACEMENT_LOWEST
        && base
            .checked_add(size)
            .is_some_and(|end| end as u64 <= PLACEMENT_END)
}

/// [`Reservation::placed`]'s search, through `map`, which answers a region of
/// a size near a hint or the system's refusal of the size, and `unmap`, which
/// gives one back; `next` answers the number of the next hint. The region
/// and its size, or why there is none. `counts` is told what happened.
fn place_with(
    wanted: usize,
    floor: usize,
    page: usize,
    mut next: impl FnMut() -> usize,
    mut map: impl FnMut(usize, Option<NonZeroUsize>) -> io::Result<NonNull<u8>>,
    mut unmap: impl FnMut(NonNull<u8>, usize),
    counts: &mut PlacementStats,
) -> Result<(NonNull<u8>, usize), ReserveError> {
    let mut refusal = None;
    'sizes: for size in sizes(wanted, floor, page) {
        for _ in 0..PLACEMENT_TRIES {
            let hint = hint(next(), size);
            match map(size, NonZeroUsize::new(hint)) {
                // A mapping that is refused near a hint is refused anywhere:
                // the hint is advice, so the size is too large to map.
                Err(error) => {
                    counts.refused += 1;
                    refusal = Some(error);
                    continue 'sizes;
                }
                Ok(base) if in_window(base.addr().get(), size) => {
                    counts.placed_hinted += 1;
                    counts.placed_at_hint += usize::from(base.addr().get() == hint);
                    return Ok((base, size));
                }
                Ok(base) => {
                    unmap(base, size);
                    counts.misses += 1;
                }
            }
        }
        match map(size, None) {
            Err(error) => {
                counts.refused += 1;
                refusal = Some(error);
            }
            Ok(base) if in_window(base.addr().get(), size) => {
                counts.placed_unhinted += 1;
                return Ok((base, size));
            }
            Ok(base) => {
                unmap(base, size);
                return Err(ReserveError::Misplaced {
                    size,
                    base: base.addr().get(),
                });
            }
        }
    }
    Err(ReserveError::Refused(
        refusal.expect("at least the floor is tried"),
    ))
}

// The sizes these tests ask for and reckon with, the main stack's 8 GiB
// ceiling and more, are a 64-bit address space's.
#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::vm::Mmap;
    use crate::vm::VecBacked;
    use crate::vm::page_size;
    use std::num::NonZeroUsize;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    const KIB: usize = 1 << 10;
    const MIB: usize = 1 << 20;
    const GIB: usize = 1 << 30;

    /// The main stack's bounds (`crate::budget`), as a reservation's.
    const CEILING: usize = crate::budget::STACK_CAP_CEILING as usize;
    const FLOOR: usize = crate::budget::STACK_CAP_FLOOR as usize;

    fn tried(wanted: usize, floor: usize, page: usize) -> Vec<usize> {
        sizes(wanted, floor, page).collect()
    }

    #[test]
    fn the_sizes_tried_fall_by_halves_to_the_floor() {
        let page = 16 * KIB;
        assert_eq!(
            tried(CEILING, FLOOR, page),
            [
                8 * GIB,
                4 * GIB,
                2 * GIB,
                GIB,
                512 * MIB,
                256 * MIB,
                128 * MIB,
                64 * MIB,
                32 * MIB,
                16 * MIB,
                8 * MIB,
                4 * MIB,
                2 * MIB
            ]
        );
        // A size that is no power of two: its halves, and the floor last
        // where a half falls below it.
        assert_eq!(
            tried(6 * GIB, GIB, page),
            [6 * GIB, 3 * GIB, 3 * GIB / 2, GIB]
        );
        // The floor alone, where no more is wanted, or less.
        assert_eq!(tried(FLOOR, FLOOR, page), [FLOOR]);
        assert_eq!(tried(MIB, FLOOR, page), [FLOOR]);
        assert_eq!(tried(0, FLOOR, page), [FLOOR]);
        // At least a page, where neither asks for one.
        assert_eq!(tried(0, 0, page), [page]);
        assert_eq!(tried(1, 0, page), [page]);
        // The size and the floor are rounded up to a page, and a half down.
        assert_eq!(tried(page + 1, 1, page), [2 * page, page]);
        assert_eq!(tried(5 * page, page + 1, page), [5 * page, 2 * page]);
        assert_eq!(tried(7 * page, 0, page), [7 * page, 3 * page, page]);
        assert_eq!(tried(3 * 4096, 4096, 4096), [3 * 4096, 4096]);
    }

    #[test]
    fn no_size_tried_is_larger_than_an_allocation_may_be() {
        let page = 16 * KIB;
        let largest = isize::MAX.unsigned_abs() & !(page - 1);
        for wanted in [usize::MAX, usize::MAX - 1, largest + 1, largest] {
            let sizes = tried(wanted, FLOOR, page);
            assert_eq!(sizes[0], largest, "{wanted:#x}");
            assert_eq!(sizes.last(), Some(&FLOOR), "{wanted:#x}");
        }
        assert_eq!(tried(usize::MAX, usize::MAX, page), [largest]);
        for wanted in [0, 1, page - 1, page, 3 * page + 5, CEILING, usize::MAX] {
            for floor in [0, 1, page, FLOOR, GIB + 1, usize::MAX] {
                for page in [4 * KIB, 16 * KIB, 64 * KIB] {
                    let sizes = tried(wanted, floor, page);
                    let largest = isize::MAX.unsigned_abs() & !(page - 1);
                    let least = floor.max(1).min(largest);
                    assert!(sizes.len() <= usize::BITS as usize + 1);
                    for pair in sizes.windows(2) {
                        assert!(pair[0] > pair[1], "{wanted:#x} {floor:#x}: {sizes:x?}");
                    }
                    for size in &sizes {
                        assert!(
                            *size >= least && *size <= largest && size.is_multiple_of(page),
                            "{wanted:#x} {floor:#x} {page:#x}: {size:#x}"
                        );
                    }
                    assert!(sizes[0] >= wanted.min(largest));
                    assert!(*sizes.last().unwrap() < least.saturating_add(page));
                }
            }
        }
    }

    /// A mapper that refuses every size above `limit`, as an address-space
    /// limit does, and notes each size it was asked for.
    fn under(
        limit: usize,
        asked: &mut Vec<usize>,
    ) -> impl FnMut(usize) -> io::Result<NonNull<u8>> + '_ {
        move |size| {
            asked.push(size);
            if size > limit {
                Err(io::Error::other(format!("{size} refused")))
            } else {
                Ok(NonNull::dangling())
            }
        }
    }

    #[test]
    fn a_refused_size_is_tried_again_at_half() {
        let page = 16 * KIB;
        for (limit, got, attempts) in [
            (usize::MAX, 8 * GIB, 1),
            (8 * GIB, 8 * GIB, 1),
            (8 * GIB - 1, 4 * GIB, 2),
            (4 * GIB, 4 * GIB, 2),
            (3 * GIB, 2 * GIB, 3),
            (GIB + page, GIB, 4),
            (100 * MIB, 64 * MIB, 8),
            (FLOOR, FLOOR, 13),
        ] {
            let mut asked = Vec::new();
            let (_, size) =
                reserve_with(CEILING, FLOOR, page, under(limit, &mut asked)).expect("a size fits");
            assert_eq!(size, got, "under {limit:#x}");
            assert_eq!(asked.len(), attempts, "under {limit:#x}: {asked:x?}");
            assert_eq!(asked, tried(CEILING, FLOOR, page)[..attempts]);
        }
    }

    #[test]
    fn a_refusal_of_the_floor_is_the_error() {
        let page = 16 * KIB;
        let mut asked = Vec::new();
        let error = reserve_with(CEILING, FLOOR, page, under(FLOOR - 1, &mut asked))
            .expect_err("nothing fits");
        assert_eq!(asked, tried(CEILING, FLOOR, page), "every size was tried");
        assert_eq!(
            error.to_string(),
            format!("{FLOOR} refused"),
            "the last refusal"
        );
    }

    /// The build's memory, refusing every size above `limit` and counting
    /// the regions it gives back; and, where `page` is set, answering that
    /// as its page.
    #[derive(Debug)]
    struct Counted {
        inner: Box<dyn VirtualMemory>,
        limit: usize,
        page: Option<usize>,
        asked: Arc<Mutex<Vec<usize>>>,
        released: Arc<AtomicUsize>,
    }

    impl Counted {
        fn new(limit: usize) -> Self {
            Self {
                inner: default_vm(),
                limit,
                page: None,
                asked: Arc::default(),
                released: Arc::default(),
            }
        }
    }

    // SAFETY: every region it answers is its inner memory's, which it
    // decommits and releases through that memory, so the inner memory's
    // promises are its own. Its page is the inner memory's, except in the
    // test that sets one out of bounds to see it refused before any region
    // is made.
    unsafe impl VirtualMemory for Counted {
        fn page_size(&self) -> usize {
            self.page.unwrap_or_else(|| self.inner.page_size())
        }

        fn reserve(&self, size: usize, hint: Option<NonZeroUsize>) -> io::Result<NonNull<u8>> {
            assert_eq!(hint, None, "a reservation of the stack's asks for no place");
            self.asked.lock().unwrap().push(size);
            if size > self.limit {
                return Err(io::Error::other(format!("{size} refused")));
            }
            self.inner.reserve(size, None)
        }

        unsafe fn decommit(&self, first: NonNull<u8>, len: usize) -> io::Result<()> {
            // SAFETY: the caller's contract, for a region the inner memory
            // reserved.
            unsafe { self.inner.decommit(first, len) }
        }

        unsafe fn release(&self, base: NonNull<u8>, size: usize) {
            self.released.fetch_add(1, Ordering::Relaxed);
            // SAFETY: the caller's contract, for a region the inner memory
            // reserved.
            unsafe { self.inner.release(base, size) }
        }

        fn honours_hints(&self) -> bool {
            self.inner.honours_hints()
        }

        fn lazy(&self) -> bool {
            self.inner.lazy()
        }
    }

    fn read(reservation: &Reservation, at: usize) -> u8 {
        assert!(at < reservation.size());
        // SAFETY: inside the reservation, which is readable throughout.
        unsafe { reservation.base().add(at).read() }
    }

    fn write(reservation: &mut Reservation, at: usize, byte: u8) {
        assert!(at < reservation.size());
        // SAFETY: inside the reservation, which is writable throughout and
        // held exclusively.
        unsafe { reservation.base().add(at).write(byte) }
    }

    /// How many of the pages of `range`, whole pages from the base, are in
    /// memory.
    #[cfg(unix)]
    fn resident(reservation: &Reservation, range: Range<usize>) -> usize {
        let page = page_size();
        assert!(range.start.is_multiple_of(page) && range.end.is_multiple_of(page));
        let mut pages = vec![0u8; range.len() / page];
        // SAFETY: the range is whole pages of the reservation, and the
        // vector has a byte for each.
        let status = unsafe {
            libc::mincore(
                reservation.base().add(range.start).as_ptr().cast(),
                range.len(),
                pages.as_mut_ptr().cast(),
            )
        };
        assert_eq!(status, 0, "mincore: {}", io::Error::last_os_error());
        pages.iter().filter(|page| *page & 1 != 0).count()
    }

    /// The offsets below `len` a test writes and reads back: every one, or
    /// under Miri, which took minutes over them a byte at a time (16 KiB
    /// pages on macOS), those within two bytes of a page's edge or of one of
    /// `edges`, and every 97th.
    fn offsets(len: usize, edges: &[usize]) -> Vec<usize> {
        if cfg!(not(miri)) {
            return (0..len).collect();
        }
        let page = page_size();
        let near = |at: usize| at.saturating_sub(2)..(at + 3).min(len);
        let mut offsets: Vec<usize> = (0..=len)
            .step_by(page)
            .chain(edges.iter().copied())
            .flat_map(near)
            .chain((0..len).step_by(97))
            .collect();
        offsets.sort_unstable();
        offsets.dedup();
        offsets
    }

    /// Write every byte of sixteen pages, decommit a range that starts and
    /// ends inside a page, and read all sixteen back: the whole pages
    /// inside the range are zero, and every byte outside them is as
    /// written, the rest of the two pages the range cuts among them. Under
    /// Miri, the bytes of [`offsets`] alone.
    fn decommit_inside(reservation: &mut Reservation) {
        let page = page_size();
        let byte = |at: usize| u8::try_from(at % 251).unwrap() + 1;
        let range = 3 * page + 100..11 * page + page / 2;
        let offsets = offsets(16 * page, &[range.start, range.end]);
        for &at in &offsets {
            write(reservation, at, byte(at));
        }
        reservation.decommit(range.clone()).unwrap();
        for &at in &offsets {
            let expected = if (4 * page..11 * page).contains(&at) {
                0
            } else {
                byte(at)
            };
            assert_eq!(read(reservation, at), expected, "byte {at} of {range:?}");
        }
        // A decommitted page is written again like any other.
        write(reservation, 5 * page, 7);
        assert_eq!(read(reservation, 5 * page), 7);
        assert_eq!(read(reservation, 5 * page + 1), 0);
    }

    /// A mapping of `wanted` bytes, whatever the build's default.
    #[cfg(unix)]
    fn mapped(wanted: usize, floor: usize) -> Reservation {
        Reservation::new_in(Box::new(Mmap), wanted, floor).unwrap()
    }

    #[test]
    #[cfg(unix)]
    #[cfg_attr(miri, ignore = "Miri emulates neither decommit of Mmap's, nor mincore")]
    fn decommitted_pages_are_zero_and_out_of_memory() {
        let page = page_size();
        let mut reservation = mapped(CEILING, FLOOR);
        decommit_inside(&mut reservation);

        // The pages go back to the system, not only to zero: written, they
        // are in memory, and decommitted, none of them is.
        let range = 32 * page..96 * page;
        for at in range.clone().step_by(page) {
            write(&mut reservation, at, 1);
        }
        assert!(resident(&reservation, range.clone()) > 0);
        reservation.decommit(range.clone()).unwrap();
        assert_eq!(resident(&reservation, range.clone()), 0);
        for at in range.step_by(page) {
            assert_eq!(read(&reservation, at), 0);
        }

        // To the end of the reservation, and all of it.
        let size = reservation.size();
        write(&mut reservation, size - 1, 9);
        reservation.decommit(size - page..size).unwrap();
        assert_eq!(read(&reservation, size - 1), 0);
        write(&mut reservation, 0, 9);
        reservation.decommit(0..size).unwrap();
        assert_eq!(read(&reservation, 0), 0);
    }

    /// Under Miri, the bytes of [`offsets`] alone.
    #[test]
    fn a_range_with_no_whole_page_gives_nothing_back() {
        let page = page_size();
        let mut reservation = Reservation::new(FLOOR, FLOOR).unwrap();
        let offsets = offsets(3 * page, &[]);
        for &at in &offsets {
            write(&mut reservation, at, 0x5A);
        }
        for range in [
            0..0,
            0..page - 1,
            1..page,
            1..2 * page - 1,
            page + 1..2 * page + (page - 1),
            3 * page..3 * page,
        ] {
            reservation.decommit(range.clone()).unwrap();
            for &at in &offsets {
                assert_eq!(read(&reservation, at), 0x5A, "byte {at} after {range:?}");
            }
        }
        // One page exactly, and its neighbours' bytes stay.
        reservation.decommit(page..2 * page).unwrap();
        assert_eq!(read(&reservation, page - 1), 0x5A);
        assert_eq!(read(&reservation, page), 0);
        assert_eq!(read(&reservation, 2 * page - 1), 0);
        assert_eq!(read(&reservation, 2 * page), 0x5A);
    }

    #[test]
    #[should_panic(expected = "decommit of")]
    fn a_range_past_the_end_is_refused() {
        let mut reservation = Reservation::new(FLOOR, FLOOR).unwrap();
        let size = reservation.size();
        let _ = reservation.decommit(0..size + 1);
    }

    #[test]
    #[should_panic(expected = "decommit of")]
    fn a_range_that_ends_before_it_starts_is_refused() {
        let mut reservation = Reservation::new(FLOOR, FLOOR).unwrap();
        let page = page_size();
        let _ = reservation.decommit(2 * page..page);
    }

    #[test]
    fn the_allocated_backing_keeps_the_same_contract() {
        let page = page_size();
        let mut reservation = Reservation::new_in(Box::new(VecBacked), FLOOR + 1, FLOOR).unwrap();
        assert_eq!(format!("{:?}", reservation.vm), "VecBacked");
        assert_eq!(reservation.size(), (FLOOR + 1).next_multiple_of(page));
        assert_eq!(reservation.base().as_ptr().addr() % page, 0);
        let last = reservation.size() - 1;
        for at in [0, page, last] {
            assert_eq!(read(&reservation, at), 0, "byte {at}");
        }
        decommit_inside(&mut reservation);
        write(&mut reservation, last, 9);
        reservation.decommit(0..last + 1).unwrap();
        assert_eq!(read(&reservation, last), 0);
    }

    /// A reservation that was not unmapped would keep its address space:
    /// 65,536 of 8 GiB are 512 TiB, more than a process has (128 TiB on
    /// x86-64 Linux, and on arm64 macOS, where the 16,324th left mapped
    /// got 2 GiB), and each is as large as the first.
    #[test]
    #[cfg(unix)]
    #[cfg_attr(
        miri,
        ignore = "Miri emulates no decommit of Mmap's, and backs a mapping with memory of its own"
    )]
    fn a_dropped_reservation_gives_its_address_space_back() {
        let first = mapped(CEILING, FLOOR).size();
        for round in 0..65_536 {
            let mut reservation = mapped(CEILING, FLOOR);
            assert_eq!(reservation.size(), first, "round {round}");
            if round % 4096 == 0 {
                // Decommitted pages, mapped anew on macOS, go with it.
                write(&mut reservation, 0, 1);
                reservation.decommit(0..first / 2).unwrap();
            }
        }
    }

    /// The child's name as the test harness knows it: its path without the
    /// crate's name, so that the filter follows the module if it moves.
    fn child_test_name() -> String {
        let path = concat!(module_path!(), "::reserve_under_the_parent_s_limit");
        let (_crate, name) = path.split_once("::").expect("a path in a crate");
        name.to_owned()
    }

    #[test]
    fn the_child_is_named_as_the_harness_names_it() {
        assert_eq!(
            child_test_name(),
            "reservation::tests::reserve_under_the_parent_s_limit"
        );
    }

    /// A reservation gives its region back to the memory it came from,
    /// once, when it is dropped, and not on a refusal; it asks the memory
    /// by halves, as `reserve_with` does.
    #[test]
    fn a_reservation_is_released_once_where_it_was_made() {
        let counted = Counted::new(4 * FLOOR);
        let (asked, released) = (Arc::clone(&counted.asked), Arc::clone(&counted.released));
        let reservation = Reservation::new_in(Box::new(counted), 16 * FLOOR, FLOOR).unwrap();
        assert_eq!(reservation.size(), 4 * FLOOR);
        assert_eq!(*asked.lock().unwrap(), [16 * FLOOR, 8 * FLOOR, 4 * FLOOR]);
        assert_eq!(released.load(Ordering::Relaxed), 0);
        drop(reservation);
        assert_eq!(released.load(Ordering::Relaxed), 1);

        let counted = Counted::new(0);
        let released = Arc::clone(&counted.released);
        let error = Reservation::new_in(Box::new(counted), 16 * FLOOR, FLOOR).unwrap_err();
        assert_eq!(error.to_string(), format!("{FLOOR} refused"));
        assert_eq!(released.load(Ordering::Relaxed), 0);
    }

    /// A page out of bounds is refused before any region is made: one
    /// below a word would leave a base unaligned for words, one past
    /// [`MAX_PAGE`] could leave [`sizes`] nothing positive to try.
    #[test]
    fn a_page_out_of_bounds_is_refused() {
        for page in [1, 4, 3 * MIN_PAGE, 2 * MAX_PAGE, 1 << 63] {
            let mut counted = Counted::new(usize::MAX);
            counted.page = Some(page);
            let asked = Arc::clone(&counted.asked);
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                Reservation::new_in(Box::new(counted), FLOOR, FLOOR)
            }));
            assert!(made.is_err(), "a page of {page} bytes was taken");
            assert!(asked.lock().unwrap().is_empty(), "page {page}");
        }
    }

    #[test]
    fn a_claim_to_the_end_is_within() {
        let reservation = Reservation::new_in(Box::new(VecBacked), FLOOR, FLOOR).unwrap();
        for end in [0, 1, reservation.size() - 1, reservation.size()] {
            reservation.ensure_within(end);
        }
    }

    /// The environment variable that tells [`claim_past_the_end`] to claim.
    #[cfg(unix)]
    const ABORT_CHILD: &str = "PATINA_RESERVATION_TEST_ABORT";

    /// The child of the two tests below: run by name in a process of its
    /// own ([`abort_child`]), it claims a byte past the end of a
    /// floor-sized reservation. Run with the rest (`--include-ignored`) it
    /// has nothing to do.
    #[test]
    #[cfg(unix)]
    #[ignore = "the child process of the claim-past-the-end tests"]
    fn claim_past_the_end() {
        if std::env::var_os(ABORT_CHILD).is_none() {
            return;
        }
        let reservation = Reservation::new_in(Box::new(VecBacked), FLOOR, FLOOR).unwrap();
        reservation.ensure_within(reservation.size() + 1);
        unreachable!("a claim past the end returned");
    }

    /// The test binary, to run again as a child on [`claim_past_the_end`].
    #[cfg(unix)]
    fn abort_child() -> std::process::Command {
        let path = concat!(module_path!(), "::claim_past_the_end");
        let (_crate, name) = path.split_once("::").expect("a path in a crate");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child
            .args([
                "--exact",
                name,
                "--ignored",
                "--test-threads=1",
                "--nocapture",
            ])
            .env(ABORT_CHILD, "1");
        child
    }

    /// A claim past the end stops the process by `SIGABRT`, after one line
    /// on stderr.
    #[test]
    #[cfg(unix)]
    #[cfg_attr(miri, ignore = "Miri cannot run a process")]
    fn a_claim_past_the_end_aborts_with_the_diagnostic() {
        use std::os::unix::process::ExitStatusExt;

        let output = abort_child().output().unwrap();
        assert_eq!(output.status.signal(), Some(libc::SIGABRT), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        let size = FLOOR.next_multiple_of(page_size());
        let line = Full {
            size,
            end: size + 1,
        };
        assert!(
            stderr.contains(&line.to_string()),
            "the diagnostic, in {stderr:?}"
        );
        assert!(
            !stderr.contains("panicked"),
            "an abort, not a panic: {stderr:?}"
        );
    }

    /// Where stderr is a pipe with no reader, the diagnostic cannot be
    /// written, and the claim still aborts: `eprintln!` would have
    /// panicked on the `EPIPE` instead.
    #[test]
    #[cfg(unix)]
    #[cfg_attr(miri, ignore = "Miri cannot run a process")]
    fn a_claim_past_the_end_aborts_where_stderr_is_a_broken_pipe() {
        use std::os::unix::process::ExitStatusExt;

        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        let status = abort_child()
            .stdout(std::process::Stdio::null())
            .stderr(writer)
            .status()
            .unwrap();
        assert_eq!(status.signal(), Some(libc::SIGABRT), "{status:?}");
    }

    #[test]
    fn a_reservation_contains_its_bytes_and_no_others() {
        let reservation = Reservation::new(FLOOR, FLOOR).unwrap();
        let base = reservation.base().addr().get();
        let size = reservation.size();
        for (address, inside) in [
            (base, true),
            (base + 1, true),
            (base + size - 1, true),
            (base + size, false),
            (base - 1, false),
            (0, false),
            (usize::MAX, false),
        ] {
            assert_eq!(
                reservation.contains(Address::new(address)),
                inside,
                "{address:#x} in {base:#x}+{size:#x}"
            );
        }
    }

    /// The environment variable through which
    /// `a_reservation_fits_under_a_real_address_space_limit` tells its child
    /// where to write the size it got. Test code reads it, never the module.
    #[cfg(unix)]
    const CHILD_REPORT: &str = "PATINA_RESERVATION_TEST_REPORT";

    /// The child of `a_reservation_fits_under_a_real_address_space_limit`:
    /// run by name in a process of its own, under the limit its parent set,
    /// it reserves the main stack's ceiling, uses both ends of what it got,
    /// and writes the size where the parent asked. Run with the rest
    /// (`--include-ignored`) it has nothing to do.
    #[test]
    #[cfg(unix)]
    #[ignore = "the child process of a_reservation_fits_under_a_real_address_space_limit"]
    fn reserve_under_the_parent_s_limit() {
        let Some(report) = std::env::var_os(CHILD_REPORT) else {
            return;
        };
        let mut reservation = mapped(CEILING, FLOOR);
        let size = reservation.size();
        for at in [0, size - 1] {
            assert_eq!(read(&reservation, at), 0);
            write(&mut reservation, at, 3);
        }
        reservation.decommit(0..size).unwrap();
        assert_eq!(read(&reservation, size - 1), 0);
        std::fs::write(report, format!("{size}\n")).unwrap();
    }

    /// On Linux, a reservation in a process that really is under an
    /// address-space limit (`PRD/GC_PRD.md` §17.3, K13): this test's own
    /// binary, run again as a child under `ulimit -v` of 4 GiB. The 8 GiB
    /// it asks for is refused, and so is 4 GiB, since the process has
    /// mapped something already; it gets 2 GiB, and startup would go on.
    ///
    /// Linux only: macOS refuses to set `RLIMIT_AS`.
    #[test]
    #[cfg(target_os = "linux")]
    #[cfg_attr(miri, ignore = "Miri cannot run a process or set RLIMIT_AS")]
    fn a_reservation_fits_under_a_real_address_space_limit() {
        let report = std::env::temp_dir().join(format!(
            "patina-reservation-test-{}-report",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&report);
        let status = std::process::Command::new("sh")
            .arg("-c")
            .arg(r#"ulimit -S -v 4194304 && exec "$0" "$@""#)
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                &child_test_name(),
                "--ignored",
                "--test-threads=1",
            ])
            .env(CHILD_REPORT, &report)
            .status()
            .unwrap();
        assert!(status.success(), "the child, {status}");
        let text = std::fs::read_to_string(&report).unwrap();
        let _ = std::fs::remove_file(&report);
        assert_eq!(text.trim().parse(), Ok(2 * GIB), "{text:?}");
    }

    // Placement (5a.2's third PR, #1053).

    const START: usize = PLACEMENT_START as usize;
    const HINT_END: usize = PLACEMENT_HINT_END as usize;
    const LOWEST: usize = PLACEMENT_LOWEST as usize;
    const END: usize = PLACEMENT_END as usize;

    /// The heap's ceiling (`crate::budget`), as a reservation's.
    const HEAP: usize = crate::budget::HEAP_RESERVATION_CEILING as usize;

    /// An address no region is at: these tests' fake memory answers it and
    /// never reads or writes through it.
    fn at(address: usize) -> NonNull<u8> {
        NonNull::new(std::ptr::without_provenance_mut(address)).expect("not zero")
    }

    /// What a fake memory was asked: each call's size and hint, and each
    /// region given back.
    #[derive(Debug, Default)]
    struct Calls {
        mapped: Vec<(usize, Option<usize>)>,
        unmapped: Vec<(usize, usize)>,
    }

    /// Run the search with a cursor counting from `from`, over a fake
    /// memory whose answer to the `n`th call (`size`, `hint`) is `answer`'s.
    fn search(
        wanted: usize,
        floor: usize,
        from: usize,
        mut answer: impl FnMut(usize, usize, Option<usize>) -> io::Result<usize>,
    ) -> (Result<(usize, usize), ReserveError>, Calls, PlacementStats) {
        let page = 16 * KIB;
        let calls = std::cell::RefCell::new(Calls::default());
        let mut counts = PlacementStats::default();
        let mut cursor = from;
        let made = place_with(
            wanted,
            floor,
            page,
            || {
                cursor += 1;
                cursor - 1
            },
            |size, hint| {
                let mut calls = calls.borrow_mut();
                let n = calls.mapped.len();
                let hint = hint.map(NonZeroUsize::get);
                calls.mapped.push((size, hint));
                answer(n, size, hint).map(at)
            },
            |base, size| calls.borrow_mut().unmapped.push((base.addr().get(), size)),
            &mut counts,
        );
        let made = made.map(|(base, size)| (base.addr().get(), size));
        (made, calls.into_inner(), counts)
    }

    /// The hints walk the window a size at a time from 1 TiB, aligned to the
    /// size, each region ending at or below 128 TiB, and wrap there.
    #[test]
    fn the_hints_walk_the_window_a_size_at_a_time() {
        for size in [16 * KIB, FLOOR, GIB, HEAP, 3 * GIB] {
            let slots = (HINT_END - START) / size;
            assert_eq!(hint(0, size), START);
            assert_eq!(hint(1, size), START + size);
            assert_eq!(hint(slots - 1, size), START + (slots - 1) * size);
            assert!(hint(slots - 1, size) + size <= HINT_END, "{size:#x}");
            assert_eq!(hint(slots, size), START, "wraps: {size:#x}");
            assert_eq!(hint(slots + 2, size), START + 2 * size);
            for k in [0, 1, 7, slots / 2, slots - 1, slots, usize::MAX] {
                let at = hint(k, size);
                assert!(at >= START && at + size <= HINT_END, "{k} {size:#x}");
                assert!((at - START).is_multiple_of(size), "{k} {size:#x}");
            }
        }
        // A size past the whole window is asked for at its start.
        for size in [HINT_END - START + 1, HINT_END, isize::MAX.unsigned_abs()] {
            assert_eq!(hint(0, size), START);
            assert_eq!(hint(usize::MAX, size), START);
        }
    }

    #[test]
    fn the_window_is_from_64_gib_to_256_tib() {
        let page = 16 * KIB;
        for (base, size, inside) in [
            (LOWEST, page, true),
            (LOWEST - page, page, false),
            (LOWEST - 1, page, false),
            (0x1_0854_c000, 64 * MIB, false),
            (START, HEAP, true),
            (END - HEAP, HEAP, true),
            (END - HEAP + page, HEAP, false),
            (END, page, false),
            (usize::MAX - page + 1, page, false),
            (usize::MAX - page + 1, 2 * page, false),
        ] {
            assert_eq!(in_window(base, size), inside, "{base:#x}+{size:#x}");
        }
    }

    /// A system that honours every hint: the first region is at the hint,
    /// and successive searches ask at successive hints.
    #[test]
    fn a_placed_reservation_is_at_its_hint() {
        for from in [0, 1, 5] {
            let (made, calls, counts) = search(HEAP, FLOOR, from, |_, _, hint| Ok(hint.unwrap()));
            assert_eq!(made.unwrap(), (START + from * HEAP, HEAP));
            assert_eq!(calls.mapped, [(HEAP, Some(START + from * HEAP))]);
            assert!(calls.unmapped.is_empty());
            let expected = PlacementStats {
                placed_hinted: 1,
                placed_at_hint: 1,
                ..PlacementStats::default()
            };
            assert_eq!(counts, expected);
        }
    }

    /// A hint the system puts elsewhere, inside the window, is taken: it is
    /// placed, though not at the hint.
    #[test]
    fn a_region_elsewhere_in_the_window_is_taken() {
        let elsewhere = (1 << 46) + 7 * HEAP;
        let (made, calls, counts) = search(HEAP, FLOOR, 0, |_, _, _| Ok(elsewhere));
        assert_eq!(made.unwrap(), (elsewhere, HEAP));
        assert_eq!(calls.mapped.len(), 1);
        assert_eq!((counts.placed_hinted, counts.placed_at_hint), (1, 0));
    }

    /// A region below the window is given back and the next hint tried; so
    /// is one that ends past it.
    #[test]
    fn a_region_outside_the_window_is_given_back_and_the_next_hint_tried() {
        let low = 0x1_0854_c000;
        let high = END - HEAP / 2;
        let (made, calls, counts) = search(HEAP, FLOOR, 0, |n, _, hint| match n {
            0 | 2 => Ok(low),
            1 => Ok(high),
            _ => Ok(hint.unwrap()),
        });
        assert_eq!(made.unwrap(), (START + 3 * HEAP, HEAP));
        let hints: Vec<_> = calls.mapped.iter().map(|&(_, hint)| hint).collect();
        assert_eq!(
            hints,
            [0, 1, 2, 3].map(|k| Some(START + k * HEAP)),
            "a new hint each try"
        );
        assert_eq!(calls.unmapped, [(low, HEAP), (high, HEAP), (low, HEAP)]);
        assert_eq!((counts.misses, counts.placed_hinted), (3, 1));
    }

    /// Sixteen hints not honoured: one try with no hint, taken where it is
    /// inside the window, and the error where it is not, with every region
    /// given back.
    #[test]
    fn after_the_hinted_tries_one_unhinted_try() {
        let low = 0x1_0854_c000;
        let unhinted = (1 << 47) - HEAP;
        let (made, calls, counts) = search(HEAP, FLOOR, 0, |_, _, hint| {
            Ok(if hint.is_some() { low } else { unhinted })
        });
        assert_eq!(made.unwrap(), (unhinted, HEAP));
        let tries = PLACEMENT_TRIES as usize;
        assert_eq!(calls.mapped.len(), tries + 1);
        assert_eq!(calls.mapped[tries], (HEAP, None));
        assert_eq!(calls.unmapped, vec![(low, HEAP); tries]);
        let expected = PlacementStats {
            placed_unhinted: 1,
            misses: tries,
            ..PlacementStats::default()
        };
        assert_eq!(counts, expected);

        let (made, calls, counts) = search(HEAP, FLOOR, 0, |_, _, _| Ok(low));
        match made {
            Err(ReserveError::Misplaced { size, base }) => assert_eq!((size, base), (HEAP, low)),
            other => panic!("{other:?}"),
        }
        assert_eq!(calls.mapped.len(), tries + 1, "no smaller size is tried");
        assert_eq!(calls.unmapped, vec![(low, HEAP); tries + 1]);
        assert_eq!((counts.misses, counts.placed_unhinted), (tries, 0));
        let message = ReserveError::Misplaced {
            size: HEAP,
            base: low,
        }
        .to_string();
        assert!(
            message.contains("0x10854c000") && message.contains("16 hints"),
            "{message}"
        );
    }

    /// A size refused at a hint is refused anywhere: the next smaller size
    /// is tried at once, by halves to the floor, and the floor's refusal is
    /// the error.
    #[test]
    fn a_refused_size_is_placed_at_half() {
        let limit = 3 * GIB;
        let (made, calls, counts) = search(HEAP, FLOOR, 0, |_, size, hint| {
            if size > limit {
                Err(io::Error::other(format!("{size} refused")))
            } else {
                Ok(hint.unwrap())
            }
        });
        let k = 3; // three refusals, each of which took a number
        assert_eq!(made.unwrap(), (START + k * 2 * GIB, 2 * GIB));
        let sizes: Vec<_> = calls.mapped.iter().map(|&(size, _)| size).collect();
        assert_eq!(sizes, [HEAP, 8 * GIB, 4 * GIB, 2 * GIB]);
        assert_eq!((counts.refused, counts.placed_hinted), (3, 1));

        let (made, calls, counts) = search(HEAP, FLOOR, 0, |_, size, _| {
            Err(io::Error::other(format!("{size} refused")))
        });
        match made {
            Err(ReserveError::Refused(error)) => {
                assert_eq!(error.to_string(), format!("{FLOOR} refused"))
            }
            other => panic!("{other:?}"),
        }
        let sizes: Vec<_> = calls.mapped.iter().map(|&(size, _)| size).collect();
        assert_eq!(sizes, tried(HEAP, FLOOR, 16 * KIB), "one try at each size");
        assert_eq!(counts.refused, sizes.len());
        assert!(calls.unmapped.is_empty());
    }

    /// A size whose hinted tries all miss and whose unhinted try is refused
    /// goes on to the next size.
    #[test]
    fn a_refused_unhinted_try_moves_to_the_next_size() {
        let low = 0x1_0854_c000;
        let (made, calls, counts) = search(HEAP, FLOOR, 0, |_, size, hint| match (size, hint) {
            (HEAP, Some(_)) => Ok(low),
            (HEAP, None) => Err(io::Error::other("refused")),
            (_, hint) => Ok(hint.unwrap()),
        });
        let tries = PLACEMENT_TRIES as usize;
        assert_eq!(made.unwrap(), (START + tries * (HEAP / 2), HEAP / 2));
        assert_eq!(calls.mapped.len(), tries + 2);
        assert_eq!(
            (counts.misses, counts.refused, counts.placed_hinted),
            (tries, 1, 1)
        );
    }

    /// A memory that ignores hints is not placed: the reservation is
    /// `new_in`'s, wherever the allocator puts it, at the first size it
    /// does not refuse.
    #[test]
    fn an_allocation_is_not_placed() {
        let reservation = Reservation::placed(Box::new(VecBacked), FLOOR + 1, FLOOR).unwrap();
        assert_eq!(format!("{:?}", reservation.vm), "VecBacked");
        assert_eq!(
            reservation.size(),
            (FLOOR + 1).next_multiple_of(page_size())
        );
    }

    /// The system's own placement of a heap's reservation: inside the
    /// window, at the size asked.
    #[test]
    #[cfg(unix)]
    #[cfg_attr(miri, ignore = "Miri does not place a mapping at a hint")]
    fn a_mapping_is_placed_in_the_window() {
        let reservation = Reservation::placed(Box::new(Mmap), HEAP, FLOOR).unwrap();
        let base = reservation.base().addr().get();
        assert!(in_window(base, reservation.size()), "{base:#x}");
        assert_eq!(reservation.size(), HEAP);
        let mut reservation = reservation;
        write(&mut reservation, HEAP - 1, 1);
        assert_eq!(read(&reservation, HEAP - 1), 1);
    }

    /// A placed reservation that was not unmapped would keep its address
    /// space: 10,000 of 16 GiB are about 156 TiB, more than the 128 TiB of user
    /// address space of x86-64 Linux and arm64 macOS, the two systems CI
    /// runs, and more than the hints' range up to 2⁴⁷. Each is asserted as
    /// large as asked and inside the window, so neither a halving nor a
    /// misplacement hides a leak there. (A kernel with a 48-bit user space
    /// has room for 156 TiB in the window, up to 2⁴⁸, and there a leak would
    /// pass.)
    #[test]
    #[cfg(unix)]
    #[cfg_attr(
        miri,
        ignore = "Miri does not place a mapping at a hint, and backs a mapping with memory of its own"
    )]
    fn a_dropped_placed_reservation_gives_its_address_space_back() {
        for round in 0..10_000 {
            let reservation = Reservation::placed(Box::new(Mmap), HEAP, FLOOR).unwrap();
            let base = reservation.base().addr().get();
            assert_eq!(reservation.size(), HEAP, "round {round}");
            assert!(in_window(base, HEAP), "round {round}: {base:#x}");
        }
    }
}
