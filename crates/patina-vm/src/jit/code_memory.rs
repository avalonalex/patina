//! Memory for compiled code (`PRD/JIT_PRD.md` §5.11): blocks of ordinary pages,
//! each written and then made executable, and never both at once. A block that
//! has code already is made writable again for the next. That is sound because
//! code is added from Rust, on the thread that runs it, so none of it runs
//! meanwhile.
//!
//! A block goes back to the system with the last body in it, but for one, which
//! stays for the next body: a program may run many forms that are each compiled
//! and gone again, and each would map a block. Code never moves and no body gets
//! another, so nothing waits for old code to finish: the machine gives a body up
//! once no frame, closure or continuation has it, and only then its code.

use super::Fragment;
use patina_core::Heap;
use patina_core::heap::CodeCharge;
use std::ptr::NonNull;

/// The bytes of a block, unless one body needs more. It is what `mprotect`
/// takes: a multiple of every page size of the systems the tier runs on, the
/// largest of which is that of some arm64 Linux kernels.
pub(super) const BLOCK: usize = 64 << 10;

unsafe extern "C" {
    #[cfg(target_os = "macos")]
    fn sys_icache_invalidate(start: *mut libc::c_void, len: usize);
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    fn __clear_cache(start: *mut libc::c_void, end: *mut libc::c_void);
}

/// The code of a machine's bodies, up to a size.
pub(super) struct CodeMemory {
    blocks: Vec<Shared>,
    most: usize,
}

/// A block, the bodies that have code in it, and its bytes' charge to the heap.
struct Shared {
    block: Block,
    bodies: usize,
    _charge: CodeCharge,
}

impl CodeMemory {
    pub(super) fn new(most: usize) -> CodeMemory {
        CodeMemory {
            blocks: Vec::new(),
            most,
        }
    }

    /// The most bytes of blocks that there may be.
    pub(super) fn most(&self) -> usize {
        self.most
    }

    /// The bytes of the blocks.
    pub(super) fn bytes(&self) -> usize {
        self.blocks.iter().map(|shared| shared.block.len).sum()
    }

    /// Add a body's `fragments`, and answer where its first one is, by which
    /// [`Self::release`] knows the body. `None`, and nothing has changed, where
    /// that would be more than there may be, or the system refuses.
    pub(super) fn add(&mut self, heap: &Heap, fragments: &[Fragment]) -> Option<usize> {
        let room = |shared: &Shared| shared.block.end_with(fragments).is_some();
        let at = match self.blocks.iter().position(room) {
            Some(at) => at,
            None => {
                let bytes = (fragments.iter()).map(|code| code.bytes.len() + code.align);
                let len = bytes.sum::<usize>().next_multiple_of(BLOCK);
                if self.bytes() + len > self.most {
                    return None;
                }
                self.blocks.push(Shared {
                    block: Block::new(len)?,
                    bodies: 0,
                    _charge: heap.charge_code(len),
                });
                self.blocks.len() - 1
            }
        };
        let shared = &mut self.blocks[at];
        let places = shared.block.add(fragments);
        shared.bodies += usize::from(places.is_some());
        if shared.bodies == 0 {
            self.blocks.swap_remove(at);
        }
        places.map(|places| places[0])
    }

    /// The body whose first fragment is at `entry` is no more. Answers whether
    /// that was the last of its block, which makes room for others.
    pub(super) fn release(&mut self, entry: usize) -> bool {
        let holds = |shared: &Shared| {
            let start = shared.block.base.as_ptr().addr();
            (start..start + shared.block.used).contains(&entry)
        };
        let at = self.blocks.iter().position(holds).expect("its block");
        self.blocks[at].bodies -= 1;
        if self.blocks[at].bodies > 0 {
            return false;
        }
        let empty = self.blocks.iter().filter(|shared| shared.bodies == 0);
        if empty.count() > 1 || self.blocks[at].block.len > BLOCK {
            self.blocks.swap_remove(at);
        } else {
            self.blocks[at].block.used = 0;
        }
        true
    }
}

/// Executable memory of a size.
pub(super) struct Block {
    base: NonNull<u8>,
    len: usize,
    used: usize,
}

impl Block {
    /// Room for `len` bytes, or `None` where the system refuses it.
    pub(super) fn new(len: usize) -> Option<Block> {
        let len = len.checked_next_multiple_of(BLOCK)?;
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
        (base != libc::MAP_FAILED).then(|| Block {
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

    /// Where `code` goes that comes after the first `used` bytes.
    fn place(used: usize, code: &Fragment) -> usize {
        used.next_multiple_of(code.align)
    }

    /// What is used once `fragments` are there too, if they fit.
    fn end_with(&self, fragments: &[Fragment]) -> Option<usize> {
        let end = |used, code: &Fragment| Self::place(used, code) + code.bytes.len();
        Some(fragments.iter().fold(self.used, end)).filter(|&end| end <= self.len)
    }

    /// Add `fragments`, each with the addresses of the others that it names,
    /// and answer where each one is. `None`, and nothing has changed, where
    /// they do not fit or the system refuses.
    pub(super) fn add(&mut self, fragments: &[Fragment]) -> Option<Vec<usize>> {
        let base = self.base.as_ptr().addr();
        let mut code = vec![0; self.end_with(fragments)? - self.used];
        let mut end = self.used;
        let mut places = Vec::with_capacity(fragments.len());
        for fragment in fragments {
            places.push(Self::place(end, fragment));
            end = places[places.len() - 1] + fragment.bytes.len();
        }
        for (fragment, &at) in fragments.iter().zip(&places) {
            let bytes = &mut code[at - self.used..][..fragment.bytes.len()];
            bytes.copy_from_slice(&fragment.bytes);
            for &(offset, start) in &fragment.addresses {
                let named = fragments.iter().position(|other| other.start == start)?;
                let address = (base + places[named]) as u64;
                bytes[offset..][..8].copy_from_slice(&address.to_ne_bytes());
            }
        }
        self.write(&code).then(|| {
            self.used = end;
            places.into_iter().map(|at| base + at).collect()
        })
    }

    /// Have the system refuse to make the pages from the second on writable:
    /// they become a file's, opened to be read. None of the code is there yet.
    #[cfg(test)]
    pub(super) fn refuse_past_the_first_page(&mut self) {
        use std::os::fd::AsRawFd;
        const FIRST: usize = 16 << 10;
        assert!(self.used <= FIRST);
        let file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
        // SAFETY: pages of this mapping, which hold no code.
        let at = unsafe {
            libc::mmap(
                self.base.as_ptr().add(FIRST).cast(),
                self.len - FIRST,
                libc::PROT_READ,
                libc::MAP_SHARED | libc::MAP_FIXED,
                file.as_raw_fd(),
                0,
            )
        };
        assert_ne!(at, libc::MAP_FAILED);
    }

    /// Write `code` past what is used, and make it executable. Where the system
    /// refuses either, what was there before still runs.
    fn write(&mut self, code: &[u8]) -> bool {
        // SAFETY: the whole mapping, since `add` found room for `code`, and
        // none of what it holds runs now (the module's text). The bytes written
        // are past every fragment that is there.
        unsafe {
            let pages = self.base.as_ptr().cast::<libc::c_void>();
            let allow = |rights| libc::mprotect(pages, self.len, rights) == 0;
            let to = self.base.as_ptr().add(self.used);
            let written = allow(libc::PROT_READ | libc::PROT_WRITE) && {
                to.copy_from_nonoverlapping(code.as_ptr(), code.len());
                allow(libc::PROT_READ | libc::PROT_EXEC)
            };
            if !written {
                // A refusal can come after the first page has changed, and
                // callers hold addresses of the code that is there.
                if self.used > 0 && !allow(libc::PROT_READ | libc::PROT_EXEC) {
                    eprintln!("patina: the system took back the right to run compiled code");
                    std::process::abort();
                }
                return false;
            }
            #[cfg(target_os = "macos")]
            sys_icache_invalidate(to.cast(), code.len());
            #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
            __clear_cache(to.cast(), to.add(code.len()).cast());
        }
        true
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        // SAFETY: the mapping `new` made. Whoever runs its code keeps this
        // value for as long (`enter`'s contract).
        unsafe { libc::munmap(self.base.as_ptr().cast(), self.len) };
    }
}
