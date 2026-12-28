//! Memory for compiled code (`PRD/JIT_PRD.md` §5.11): ordinary pages, written
//! and then made executable, and never both at once. A page that has code
//! already is made writable again for the next. That is sound because code is
//! added from Rust, on the thread that runs it, so none of it runs meanwhile.
//!
//! Nothing is given back before the memory is dropped: that comes with step 7
//! of #1441.

use super::Fragment;
use std::ptr::NonNull;

/// What `mprotect` takes: a multiple of every page size of the systems the tier
/// runs on, the largest of which is that of some arm64 Linux kernels.
pub(super) const PAGE: usize = 64 << 10;

unsafe extern "C" {
    #[cfg(target_os = "macos")]
    fn sys_icache_invalidate(start: *mut libc::c_void, len: usize);
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    fn __clear_cache(start: *mut libc::c_void, end: *mut libc::c_void);
}

/// Executable memory, up to a size fixed when it is made.
pub(super) struct CodeMemory {
    base: NonNull<u8>,
    len: usize,
    used: usize,
}

impl CodeMemory {
    /// Room for `len` bytes, or `None` where the system refuses it. It costs
    /// address space alone until code is added.
    pub(super) fn new(len: usize) -> Option<CodeMemory> {
        let len = len.checked_next_multiple_of(PAGE)?;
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
            base: NonNull::new(base.cast()).expect("a mapping is not at address 0"),
            len,
            used: 0,
        })
    }

    /// The bytes that code has taken.
    #[cfg(test)]
    pub(super) fn used(&self) -> usize {
        self.used
    }

    /// Add `fragments`, each with the addresses of the others that it names,
    /// and answer where each one is. `None`, and nothing has changed, where
    /// they do not fit or the system refuses.
    pub(super) fn add(&mut self, fragments: Vec<Fragment>) -> Option<Vec<usize>> {
        let base = self.base.as_ptr().addr();
        let mut end = self.used;
        let mut places = Vec::with_capacity(fragments.len());
        for fragment in &fragments {
            let at = end.checked_next_multiple_of(fragment.align)?;
            end = at.checked_add(fragment.bytes.len())?;
            places.push(at);
        }
        if end > self.len {
            return None;
        }
        let starts: Vec<usize> = fragments.iter().map(|fragment| fragment.start).collect();
        let mut code = vec![0; end - self.used];
        for (fragment, &at) in fragments.iter().zip(&places) {
            let bytes = &mut code[at - self.used..][..fragment.bytes.len()];
            bytes.copy_from_slice(&fragment.bytes);
            for &(offset, start) in &fragment.addresses {
                let named = starts.iter().position(|&s| s == start)?;
                let address = (base + places[named]) as u64;
                bytes[offset..][..8].copy_from_slice(&address.to_ne_bytes());
            }
        }
        self.write(&code).then(|| {
            self.used = end;
            places.into_iter().map(|at| base + at).collect()
        })
    }

    /// Write `code` past what is used, and make it executable. Where the system
    /// refuses either, what was there before still runs.
    fn write(&mut self, code: &[u8]) -> bool {
        let from = self.used / PAGE * PAGE;
        let len = (self.used + code.len()).next_multiple_of(PAGE) - from;
        // SAFETY: whole pages of the mapping, since `add` found room for
        // `code`, and none of what they hold runs now (the module's text). The
        // bytes written are past every fragment that is there.
        unsafe {
            let pages = self.base.as_ptr().add(from).cast::<libc::c_void>();
            let allow = |len, rights| libc::mprotect(pages, len, rights) == 0;
            let written = allow(len, libc::PROT_READ | libc::PROT_WRITE) && {
                (self.base.as_ptr().add(self.used))
                    .copy_from_nonoverlapping(code.as_ptr(), code.len());
                allow(len, libc::PROT_READ | libc::PROT_EXEC)
            };
            if !written {
                // A refusal can come after the first page has changed, and
                // callers hold addresses of the code that is in it.
                if self.used > from && !allow(PAGE, libc::PROT_READ | libc::PROT_EXEC) {
                    eprintln!("patina: the system took back the right to run compiled code");
                    std::process::abort();
                }
                return false;
            }
            #[cfg(target_os = "macos")]
            sys_icache_invalidate(pages, len);
            #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
            __clear_cache(pages, pages.byte_add(len));
        }
        true
    }

    /// Have the system refuse to make the pages from the second on writable:
    /// they become a file's, opened to be read.
    #[cfg(test)]
    pub(super) fn refuse_past_the_first_page(&mut self) {
        use std::os::fd::AsRawFd;
        let file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
        // SAFETY: pages of this mapping, which hold no code yet.
        let at = unsafe {
            libc::mmap(
                self.base.as_ptr().add(PAGE).cast(),
                self.len - PAGE,
                libc::PROT_READ,
                libc::MAP_SHARED | libc::MAP_FIXED,
                file.as_raw_fd(),
                0,
            )
        };
        assert_ne!(at, libc::MAP_FAILED);
    }
}

impl Drop for CodeMemory {
    fn drop(&mut self) {
        // SAFETY: the mapping `new` made. Whoever runs its code keeps this
        // value for as long (`enter`'s contract).
        unsafe { libc::munmap(self.base.as_ptr().cast(), self.len) };
    }
}
