//! Where a reservation's memory comes from (GC stage 5a.2, #1053;
//! `PRD/GC_PRD.md` §11.1): the system's virtual memory, [`Mmap`], or one
//! zeroed allocation, [`VecBacked`], where there is no mapping to use.
//!
//! A [`crate::reservation::Reservation`] makes its calls through
//! [`VirtualMemory`], so that its tests can stand a fake in for the system
//! and a build with no mapping (Miri, a target other than unix) can stand an
//! allocation in. [`default_vm`] picks the one a build reserves with.

use std::fmt::Debug;
use std::io;
use std::num::NonZeroUsize;
use std::ptr::NonNull;

/// The calls a reservation makes of the memory under it. An implementation
/// is shared state of the process, not of one heap, so it is `Send + Sync`:
/// the two shipped are unit structs.
pub trait VirtualMemory: Send + Sync + Debug {
    /// The size in bytes of the pages a region is reserved and given back
    /// in: a power of two.
    fn page_size(&self) -> usize;

    /// One region of `size` bytes, a positive whole number of pages,
    /// readable and writable from end to end and zero until written. `hint`
    /// is an address the region is welcome at, never one it must be at: no
    /// implementation replaces what is mapped there. An error is the
    /// system's refusal of the size.
    fn reserve(&self, size: usize, hint: Option<NonZeroUsize>) -> io::Result<NonNull<u8>>;

    /// Give back the `len` bytes of whole pages at `first`, which read as
    /// zero afterwards. After an error each page is as it was or reads as
    /// zero.
    ///
    /// # Safety
    ///
    /// `first` and `len` are whole pages inside one live region this object
    /// reserved, and no reference into them is live.
    unsafe fn decommit(&self, first: NonNull<u8>, len: usize) -> io::Result<()>;

    /// Give back the region at `base`, of `size` bytes.
    ///
    /// # Safety
    ///
    /// `base` and `size` are one live region as this object's `reserve`
    /// answered and was asked, released once and not used afterwards.
    unsafe fn release(&self, base: NonNull<u8>, size: usize);

    /// Whether `reserve` places a region at its hint where the range there
    /// is free: a mapping's kernel does, an allocator does not.
    fn honours_hints(&self) -> bool;

    /// Whether a region takes physical memory only as it is written: a
    /// mapping does, and an allocation is counted as committed whole, since
    /// nothing says it is not.
    fn lazy(&self) -> bool;
}

/// The virtual memory this build reserves with: [`Mmap`] on unix, and
/// [`VecBacked`] under Miri, which has no `mmap` with `MAP_FIXED`, and on
/// a target other than unix, which CI does not build.
pub fn default_vm() -> Box<dyn VirtualMemory> {
    #[cfg(all(unix, not(miri)))]
    {
        Box::new(Mmap)
    }
    #[cfg(any(not(unix), miri))]
    {
        Box::new(VecBacked)
    }
}

/// The system's page size in bytes.
pub fn page_size() -> usize {
    #[cfg(unix)]
    {
        // SAFETY: `sysconf` reads a constant of the system.
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        usize::try_from(size)
            .ok()
            .filter(|size| size.is_power_of_two())
            .expect("the system's page size")
    }
    #[cfg(not(unix))]
    {
        4096
    }
}

/// One private anonymous mapping a region, read-write, with `MAP_NORESERVE`
/// on Linux, where the kernel's heuristic would refuse a mapping larger
/// than memory and swap that asked to be accounted. Nothing is committed:
/// a page becomes the process's when it is first written. Compiled under
/// Miri too, so that the tests that name it build there, where they are
/// ignored.
///
/// A decommit is `madvise(MADV_DONTNEED)` on Linux, which splits no
/// mapping, and elsewhere a fresh mapping placed over the range,
/// `mmap(MAP_FIXED)`, the one call that returns the pages on macOS (the
/// measurement is in [`crate::reservation`]'s text).
#[cfg(unix)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Mmap;

/// What a region's pages allow.
#[cfg(unix)]
const PROTECTION: libc::c_int = libc::PROT_READ | libc::PROT_WRITE;

/// How a region is mapped: private and anonymous, and on Linux not
/// accounted until it is written (K13).
#[cfg(any(target_os = "linux", target_os = "android"))]
const MAPPING: libc::c_int = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE;
#[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
const MAPPING: libc::c_int = libc::MAP_PRIVATE | libc::MAP_ANON;

#[cfg(unix)]
impl VirtualMemory for Mmap {
    fn page_size(&self) -> usize {
        page_size()
    }

    fn reserve(&self, size: usize, hint: Option<NonZeroUsize>) -> io::Result<NonNull<u8>> {
        let at = hint.map_or(std::ptr::null_mut(), |hint| {
            std::ptr::without_provenance_mut::<libc::c_void>(hint.get())
        });
        // SAFETY: an anonymous mapping without `MAP_FIXED` goes where the
        // kernel finds room, at `at` only where nothing is mapped there, so
        // it touches no memory the process has.
        let memory = unsafe { libc::mmap(at, size, PROTECTION, MAPPING, -1, 0) };
        if memory == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let Some(base) = NonNull::new(memory.cast()) else {
            // No kernel is known to answer page zero where no address was
            // asked for. A mapping there is no use to anyone, and is not
            // kept.
            // SAFETY: the range is the mapping just made, which nothing uses.
            unsafe { libc::munmap(memory, size) };
            return Err(io::Error::other("a mapping at address zero"));
        };
        Ok(base)
    }

    /// `MADV_DONTNEED` drops a private anonymous mapping's pages at once and
    /// leaves the mapping whole.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    unsafe fn decommit(&self, first: NonNull<u8>, len: usize) -> io::Result<()> {
        // SAFETY: the caller's contract: the pages are a live region's of
        // this mapping, which nothing references; the call changes their
        // contents and nothing else.
        match unsafe { libc::madvise(first.as_ptr().cast(), len, libc::MADV_DONTNEED) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// A fresh mapping of the same kind is placed over the pages, which
    /// frees the pages the old one held.
    ///
    /// The kernel takes the old mapping out before it puts the new one in,
    /// so a failure may leave a hole in the region, which a later mapping of
    /// anyone's could fill and the region's user would then write into.
    /// Nothing is known to make the call fail on a range already mapped this
    /// way; if it does, the process stops here, as it does where memory
    /// cannot be allocated.
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "android"))))]
    unsafe fn decommit(&self, first: NonNull<u8>, len: usize) -> io::Result<()> {
        let at = first.as_ptr().cast();
        // SAFETY: the caller's contract: the range is whole pages of a live
        // region of this mapping, which nothing references, so replacing
        // them takes nothing from anyone; `MAP_FIXED` maps at `at` or fails.
        let memory = unsafe { libc::mmap(at, len, PROTECTION, MAPPING | libc::MAP_FIXED, -1, 0) };
        if memory == at {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        eprintln!(
            "patina: {len} bytes of a reservation could not be mapped again at {at:p}: {error}"
        );
        std::process::abort()
    }

    unsafe fn release(&self, base: NonNull<u8>, size: usize) {
        // SAFETY: the caller's contract: the range is one region `reserve`
        // mapped, with whatever `decommit` has mapped inside it since, and
        // nothing uses it afterwards.
        let status = unsafe { libc::munmap(base.as_ptr().cast(), size) };
        debug_assert_eq!(status, 0, "munmap: {}", io::Error::last_os_error());
    }

    fn honours_hints(&self) -> bool {
        true
    }

    fn lazy(&self) -> bool {
        true
    }
}

/// One zeroed allocation a region, page-aligned: the backing of a build with
/// no mapping to use. A decommit zeroes the pages and gives nothing back,
/// and a hint is ignored. The tests run it on unix too.
#[derive(Debug, Clone, Copy, Default)]
pub struct VecBacked;

impl VecBacked {
    /// The layout a region of `size` bytes is allocated with.
    fn layout(size: usize) -> io::Result<std::alloc::Layout> {
        std::alloc::Layout::from_size_align(size, page_size()).map_err(io::Error::other)
    }
}

impl VirtualMemory for VecBacked {
    fn page_size(&self) -> usize {
        page_size()
    }

    fn reserve(&self, size: usize, _hint: Option<NonZeroUsize>) -> io::Result<NonNull<u8>> {
        assert!(size > 0, "a region of no bytes");
        let layout = Self::layout(size)?;
        // SAFETY: the layout's size is positive.
        let memory = unsafe { std::alloc::alloc_zeroed(layout) };
        NonNull::new(memory).ok_or_else(|| io::ErrorKind::OutOfMemory.into())
    }

    unsafe fn decommit(&self, first: NonNull<u8>, len: usize) -> io::Result<()> {
        // SAFETY: the caller's contract: the `len` bytes at `first` are
        // inside a live allocation of this object's, which nothing
        // references.
        unsafe { first.write_bytes(0, len) };
        Ok(())
    }

    unsafe fn release(&self, base: NonNull<u8>, size: usize) {
        let layout = Self::layout(size).expect("the layout the region was allocated with");
        // SAFETY: the caller's contract: `base` was allocated by `reserve`
        // for `size` bytes, so with this layout and this allocator, and is
        // freed once.
        unsafe { std::alloc::dealloc(base.as_ptr(), layout) }
    }

    fn honours_hints(&self) -> bool {
        false
    }

    fn lazy(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_memories_hold_no_state() {
        assert_eq!(size_of::<VecBacked>(), 0);
        #[cfg(unix)]
        assert_eq!(size_of::<Mmap>(), 0);
        // So a boxed one allocates nothing, and a reservation's box is its
        // two words of fat pointer.
        assert_eq!(size_of::<Box<dyn VirtualMemory>>(), 16);
    }

    #[test]
    fn the_default_is_the_build_s() {
        let vm = default_vm();
        let expected = if cfg!(all(unix, not(miri))) {
            "Mmap"
        } else {
            "VecBacked"
        };
        assert_eq!(format!("{vm:?}"), expected);
        assert_eq!(vm.lazy(), cfg!(all(unix, not(miri))));
        assert_eq!(vm.honours_hints(), cfg!(all(unix, not(miri))));
        assert!(vm.page_size().is_power_of_two());
    }

    #[test]
    fn an_allocated_region_is_zero_aligned_and_given_back() {
        let page = page_size();
        let vm = VecBacked;
        let size = 4 * page;
        let base = vm.reserve(size, NonZeroUsize::new(1 << 40)).unwrap();
        assert!(base.addr().get().is_multiple_of(page));
        // SAFETY: the region is `size` bytes, live, and only this test's.
        unsafe {
            assert!(
                std::slice::from_raw_parts(base.as_ptr(), size)
                    .iter()
                    .all(|b| *b == 0)
            );
            base.add(page).write_bytes(7, 2 * page);
            vm.decommit(base.add(page), page).unwrap();
            assert_eq!(base.add(page).read(), 0);
            assert_eq!(base.add(2 * page).read(), 7);
            vm.release(base, size);
        }
    }
}
