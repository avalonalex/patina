//! Memory for compiled code (`PRD/JIT_PRD.md` §5.11): ordinary pages, written
//! and then made executable, never both at once. A page that holds code already
//! is made writable again for the next body's: no compiled code runs then,
//! since a body is compiled on the program's own thread, from Rust.
//!
//! The trial gives nothing back: a dead body's code stays until the machine
//! goes, up to the cap.

use std::ptr::NonNull;

/// The most code a machine has.
const CAP: usize = 8 << 20;

/// What `mprotect` takes: the largest page of the systems Patina runs on.
const PAGE: usize = 16 << 10;

unsafe extern "C" {
    #[cfg(target_os = "macos")]
    fn sys_icache_invalidate(start: *mut libc::c_void, len: usize);
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    fn __clear_cache(start: *mut libc::c_void, end: *mut libc::c_void);
}

pub(crate) struct CodeMemory {
    base: NonNull<u8>,
    len: usize,
    used: usize,
}

impl CodeMemory {
    /// Room for `len` bytes, or none where the system refuses it.
    pub(super) fn new(len: usize) -> Option<CodeMemory> {
        let len = len.next_multiple_of(PAGE);
        // SAFETY: a new private mapping, which nothing else names.
        let base = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_NONE,
                libc::MAP_ANON | libc::MAP_PRIVATE,
                -1,
                0,
            )
        };
        (base != libc::MAP_FAILED).then(|| CodeMemory {
            base: NonNull::new(base.cast()).expect("a mapping"),
            len,
            used: 0,
        })
    }

    pub(super) fn of_a_machine() -> Option<CodeMemory> {
        Self::new(CAP)
    }

    /// Where `len` bytes aligned to `align` would go, or `None` at the cap.
    pub(super) fn place(&mut self, len: usize, align: usize) -> Option<usize> {
        let at = self.used.next_multiple_of(align);
        (at + len <= self.len).then(|| {
            self.used = at + len;
            self.base.as_ptr().addr() + at
        })
    }

    /// Write each of `parts`, bytes and the address [`Self::place`] gave them,
    /// all after one another, and make them executable. `false`, with nothing
    /// that can run, where the system refuses.
    pub(super) fn write(&mut self, parts: &[(usize, Vec<u8>)]) -> bool {
        let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
            return true;
        };
        let base = self.base.as_ptr().addr();
        let (start, end) = (first.0 - base, last.0 + last.1.len() - base);
        let from = start / PAGE * PAGE;
        let len = end.next_multiple_of(PAGE) - from;
        // SAFETY: whole pages of the mapping, none of whose code runs now, and
        // bytes that `place` gave out of them.
        unsafe {
            let pages = self.base.as_ptr().add(from).cast::<libc::c_void>();
            if libc::mprotect(pages, len, libc::PROT_READ | libc::PROT_WRITE) != 0 {
                return false;
            }
            for (at, bytes) in parts {
                (self.base.as_ptr().add(at - base))
                    .copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            }
            let sealed = libc::mprotect(pages, len, libc::PROT_READ | libc::PROT_EXEC) == 0;
            #[cfg(target_os = "macos")]
            sys_icache_invalidate(pages, len);
            #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
            __clear_cache(pages, pages.byte_add(len));
            sealed
        }
    }

    pub(super) fn used(&self) -> usize {
        self.used
    }
}

impl Drop for CodeMemory {
    fn drop(&mut self) {
        // SAFETY: the mapping, whose code nothing runs: the machine that ran it
        // is being dropped.
        unsafe { libc::munmap(self.base.as_ptr().cast(), self.len) };
    }
}
