//! Code memory as the JIT plan's §5.11 has it: ordinary pages, written, then made executable, then the caches cleaned.
pub struct CodeMem {
    pub base: *mut u8,
    pub len: usize,
}
unsafe extern "C" {
    #[cfg(target_os = "macos")]
    fn sys_icache_invalidate(p: *mut libc::c_void, n: usize);
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    fn __clear_cache(a: *mut libc::c_void, b: *mut libc::c_void);
}
impl CodeMem {
    pub fn new(len: usize) -> CodeMem {
        let len = len.next_multiple_of(16384);
        let p = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_ANON | libc::MAP_PRIVATE,
                -1,
                0,
            )
        };
        assert!(p != libc::MAP_FAILED);
        CodeMem { base: p as *mut u8, len }
    }
    pub fn seal(&self) {
        unsafe {
            assert_eq!(
                libc::mprotect(self.base.cast(), self.len, libc::PROT_READ | libc::PROT_EXEC),
                0,
                "the system refuses executable memory"
            );
            #[cfg(target_os = "macos")]
            sys_icache_invalidate(self.base.cast(), self.len);
            #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
            __clear_cache(self.base.cast(), self.base.add(self.len).cast());
        }
    }
}
/// Instructions and cycles of this process so far (macOS), and its CPU time in ns.
pub fn counters() -> [u64; 3] {
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) };
    let ns = t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64;
    #[cfg(target_os = "macos")]
    {
        let mut r: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
        assert_eq!(unsafe { libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, (&raw mut r).cast()) }, 0);
        [r.ri_instructions, r.ri_cycles, ns]
    }
    #[cfg(not(target_os = "macos"))]
    {
        [0, 0, ns]
    }
}
