//! A reservation of address space (#908, `PRD/GC_PRD.md` §11.1 and §17.3,
//! K13): one range of memory that never moves, takes physical pages as they
//! are written, and gives them back a range at a time.
//!
//! The VM's register stack lives in one, so that a frame's address holds
//! for the frame's life (#908's 7c: `patina-vm`'s `types/frame_stack.rs`),
//! and each heap holds one since 5a.2's third PR, which everything it
//! allocates is in since 5d (#1056). The module moved here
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
//!   for the allocations that follow it. Where the reservation lies is the
//!   system's choice: until 5e.1 (#1057) a heap's was placed at a hint
//!   above 2³⁶, which told its addresses from an arena's indices.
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
        let (base, size) = reserve_with(wanted, floor, page, |size| vm.reserve(size))?;
        LIVE.fetch_add(1, Ordering::Relaxed);
        Ok(Self { base, size, vm })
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
    /// on #1052). A heap meets its limit first (5e.7, #1057), which the
    /// reservation holds, unless its free blocks are so scattered that a
    /// large object finds no run of them. Whatever claims room in the heap's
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
    /// nothing may be reading a page while it goes. Who holds it shared
    /// has [`Self::decommit_shared`].
    ///
    /// An error is the system's. After one, each page of the range is as
    /// it was or reads as zero: the call may have given some back first.
    ///
    /// # Panics
    ///
    /// If the range ends past the reservation or before it starts.
    pub fn decommit(&mut self, range: Range<usize>) -> io::Result<()> {
        // SAFETY: no reference into the range is live: the reservation hands
        // out none, a user who made one from `base` ended it first (`base`'s
        // contract), and `&mut self` keeps this call from overlapping a read
        // or write through `&self`.
        unsafe { self.decommit_shared(range) }
    }

    /// [`Self::decommit`] through a shared borrow: the heap's blocks are read
    /// through one for as long as the heap lives, and give their pages back
    /// between two polls (5e.5, #1057).
    ///
    /// # Safety
    ///
    /// No reference into the range is live but to a cell that is valid for
    /// any bits, zero among them ([`HeapSlot`](crate::HeapSlot),
    /// [`MetaByte`](crate::MetaByte)), and nothing reads or writes the range
    /// during the call.
    ///
    /// # Panics
    ///
    /// If the range ends past the reservation or before it starts.
    pub unsafe fn decommit_shared(&self, range: Range<usize>) -> io::Result<()> {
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
        // `self.vm` reserved, which is live while `self` is; the caller's
        // contract keeps every reference and access out of them.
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
    /// which takes the reservation exclusively, this takes it shared, as
    /// [`Self::decommit_shared`] does, so the caller keeps the rule.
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
             needed, {size} reserved; its size follows the heap's limit \
             (--heap-max, PATINA_HEAP_MAX), the machine's memory and RLIMIT_AS"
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

/// The reservations alive in the process, of every kind: the teardown test's
/// count ([`live_reservations`]).
static LIVE: AtomicUsize = AtomicUsize::new(0);

/// How many reservations of any kind are alive in the process: made and not
/// yet dropped.
#[doc(hidden)]
pub fn live_reservations() -> usize {
    LIVE.load(Ordering::Relaxed)
}

/// How many of the pages of `range`, whole pages from the base, are in
/// memory.
#[cfg(all(test, unix))]
pub(crate) fn resident(reservation: &Reservation, range: Range<usize>) -> usize {
    let page = crate::vm::page_size();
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

// The sizes these tests ask for and reckon with, the main stack's 8 GiB
// ceiling and more, are a 64-bit address space's.
#[cfg(all(test, target_pointer_width = "64"))]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::vm::Mmap;
    use crate::vm::VecBacked;
    use crate::vm::page_size;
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

        fn reserve(&self, size: usize) -> io::Result<NonNull<u8>> {
            self.asked.lock().unwrap().push(size);
            if size > self.limit {
                return Err(io::Error::other(format!("{size} refused")));
            }
            self.inner.reserve(size)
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
}
