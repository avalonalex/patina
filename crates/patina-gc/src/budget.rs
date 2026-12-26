//! The memory budget (#907, `PRD/GC_PRD.md` §17.3): what the process can
//! find out about the memory it may use, and the main stack's default cap
//! fitted to it.
//!
//! Three readings, each `None` where there is nothing to read or the read
//! fails, so that detection never fails startup:
//!
//! - **physical memory**: `hw.memsize` on macOS, `_SC_PHYS_PAGES` pages of
//!   `_SC_PAGESIZE` on Linux;
//! - **the cgroup limit** (Linux): the memory limit of the process's own
//!   cgroup, v2's `memory.max` or v1's `memory.limit_in_bytes`, and of each
//!   cgroup above it, which binds the process as its own does; the smallest
//!   of them. (A v1 hierarchy without hierarchical accounting, which older
//!   kernels allowed, is read the same way: an ancestor's limit that does
//!   not bind there can only make the reading smaller.)
//! - **the soft `RLIMIT_AS`**, the address space the process may map.
//!
//! **B**, the budget every default derives from, is the smaller of the
//! first two: never the host's memory alone where a container's limit is
//! lower. [`MemoryLimits::default_stack_cap`] is the main stack's default
//! from it, min(8 GiB, 25%·B), and under `RLIMIT_AS` a quarter of that
//! too, since the stack is one of several reservations the limit has to
//! hold. [`MemoryLimits::default_heap_limit`] is the heap's default limit,
//! min(4 GiB, 75%·B) (Q2 on #1057, 2026-12-25), and
//! [`MemoryLimits::heap_reservation_bytes`] its reservation, min(16 GiB,
//! 75%·B) (T2-5 on #1053), and a quarter of `RLIMIT_AS` too (T2-20,
//! 2026-12-07): address space, not memory, and more of it than the default
//! limit, so that a large object finds its blocks in a heap whose free ones
//! are scattered. A limit set above it asks for a reservation that holds it
//! ([`MemoryLimits::heap_reservation_for`]).
//!
//! A cap a configuration sets is held to B too
//! ([`MemoryLimits::stack_cap_for`], [`MemoryLimits::heap_limit_for`],
//! #929): a cap is a bound on memory, and
//! no bound above the machine's memory is one a program can reach by using
//! it, while its reservation would take address space from everything else
//! the process maps.
//!
//! **What reads them.** The VM's stack cap
//! ([`HeapConfig::stack_cap`](crate::config::HeapConfig::stack_cap), #907's
//! second half), detected once for each machine built, and the size of the
//! heap's reservation, which core reads when it builds a heap. The fitting
//! logic is tested under injected values.
//!
//! The module moved here from core with [`HeapConfig`](crate::config::HeapConfig)
//! (5a.3, #1053), whose `stack_cap` reads it: 5a.2 had left it in core as
//! "core's", which it stopped being once the configuration it serves joined
//! the collector's contract.
//!
//! macOS has no cgroups and refuses to set `RLIMIT_AS` (`ulimit -v`
//! answers "Invalid argument" on macOS 27.2), so the test that reads a real
//! limit runs on the Linux CI leg, in a child process; the cgroup files are
//! found through a procfs directory the detection is handed, which a test
//! points at a tree of its own on either leg. That test stays in core
//! (`heap::budget`), since its child also builds a heap under the limit.

use crate::space::blocks::{BLOCK, CARVE_PER_BLOCK, METADATA_PER_BLOCK};
use std::path::{Path, PathBuf};

/// The main stack's default cap however much memory there is.
pub const STACK_CAP_CEILING: u64 = 8 << 30;

/// The least the main stack's default cap is, however little memory or
/// address space there is: a default below it would refuse programs that
/// run today in a few megabytes of stack, and startup never fails for it.
pub const STACK_CAP_FLOOR: u64 = 2 << 20;

/// The main stack's share of B, and of `RLIMIT_AS`: one part in four.
const STACK_SHARE: u64 = 4;

/// The heap's default limit however much memory there is: 4 GiB, the
/// owner's ruling of 2026-12-25 (Q2 on #1057). `--heap-max`,
/// `PATINA_HEAP_MAX` and `HeapConfig::max_heap` set another.
pub const HEAP_LIMIT_DEFAULT: u64 = 4 << 30;

/// The least a heap's limit is: 16 MiB. A program that imports most of the
/// bundled libraries holds 12 MiB once they are loaded, on either backend.
pub const HEAP_LIMIT_FLOOR: u64 = 16 << 20;

/// The heap's reservation however much memory there is, unless its limit is
/// set above it: 16 GiB (T2-5 on #1053).
pub const HEAP_RESERVATION_CEILING: u64 = 16 << 30;

/// The least the heap's reservation is asked for, and what a memory that
/// commits what it reserves (an allocation, `VirtualMemory::lazy`) is asked
/// for alone: 64 MiB, and 4 MiB under Miri, which zeroes each one and in
/// whose runs every heap of core's tests makes one.
pub const HEAP_RESERVATION_FLOOR: u64 = if cfg!(miri) { 4 << 20 } else { 64 << 20 };

/// The heap's share of `RLIMIT_AS`, as the stack's: one part in four
/// (T2-20). The two leave half the limit for what the process allocates.
const HEAP_ADDRESS_SHARE: u64 = 4;

/// What the heap's reservation is a whole number of: 2 MiB, a multiple of
/// every page size a system maps by default (4, 16 and 64 KiB), so that the
/// size asked for is the size a reservation is made at, which rounds up to
/// a page. Three quarters of B or a quarter of a limit need not be one.
pub const HEAP_RESERVATION_UNIT: u64 = 2 << 20;

/// A cgroup limit file's value from which it means "no limit": cgroup v1
/// writes its largest page count in bytes there, `LONG_MAX` rounded down to
/// a page (`0x7FFF_FFFF_FFFF_F000` with 4 KiB pages), where v2 writes
/// `max`.
const CGROUP_NO_LIMIT: u64 = 1 << 62;

/// What the process can find out about the memory it may use. Each is in
/// bytes, and `None` where it is unlimited, absent or unreadable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MemoryLimits {
    /// The machine's physical memory.
    pub physical: Option<u64>,
    /// The memory limit of the process's cgroup: the smallest set on it or
    /// on a cgroup above it.
    pub cgroup: Option<u64>,
    /// The soft `RLIMIT_AS`.
    pub address_space: Option<u64>,
}

impl MemoryLimits {
    /// Read the three from the system. Never fails: a reading that cannot
    /// be made is `None`. Read at each call, and nothing is kept.
    pub fn detect() -> Self {
        Self::read(cfg!(target_os = "linux").then(|| Path::new("/proc")))
    }

    /// As [`Self::detect`], with the cgroup files found through the procfs
    /// mounted at `proc`: `proc/self/cgroup` names the process's cgroup and
    /// `proc/self/mountinfo` where its hierarchy is mounted. `None` reads
    /// no cgroup, as on a system without them. The tests' way in, this
    /// crate's and core's (`heap::budget`'s child process), hence public and
    /// hidden: it is no part of the configuration a host sets.
    #[doc(hidden)]
    pub fn read(proc: Option<&Path>) -> Self {
        Self {
            physical: physical_memory(),
            cgroup: proc.and_then(cgroup_limit),
            address_space: address_space_limit(),
        }
    }

    /// B: the smaller of physical memory and the cgroup limit, or the one
    /// that is known. `None` where neither is.
    pub fn budget(&self) -> Option<u64> {
        match (self.physical, self.cgroup) {
            (Some(physical), Some(cgroup)) => Some(physical.min(cgroup)),
            (physical, cgroup) => physical.or(cgroup),
        }
    }

    /// The main stack's default cap: min(8 GiB, 25%·B), and at most a
    /// quarter of `RLIMIT_AS` where one is set, never below
    /// [`STACK_CAP_FLOOR`]. Unknown memory leaves the 8 GiB, and a limit too
    /// small for the floor gives the floor.
    pub fn default_stack_cap(&self) -> u64 {
        let mut cap = STACK_CAP_CEILING;
        if let Some(budget) = self.budget() {
            cap = cap.min(budget / STACK_SHARE);
        }
        if let Some(address_space) = self.address_space {
            cap = cap.min(address_space / STACK_SHARE);
        }
        cap.max(STACK_CAP_FLOOR)
    }

    /// The size the heap's reservation is asked for (5a.2, #1053): min(16
    /// GiB, 75%·B), and at most a quarter of `RLIMIT_AS` where one is set
    /// (T2-20, 2026-12-07), rounded down to [`HEAP_RESERVATION_UNIT`], and
    /// never below [`HEAP_RESERVATION_FLOOR`]. Unknown memory leaves the 16
    /// GiB. A size the system refuses is halved where it is reserved, down
    /// to the floor (`Reservation`).
    ///
    /// Every heap object is allocated from it (#1057). It is what a heap of
    /// the default limit asks for; [`Self::heap_reservation_for`] is any
    /// other's.
    pub fn heap_reservation_bytes(&self) -> u64 {
        let mut size = HEAP_RESERVATION_CEILING;
        if let Some(budget) = self.budget() {
            size = size.min(budget / 4 * 3);
        }
        if let Some(address_space) = self.address_space {
            size = size.min(address_space / HEAP_ADDRESS_SHARE);
        }
        (size & !(HEAP_RESERVATION_UNIT - 1)).max(HEAP_RESERVATION_FLOOR)
    }

    /// The size a heap whose limit is `limit` bytes asks for (5e.7, #1057):
    /// [`Self::heap_reservation_bytes`], or as many whole
    /// [`HEAP_RESERVATION_UNIT`]s as hold that limit's blocks and what a
    /// carve keeps beside them, where that is more. For a limit that was set
    /// (`HeapConfig::heap_reservation_in`): `RLIMIT_AS` is not read for one
    /// above the default's reservation, as it is not for a stack cap that was
    /// asked for ([`Self::stack_cap_for`]): what it refuses is
    /// halved until it is granted, and the heap's limit held to what was.
    pub fn heap_reservation_for(&self, limit: u64) -> u64 {
        let blocks = limit.div_ceil((BLOCK + METADATA_PER_BLOCK) as u64);
        // One more for the padding before the first.
        let holds = blocks
            .saturating_mul((BLOCK + CARVE_PER_BLOCK) as u64)
            .saturating_add(BLOCK as u64);
        let holds = (holds.checked_next_multiple_of(HEAP_RESERVATION_UNIT))
            .unwrap_or(!(HEAP_RESERVATION_UNIT - 1));
        self.heap_reservation_bytes().max(holds)
    }

    /// The heap's default limit: min(4 GiB, 75%·B), never below
    /// [`HEAP_LIMIT_FLOOR`]. Unknown memory leaves the 4 GiB.
    pub fn default_heap_limit(&self) -> u64 {
        let share = self.budget().map_or(u64::MAX, |budget| budget / 4 * 3);
        HEAP_LIMIT_DEFAULT.min(share).max(HEAP_LIMIT_FLOOR)
    }

    /// The heap's limit where a configuration asked for `asked` bytes: the
    /// smaller of what was asked and B, never below [`HEAP_LIMIT_FLOOR`],
    /// for the reasons [`Self::stack_cap_for`] gives.
    pub fn heap_limit_for(&self, asked: u64) -> u64 {
        asked
            .min(self.budget().unwrap_or(u64::MAX))
            .max(HEAP_LIMIT_FLOOR)
    }

    /// The memory the process may use, as `(gc-stats)`'s `memory-budget`
    /// says it: B, or `RLIMIT_AS` where that is less. `None` where nothing
    /// is known.
    pub fn memory_budget(&self) -> Option<u64> {
        match (self.budget(), self.address_space) {
            (Some(budget), Some(space)) => Some(budget.min(space)),
            (budget, space) => budget.or(space),
        }
    }

    /// The main stack's cap where a configuration asked for `asked` bytes
    /// (#929; the owner's ruling of 2026-11-26 on #782's Q9): the smaller
    /// of what was asked and B, never below [`STACK_CAP_FLOOR`]. Where B is
    /// unknown the cap is what was asked.
    ///
    /// Since #908 a cap is a reservation of address space, made when the
    /// machine is built. A cap written to mean "no limit" took half of the
    /// process's address space, and a 42nd machine built with one found
    /// none left. Held to B, a cap is one a stack could fill without
    /// swap, the same on every run on one machine, and thousands of
    /// machines fit a process whatever each asked for. `RLIMIT_AS` is not
    /// read here: a reservation it refuses is halved until it is granted,
    /// as before (`Reservation`).
    pub fn stack_cap_for(&self, asked: u64) -> u64 {
        let cap = match self.budget() {
            Some(budget) => asked.min(budget),
            None => asked,
        };
        cap.max(STACK_CAP_FLOOR)
    }
}

/// The machine's physical memory: `hw.memsize`.
#[cfg(target_os = "macos")]
fn physical_memory() -> Option<u64> {
    let mut bytes: u64 = 0;
    let mut len = size_of::<u64>();
    // SAFETY: the name is a NUL-terminated string; `sysctlbyname` writes at
    // most `len` bytes, the size of `bytes`, which lives for the call, and
    // the count it wrote into `len`; nothing is set.
    let status = unsafe {
        libc::sysctlbyname(
            c"hw.memsize".as_ptr(),
            (&raw mut bytes).cast(),
            &raw mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    (status == 0 && len == size_of::<u64>() && bytes != 0).then_some(bytes)
}

/// The machine's physical memory: its page count times its page size.
#[cfg(target_os = "linux")]
fn physical_memory() -> Option<u64> {
    // SAFETY: `sysconf` reads a configuration value.
    let (pages, page) = unsafe {
        (
            libc::sysconf(libc::_SC_PHYS_PAGES),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    let pages = u64::try_from(pages).ok().filter(|&pages| pages != 0)?;
    let page = u64::try_from(page).ok().filter(|&page| page != 0)?;
    pages.checked_mul(page)
}

/// No physical memory to read.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn physical_memory() -> Option<u64> {
    None
}

/// The soft `RLIMIT_AS`, or `None` where it is unlimited or cannot be read.
#[cfg(unix)]
fn address_space_limit() -> Option<u64> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes the one `rlimit` it is given, which lives
    // for the call, and reads nothing else.
    let status = unsafe { libc::getrlimit(libc::RLIMIT_AS, &mut limit) };
    if status != 0 || limit.rlim_cur == libc::RLIM_INFINITY {
        return None;
    }
    bytes(limit.rlim_cur)
}

/// No address-space limit to read.
#[cfg(not(unix))]
fn address_space_limit() -> Option<u64> {
    None
}

/// A count the system gave in a type of its own (`rlim_t`, which is not
/// `u64` on every Unix), as bytes.
#[cfg(unix)]
fn bytes<T: TryInto<u64>>(count: T) -> Option<u64> {
    count.try_into().ok()
}

/// The memory limit of the process's cgroup, through the procfs at `proc`:
/// the smallest limit set on the cgroup `proc/self/cgroup` names or on a
/// cgroup above it, up to where `proc/self/mountinfo` says its hierarchy is
/// mounted. `None` where there is no cgroup, no limit, or a file that
/// cannot be read or does not parse.
///
/// A process is in one cgroup of the v2 hierarchy (`0::/path`) and one of
/// each v1 hierarchy (`7:memory:/path`). Where a v1 hierarchy has the
/// memory controller, the limits are its `memory.limit_in_bytes`, as on a
/// hybrid system; otherwise they are the v2 hierarchy's `memory.max`.
fn cgroup_limit(proc: &Path) -> Option<u64> {
    let membership = std::fs::read_to_string(proc.join("self/cgroup")).ok()?;
    let mountinfo = std::fs::read_to_string(proc.join("self/mountinfo")).ok()?;
    let (mut v1, mut v2) = (None, None);
    for line in membership.lines() {
        let mut fields = line.splitn(3, ':');
        let (Some(hierarchy), Some(controllers), Some(path)) =
            (fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        if controllers.split(',').any(|name| name == "memory") {
            v1 = v1.or(Some(path));
        } else if hierarchy == "0" && controllers.is_empty() {
            v2 = v2.or(Some(path));
        }
    }
    let (path, file, mount) = match (v1, v2) {
        (Some(path), _) => (
            path,
            "memory.limit_in_bytes",
            cgroup_mount(&mountinfo, |fstype, options| {
                fstype == "cgroup" && options.split(',').any(|name| name == "memory")
            })?,
        ),
        (None, Some(path)) => (
            path,
            "memory.max",
            cgroup_mount(&mountinfo, |fstype, _| fstype == "cgroup2")?,
        ),
        (None, None) => return None,
    };

    // The cgroup's directory: the mount point, then the cgroup's path below
    // the mount's root. A path that is not below the root, or that climbs
    // out of it (`/..`, a cgroup outside the process's cgroup namespace),
    // has no directory under this mount but the mount point itself.
    let below = if mount.root == "/" {
        path
    } else {
        match path.strip_prefix(mount.root.as_str()) {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => rest,
            _ => "",
        }
    };
    let mut dir = mount.point.clone();
    if below.split('/').all(|name| name != "..") {
        dir.extend(
            below
                .split('/')
                .filter(|name| !name.is_empty() && *name != "."),
        );
    }

    // The cgroup's own limit and each ancestor's, up to the mount point.
    // `dir` is the mount point with names pushed, so the walk ends there.
    let mut limit: Option<u64> = None;
    loop {
        if let Some(bytes) = cgroup_limit_file(&dir.join(file)) {
            limit = Some(limit.map_or(bytes, |least| least.min(bytes)));
        }
        if dir == mount.point || !dir.pop() {
            return limit;
        }
    }
}

/// One limit file: a decimal byte count, or `max` (v2) or a count no
/// machine has (v1) for no limit.
fn cgroup_limit_file(file: &Path) -> Option<u64> {
    let text = std::fs::read_to_string(file).ok()?;
    let bytes: u64 = text.trim().parse().ok()?;
    (bytes < CGROUP_NO_LIMIT).then_some(bytes)
}

/// Where a cgroup hierarchy is mounted, and the cgroup its mount shows as
/// its root.
struct CgroupMount {
    root: String,
    point: PathBuf,
}

/// The first mount in `mountinfo` whose filesystem type and super options
/// `wanted` accepts. A line is `id parent major:minor root point options
/// [optional…] - fstype source super-options` (proc(5)).
fn cgroup_mount(mountinfo: &str, wanted: impl Fn(&str, &str) -> bool) -> Option<CgroupMount> {
    mountinfo.lines().find_map(|line| {
        let (mount, filesystem) = line.split_once(" - ")?;
        let mut filesystem = filesystem.split(' ');
        let (fstype, _source, options) =
            (filesystem.next()?, filesystem.next()?, filesystem.next()?);
        if !wanted(fstype, options) {
            return None;
        }
        let mut mount = mount.split(' ').skip(3);
        let (root, point) = (mount.next()?, mount.next()?);
        // A mount point is an absolute path. Anything else is no line the
        // kernel wrote, and a limit file must not be looked for under the
        // working directory.
        let point = PathBuf::from(unescape(point)?);
        point.is_absolute().then_some(CgroupMount {
            root: unescape(root)?,
            point,
        })
    })
}

/// A `mountinfo` path field with its escapes undone: the kernel writes a
/// space, a tab, a newline and a backslash as `\040`, `\011`, `\012` and
/// `\134`, a backslash and three octal digits. `None` where the result is
/// not UTF-8.
fn unescape(field: &str) -> Option<String> {
    let escaped = field.as_bytes();
    let mut plain = Vec::with_capacity(escaped.len());
    let mut at = 0;
    while at < escaped.len() {
        let octal = (escaped[at] == b'\\')
            .then(|| escaped.get(at + 1..at + 4))
            .flatten()
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        match octal {
            Some(byte) => {
                plain.push(byte);
                at += 4;
            }
            None => {
                plain.push(escaped[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(plain).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KIB: u64 = 1 << 10;
    const MIB: u64 = 1 << 20;
    const GIB: u64 = 1 << 30;

    fn limits(
        physical: Option<u64>,
        cgroup: Option<u64>,
        address_space: Option<u64>,
    ) -> MemoryLimits {
        MemoryLimits {
            physical,
            cgroup,
            address_space,
        }
    }

    /// B is the smaller of physical memory and the cgroup limit, and the
    /// one that is known where only one is.
    #[test]
    fn the_budget_is_the_smaller_of_memory_and_the_cgroup_limit() {
        assert_eq!(limits(None, None, None).budget(), None);
        assert_eq!(limits(Some(24 * GIB), None, None).budget(), Some(24 * GIB));
        assert_eq!(limits(None, Some(GIB), None).budget(), Some(GIB));
        assert_eq!(
            limits(Some(24 * GIB), Some(GIB), None).budget(),
            Some(GIB),
            "a container's limit below the host's memory"
        );
        assert_eq!(
            limits(Some(4 * GIB), Some(64 * GIB), None).budget(),
            Some(4 * GIB),
            "a limit above the machine's memory"
        );
        // The address-space limit is not memory, and B does not read it.
        assert_eq!(
            limits(Some(4 * GIB), None, Some(GIB)).budget(),
            Some(4 * GIB)
        );
    }

    /// A cap a configuration set is held to B, and to nothing else (#929):
    /// the smaller of what was asked and B, the floor at least, and what
    /// was asked where no memory is known. `RLIMIT_AS` is not read: a
    /// reservation it refuses is halved where it is made.
    #[test]
    fn a_set_cap_is_held_to_the_budget() {
        let rows: &[(&str, MemoryLimits, u64, u64)] = &[
            (
                "nothing known",
                limits(None, None, None),
                u64::MAX,
                u64::MAX,
            ),
            (
                "nothing known, under the floor",
                limits(None, None, None),
                1,
                STACK_CAP_FLOOR,
            ),
            (
                "written to mean no limit, on 24 GiB",
                limits(Some(24 * GIB), None, None),
                u64::MAX,
                24 * GIB,
            ),
            (
                "one byte past B",
                limits(Some(24 * GIB), None, None),
                24 * GIB + 1,
                24 * GIB,
            ),
            (
                "B exactly",
                limits(Some(24 * GIB), None, None),
                24 * GIB,
                24 * GIB,
            ),
            (
                "above the default's ceiling and under B",
                limits(Some(24 * GIB), None, None),
                16 * GIB,
                16 * GIB,
            ),
            (
                "under B",
                limits(Some(24 * GIB), None, None),
                64 * MIB,
                64 * MIB,
            ),
            (
                "a 512 MiB container on a 64 GiB host",
                limits(Some(64 * GIB), Some(512 * MIB), None),
                8 * GIB,
                512 * MIB,
            ),
            (
                "a cgroup limit above the machine's memory",
                limits(Some(4 * GIB), Some(64 * GIB), None),
                32 * GIB,
                4 * GIB,
            ),
            (
                "only a cgroup limit",
                limits(None, Some(2 * GIB), None),
                u64::MAX,
                2 * GIB,
            ),
            (
                "an address-space limit is not read",
                limits(Some(24 * GIB), None, Some(GIB)),
                8 * GIB,
                8 * GIB,
            ),
            (
                "an address-space limit alone holds nothing",
                limits(None, None, Some(GIB)),
                u64::MAX,
                u64::MAX,
            ),
            (
                "under the floor",
                limits(Some(24 * GIB), None, None),
                0,
                STACK_CAP_FLOOR,
            ),
            (
                "a budget under the floor",
                limits(Some(MIB), None, None),
                8 * GIB,
                STACK_CAP_FLOOR,
            ),
        ];
        for (name, limits, asked, held) in rows {
            assert_eq!(limits.stack_cap_for(*asked), *held, "{name}");
        }
    }

    /// The default cap, row by row: min(8 GiB, 25%·B), a quarter of
    /// `RLIMIT_AS` where one is set, and the floor.
    #[test]
    fn the_default_stack_cap_fits_the_budget_and_the_address_space() {
        let rows: &[(&str, MemoryLimits, u64)] = &[
            ("nothing known", limits(None, None, None), 8 * GIB),
            (
                "24 GiB of memory",
                limits(Some(24 * GIB), None, None),
                6 * GIB,
            ),
            (
                "32 GiB: the ceiling exactly",
                limits(Some(32 * GIB), None, None),
                8 * GIB,
            ),
            (
                "64 GiB: the ceiling",
                limits(Some(64 * GIB), None, None),
                8 * GIB,
            ),
            (
                "the 7 GB macOS runner, which still holds 10 M frames (1.37 GB)",
                limits(Some(7_000_000_000), None, None),
                1_750_000_000,
            ),
            (
                "a 512 MiB container on a 64 GiB host",
                limits(Some(64 * GIB), Some(512 * MIB), None),
                128 * MIB,
            ),
            (
                "a cgroup limit above the machine's memory",
                limits(Some(4 * GIB), Some(64 * GIB), None),
                GIB,
            ),
            (
                "only a cgroup limit",
                limits(None, Some(2 * GIB), None),
                512 * MIB,
            ),
            (
                "ulimit -v 4 GiB on a 64 GiB host",
                limits(Some(64 * GIB), None, Some(4 * GIB)),
                GIB,
            ),
            (
                "an address-space limit above what B allows",
                limits(Some(4 * GIB), None, Some(64 * GIB)),
                GIB,
            ),
            (
                "only an address-space limit",
                limits(None, None, Some(16 * GIB)),
                4 * GIB,
            ),
            (
                "the three together: the address space is the least",
                limits(Some(64 * GIB), Some(8 * GIB), Some(GIB)),
                256 * MIB,
            ),
            (
                "an address-space limit too small for the floor",
                limits(Some(64 * GIB), None, Some(4 * MIB)),
                STACK_CAP_FLOOR,
            ),
            (
                "the floor's own quarter",
                limits(Some(8 * MIB), None, None),
                STACK_CAP_FLOOR,
            ),
            (
                "a cgroup limit of 0",
                limits(Some(64 * GIB), Some(0), None),
                STACK_CAP_FLOOR,
            ),
            (
                "an address-space limit of 0",
                limits(None, None, Some(0)),
                STACK_CAP_FLOOR,
            ),
            (
                "no overflow at the top",
                limits(Some(u64::MAX), Some(u64::MAX), Some(u64::MAX)),
                8 * GIB,
            ),
        ];
        for (what, limits, cap) in rows {
            assert_eq!(limits.default_stack_cap(), *cap, "{what}: {limits:?}");
        }
    }

    /// The sizes a sweep of `MemoryLimits` tries for each of its three
    /// readings: none, the extremes, and around each power of two `shifts`
    /// names, one below, at, one above and five thirds of it — 56 sizes for
    /// 13 shifts, 175,616 combinations.
    ///
    /// Under Miri, only the power itself (17 sizes, 4,913 combinations):
    /// the sweeps are arithmetic with no unsafe code, so Miri checks
    /// nothing in them, and the whole sweep took it 9 and 5 minutes
    /// (#1116). The native run keeps every size.
    fn sweep_sizes(shifts: [u32; 13]) -> Vec<Option<u64>> {
        let mut sizes = vec![None, Some(0), Some(1), Some(u64::MAX)];
        for shift in shifts {
            let size = 1u64 << shift;
            if cfg!(miri) {
                sizes.push(Some(size));
            } else {
                sizes.extend([
                    Some(size - 1),
                    Some(size),
                    Some(size + 1),
                    Some(size / 3 * 5),
                ]);
            }
        }
        sizes
    }

    /// Over a sweep of sizes on both sides of every bound: the cap is never
    /// below the floor nor above the ceiling, never above a quarter of B or
    /// of the address space unless that quarter is below the floor, and it
    /// is the ceiling exactly where no reading binds.
    #[test]
    fn the_default_stack_cap_stays_within_its_bounds() {
        let sizes = sweep_sizes([10, 20, 21, 22, 23, 30, 32, 33, 35, 36, 40, 62, 63]);
        for &physical in &sizes {
            for &cgroup in &sizes {
                for &address_space in &sizes {
                    let limits = limits(physical, cgroup, address_space);
                    let cap = limits.default_stack_cap();
                    assert!(
                        (STACK_CAP_FLOOR..=STACK_CAP_CEILING).contains(&cap),
                        "{limits:?}: {cap}"
                    );
                    let quarters = [limits.budget(), address_space].map(|size| size.map(|n| n / 4));
                    let binding = quarters.into_iter().flatten().min();
                    let expected = binding
                        .map_or(STACK_CAP_CEILING, |least| least.min(STACK_CAP_CEILING))
                        .max(STACK_CAP_FLOOR);
                    assert_eq!(cap, expected, "{limits:?}");
                }
            }
        }
    }

    /// The heap's default limit, row by row, and what a limit that was asked
    /// for comes to: min(4 GiB, 75%·B), or the smaller of what was asked and
    /// B, never under the floor.
    #[test]
    fn the_heap_limit_is_the_default_s_or_what_was_asked_within_the_budget() {
        // The limits, the default, and what 64 GiB and 1 GiB come to.
        type Row = (&'static str, MemoryLimits, u64, u64, u64);
        let rows: &[Row] = &[
            (
                "nothing known",
                limits(None, None, None),
                4 * GIB,
                64 * GIB,
                GIB,
            ),
            (
                "24 GiB of memory",
                limits(Some(24 * GIB), None, None),
                4 * GIB,
                24 * GIB,
                GIB,
            ),
            (
                "4 GiB: three quarters",
                limits(Some(4 * GIB), None, None),
                3 * GIB,
                4 * GIB,
                GIB,
            ),
            (
                "a 512 MiB container on a 64 GiB host",
                limits(Some(64 * GIB), Some(512 * MIB), None),
                384 * MIB,
                512 * MIB,
                512 * MIB,
            ),
            (
                "an address-space limit, which the reservation answers for",
                limits(Some(64 * GIB), None, Some(GIB)),
                4 * GIB,
                64 * GIB,
                GIB,
            ),
            (
                "too little for the floor",
                limits(Some(MIB), Some(0), None),
                HEAP_LIMIT_FLOOR,
                HEAP_LIMIT_FLOOR,
                HEAP_LIMIT_FLOOR,
            ),
        ];
        for (what, limits, default, large, small) in rows {
            assert_eq!(limits.default_heap_limit(), *default, "{what}");
            assert_eq!(limits.heap_limit_for(64 * GIB), *large, "{what}");
            assert_eq!(limits.heap_limit_for(GIB), *small, "{what}");
            assert_eq!(limits.heap_limit_for(0), HEAP_LIMIT_FLOOR, "{what}");
        }
    }

    /// A limit the default's reservation holds changes nothing, the default
    /// limit among them; a larger one asks for whole units that hold its
    /// blocks, their metadata and the carves' padding, and one no address
    /// space holds asks for the most there is, for the halving to cut.
    #[test]
    fn a_heap_s_reservation_holds_its_limit() {
        let machine = limits(Some(256 * GIB), None, None);
        let reserved = machine.heap_reservation_bytes();
        assert_eq!(reserved, 16 * GIB);
        // A check build carves generations beside its metadata, too.
        for limit in [0, GIB, machine.default_heap_limit(), 13 * GIB] {
            assert_eq!(machine.heap_reservation_for(limit), reserved);
        }
        for limit in [16 * GIB, 17 * GIB + 1, 200 * GIB] {
            let size = machine.heap_reservation_for(limit);
            assert_eq!(size % HEAP_RESERVATION_UNIT, 0);
            let holds = |size: u64| {
                let blocks = (size - BLOCK as u64) / (BLOCK + CARVE_PER_BLOCK) as u64;
                blocks * (BLOCK + METADATA_PER_BLOCK) as u64
            };
            assert!(holds(size) >= limit, "{limit}: {size}");
            assert!(
                holds(size - HEAP_RESERVATION_UNIT) < limit,
                "{limit}: {size}"
            );
        }
        assert_eq!(
            machine.heap_reservation_for(u64::MAX),
            !(HEAP_RESERVATION_UNIT - 1)
        );
        // A small machine's limit is above its reservation where it is
        // above three quarters of memory; a quarter of an address space
        // does not cut what was asked.
        let small = limits(Some(4 * GIB), None, Some(8 * GIB));
        assert_eq!(small.heap_reservation_for(GIB), 2 * GIB);
        assert!(small.heap_reservation_for(4 * GIB) > 4 * GIB);
    }

    /// What `(gc-stats)` calls the memory budget: the least of what is
    /// known, the address space with the rest.
    #[test]
    fn the_memory_budget_is_the_least_that_is_known() {
        for (limits, budget) in [
            (limits(None, None, None), None),
            (limits(Some(GIB), None, None), Some(GIB)),
            (limits(None, None, Some(MIB)), Some(MIB)),
            (limits(Some(GIB), Some(KIB), Some(MIB)), Some(KIB)),
            (limits(Some(GIB), None, Some(MIB)), Some(MIB)),
        ] {
            assert_eq!(limits.memory_budget(), budget, "{limits:?}");
        }
    }

    /// The heap's reservation, row by row: min(16 GiB, 75%·B), a quarter of
    /// `RLIMIT_AS` where one is set, a whole number of 2 MiB, and the floor.
    #[test]
    fn the_heap_reservation_fits_the_budget_and_the_address_space() {
        let rows: &[(&str, MemoryLimits, u64)] = &[
            ("nothing known", limits(None, None, None), 16 * GIB),
            (
                "24 GiB of memory",
                limits(Some(24 * GIB), None, None),
                16 * GIB,
            ),
            (
                "16 GiB, the Linux runner's: three quarters",
                limits(Some(16 * GIB), None, None),
                12 * GIB,
            ),
            (
                "the 7 GB macOS runner: 5.25 GB, down to 2 MiB",
                limits(Some(7_000_000_000), None, None),
                2503 * 2 * MIB,
            ),
            (
                "a 16 GB Linux host whose page count is not a multiple of 4: 75% is no page",
                limits(Some(4_091_302 * 4 * KIB), None, None),
                5993 * 2 * MIB,
            ),
            (
                "a cgroup limit of no whole page",
                limits(Some(64 * GIB), Some(GIB + 12_345), None),
                384 * 2 * MIB,
            ),
            (
                "an address-space limit of no whole page",
                limits(None, None, Some(4 * GIB + 3)),
                GIB,
            ),
            (
                "a 512 MiB container on a 64 GiB host",
                limits(Some(64 * GIB), Some(512 * MIB), None),
                384 * MIB,
            ),
            (
                "ulimit -v 4 GiB on a 64 GiB host",
                limits(Some(64 * GIB), None, Some(4 * GIB)),
                GIB,
            ),
            (
                "an address-space limit above what B allows",
                limits(Some(4 * GIB), None, Some(64 * GIB)),
                3 * GIB,
            ),
            (
                "only an address-space limit",
                limits(None, None, Some(16 * GIB)),
                4 * GIB,
            ),
            // Under the floor in every build: it is 64 MiB, and 4 MiB under
            // Miri.
            (
                "a budget under the floor",
                limits(Some(4 * MIB), None, None),
                HEAP_RESERVATION_FLOOR,
            ),
            (
                "an address-space limit too small for the floor",
                limits(Some(64 * GIB), None, Some(4 * MIB)),
                HEAP_RESERVATION_FLOOR,
            ),
            (
                "no overflow at the top",
                limits(Some(u64::MAX), Some(u64::MAX), Some(u64::MAX)),
                16 * GIB,
            ),
        ];
        for (what, limits, size) in rows {
            assert_eq!(limits.heap_reservation_bytes(), *size, "{what}: {limits:?}");
        }
    }

    /// Over a sweep like the stack's, with the heap's bounds (2²⁶ and 2³⁴)
    /// among its sizes: the heap's reservation is never
    /// below its floor nor above its ceiling, and is the least of the
    /// ceiling, three quarters of B and a quarter of the address space,
    /// rounded down to 2 MiB, or the floor where that is less.
    #[test]
    fn the_heap_reservation_stays_within_its_bounds() {
        let sizes = sweep_sizes([10, 20, 22, 26, 27, 30, 32, 34, 35, 36, 40, 62, 63]);
        for &physical in &sizes {
            for &cgroup in &sizes {
                for &address_space in &sizes {
                    let limits = limits(physical, cgroup, address_space);
                    let size = limits.heap_reservation_bytes();
                    assert!(
                        (HEAP_RESERVATION_FLOOR..=HEAP_RESERVATION_CEILING).contains(&size),
                        "{limits:?}: {size}"
                    );
                    assert!(
                        size.is_multiple_of(HEAP_RESERVATION_UNIT),
                        "{limits:?}: {size}"
                    );
                    let shares = [
                        limits.budget().map(|b| b / 4 * 3),
                        address_space.map(|a| a / 4),
                    ];
                    let expected = shares
                        .into_iter()
                        .flatten()
                        .fold(HEAP_RESERVATION_CEILING, u64::min);
                    let expected = (expected / HEAP_RESERVATION_UNIT * HEAP_RESERVATION_UNIT)
                        .max(HEAP_RESERVATION_FLOOR);
                    assert_eq!(size, expected, "{limits:?}");
                }
            }
        }
    }

    /// What this machine answers: its physical memory is known on the two
    /// systems the detection reads it on, and is at least the 64 MiB no
    /// machine that builds this has less than; the default cap is within
    /// its bounds and no more than a quarter of that memory.
    #[test]
    #[cfg_attr(
        miri,
        ignore = "Miri has no sysctlbyname, and reads no files under isolation"
    )]
    fn detection_reads_this_machine() {
        let limits = MemoryLimits::detect();
        if cfg!(any(target_os = "macos", target_os = "linux")) {
            let physical = limits.physical.expect("physical memory");
            assert!(physical >= 64 * MIB, "{limits:?}");
            assert!(limits.default_stack_cap() <= (physical / 4).max(STACK_CAP_FLOOR));
        }
        if !cfg!(target_os = "linux") {
            assert_eq!(limits.cgroup, None, "cgroups are Linux's");
        }
        let cap = limits.default_stack_cap();
        assert!(
            (STACK_CAP_FLOOR..=STACK_CAP_CEILING).contains(&cap),
            "{limits:?}"
        );
    }

    /// A procfs and a cgroup hierarchy of a test's own, under the system's
    /// temporary directory: `proc/self/cgroup`, `proc/self/mountinfo`, and
    /// the limit files the test writes under the mount points it names.
    /// Removed when dropped.
    struct Tree {
        dir: PathBuf,
    }

    impl Tree {
        /// `membership` is `proc/self/cgroup`'s text, and `mountinfo`
        /// `proc/self/mountinfo`'s, with each `{}` replaced by this tree's
        /// directory, so that a mount point lies inside it.
        fn new(name: &str, membership: &str, mountinfo: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("patina-budget-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let tree = Self { dir };
            // As the kernel writes a path's space.
            let here = (tree.dir.to_str())
                .expect("a UTF-8 temporary directory")
                .replace(' ', "\\040");
            tree.write("proc/self/cgroup", membership);
            tree.write("proc/self/mountinfo", &mountinfo.replace("{}", &here));
            tree
        }

        fn write(&self, file: &str, text: &str) {
            let file = self.dir.join(file);
            std::fs::create_dir_all(file.parent().expect("a file in a directory")).unwrap();
            std::fs::write(file, text).unwrap();
        }

        fn proc(&self) -> PathBuf {
            self.dir.join("proc")
        }

        fn limit(&self) -> Option<u64> {
            cgroup_limit(&self.proc())
        }
    }

    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// A v2 hierarchy mounted at the tree's `cg`, among other mounts.
    const V2_MOUNTS: &str = "\
        22 28 0:21 / /sys rw,nosuid,nodev,noexec,relatime shared:7 - sysfs sysfs rw\n\
        23 28 0:22 / /proc rw,nosuid,nodev,noexec,relatime shared:13 - proc proc rw\n\
        31 22 0:26 / {}/cg rw,nosuid,nodev,noexec,relatime shared:9 - cgroup2 cgroup2 rw,nsdelegate,memory_recursiveprot\n";

    /// Cgroup v2: the process's own `memory.max`; `max` and a missing file
    /// are no limit; and an ancestor's limit binds as the cgroup's own
    /// does, the smallest of them answering.
    #[test]
    #[cfg_attr(miri, ignore = "Miri reads no files under isolation")]
    fn a_v2_cgroup_s_limit_is_the_least_of_its_own_and_its_ancestors() {
        let membership = "0::/user.slice/user-1000.slice/session-3.scope\n";
        let tree = Tree::new("v2", membership, V2_MOUNTS);
        assert_eq!(tree.limit(), None, "no limit file at all");

        let own = "cg/user.slice/user-1000.slice/session-3.scope/memory.max";
        tree.write(own, "max\n");
        assert_eq!(tree.limit(), None, "max is no limit");

        tree.write(own, "536870912\n");
        assert_eq!(tree.limit(), Some(512 * MIB));

        tree.write("cg/user.slice/memory.max", "268435456\n");
        assert_eq!(tree.limit(), Some(256 * MIB), "a lower limit two levels up");

        tree.write("cg/user.slice/user-1000.slice/memory.max", "max\n");
        tree.write(own, "max\n");
        assert_eq!(tree.limit(), Some(256 * MIB), "an ancestor's alone");

        tree.write(own, "1048576\n");
        assert_eq!(tree.limit(), Some(MIB), "the cgroup's own, the least");

        // A limit file at the mount point is read too: a container's root
        // cgroup is its mount point, and carries the container's limit.
        tree.write("cg/memory.max", "4096\n");
        assert_eq!(tree.limit(), Some(4 * KIB));

        // A sibling's limit is nobody's.
        tree.write("cg/system.slice/memory.max", "1\n");
        assert_eq!(tree.limit(), Some(4 * KIB));
    }

    /// A container's view: its cgroup is `/`, and the limit file is at the
    /// mount point. And a mount whose root is the container's cgroup on the
    /// host, as without a cgroup namespace: the path below that root.
    #[test]
    #[cfg_attr(miri, ignore = "Miri reads no files under isolation")]
    fn a_v2_cgroup_is_found_below_its_mount_s_root() {
        let tree = Tree::new("v2-root", "0::/\n", V2_MOUNTS);
        tree.write("cg/memory.max", "2147483648\n");
        assert_eq!(tree.limit(), Some(2 * GIB));

        let mounts = "31 22 0:26 /docker/abc {}/cg rw,relatime - cgroup2 cgroup2 rw\n";
        let tree = Tree::new("v2-below", "0::/docker/abc/worker\n", mounts);
        tree.write("cg/worker/memory.max", "1073741824\n");
        tree.write("cg/memory.max", "3221225472\n");
        assert_eq!(tree.limit(), Some(GIB));

        // The mount's root itself.
        let tree = Tree::new("v2-at", "0::/docker/abc\n", mounts);
        tree.write("cg/memory.max", "3221225472\n");
        assert_eq!(tree.limit(), Some(3 * GIB));

        // A cgroup that is not below the mount's root, and one that climbs
        // out of its namespace: the mount point's limit, and no file read
        // outside the mount.
        for (name, membership) in [
            ("v2-beside", "0::/docker/abcdef\n"),
            ("v2-elsewhere", "0::/kubepods/pod1\n"),
            ("v2-climbs", "0::/../../other\n"),
        ] {
            let tree = Tree::new(name, membership, mounts);
            tree.write("cg/memory.max", "3221225472\n");
            tree.write("other/memory.max", "1\n");
            tree.write("cg/other/memory.max", "1\n");
            tree.write("cg/kubepods/pod1/memory.max", "1\n");
            tree.write("cg/docker/abcdef/memory.max", "1\n");
            tree.write("cg/def/memory.max", "1\n");
            assert_eq!(tree.limit(), Some(3 * GIB), "{membership}");
        }
        let tree = Tree::new("v2-climbs-root", "0::/../other\n", V2_MOUNTS);
        tree.write("cg/memory.max", "3221225472\n");
        tree.write("other/memory.max", "1\n");
        tree.write("cg/other/memory.max", "1\n");
        assert_eq!(tree.limit(), Some(3 * GIB), "below a root of /");
    }

    /// Cgroup v1, and a hybrid system: the memory controller's hierarchy,
    /// found by the controller's name in its list and in its mount's super
    /// options; its largest count is no limit; and where a v1 hierarchy has
    /// the memory controller, the v2 hierarchy's files are not the limit.
    #[test]
    #[cfg_attr(miri, ignore = "Miri reads no files under isolation")]
    fn a_v1_memory_cgroup_s_limit_is_read_from_its_own_hierarchy() {
        let membership = "\
            12:pids:/user.slice\n\
            7:cpu,cpuacct:/elsewhere\n\
            6:name=memoryless:/wrong\n\
            5:memory:/docker/abc\n\
            1:name=systemd:/user.slice/session.scope\n\
            0::/user.slice/session.scope\n";
        let mounts = "\
            30 22 0:25 / {}/unified rw,nosuid - cgroup2 cgroup2 rw,nsdelegate\n\
            33 29 0:28 / {}/cpu rw,nosuid - cgroup cgroup rw,cpu,cpuacct\n\
            35 29 0:30 / {}/mem rw,nosuid - cgroup cgroup rw,memory\n";
        let tree = Tree::new("v1", membership, mounts);
        tree.write("unified/user.slice/session.scope/memory.max", "1\n");
        tree.write("cpu/elsewhere/memory.limit_in_bytes", "1\n");
        assert_eq!(tree.limit(), None);

        let own = "mem/docker/abc/memory.limit_in_bytes";
        tree.write(own, "9223372036854771712\n");
        assert_eq!(tree.limit(), None, "v1's largest count is no limit");

        tree.write(own, "805306368\n");
        assert_eq!(tree.limit(), Some(768 * MIB));

        tree.write("mem/docker/memory.limit_in_bytes", "104857600\n");
        assert_eq!(tree.limit(), Some(100 * MIB), "an ancestor's lower limit");

        // A v1 membership with no memory controller mounted: no limit, and
        // the v2 hierarchy is not consulted in its place.
        let tree = Tree::new("v1-unmounted", membership, V2_MOUNTS);
        tree.write("cg/user.slice/session.scope/memory.max", "1\n");
        assert_eq!(tree.limit(), None);
    }

    /// Whatever the files hold, detection answers, and `None` where they
    /// name no cgroup hierarchy: a missing procfs, files that are not what
    /// procfs writes, a limit that is not a number.
    #[test]
    #[cfg_attr(miri, ignore = "Miri reads no files under isolation")]
    fn a_cgroup_that_cannot_be_read_is_no_limit() {
        let missing = std::env::temp_dir().join("patina-budget-no-such-procfs");
        assert_eq!(cgroup_limit(&missing), None);
        assert_eq!(MemoryLimits::read(Some(&missing)).cgroup, None);

        for (name, membership, mounts) in [
            ("empty", "", ""),
            ("no-mounts", "0::/a\n", ""),
            ("no-membership", "", V2_MOUNTS),
            (
                "garbage",
                "not a cgroup line\n::\n0\n",
                "nor a mount line\n - \n1 2 3 - cgroup2\n",
            ),
            (
                "short-mount",
                "0::/a\n",
                "31 22 0:26 / - cgroup2 cgroup2 rw\n",
            ),
            (
                "other-fs",
                "0::/a\n",
                "31 22 0:26 / {}/cg rw - tmpfs tmpfs rw\n",
            ),
        ] {
            let tree = Tree::new(name, membership, mounts);
            tree.write("cg/a/memory.max", "1024\n");
            assert_eq!(tree.limit(), None, "{name}");
        }

        // A mount point that is not an absolute path names no mount: no
        // limit file is looked for under the working directory.
        for line in [
            "31 22 0:26 / cg rw - cgroup2 cgroup2 rw\n",
            "31 22 0:26 /  rw - cgroup2 cgroup2 rw\n",
            "31 22 0:26 / ./cg rw - cgroup2 cgroup2 rw\n",
        ] {
            assert!(
                cgroup_mount(line, |fstype, _| fstype == "cgroup2").is_none(),
                "{line:?}"
            );
        }
        let absolute = "31 22 0:26 / /cg rw - cgroup2 cgroup2 rw\n";
        assert!(cgroup_mount(absolute, |fstype, _| fstype == "cgroup2").is_some());

        let tree = Tree::new("not-a-number", "0::/a\n", V2_MOUNTS);
        for text in [
            "",
            "\n",
            "lots\n",
            "-1\n",
            "1e9\n",
            "99999999999999999999999\n",
        ] {
            tree.write("cg/a/memory.max", text);
            assert_eq!(tree.limit(), None, "{text:?}");
        }
        tree.write("cg/a/memory.max", "  4096  \n");
        assert_eq!(tree.limit(), Some(4 * KIB), "surrounding blanks");
    }

    /// A mount point with a space in it, which `mountinfo` writes `\040`.
    #[test]
    #[cfg_attr(miri, ignore = "Miri reads no files under isolation")]
    fn a_mount_point_s_escapes_are_undone() {
        assert_eq!(
            unescape("/sys/fs/cgroup").as_deref(),
            Some("/sys/fs/cgroup")
        );
        assert_eq!(
            unescape(r"/a\040b\011c\012d\134e").as_deref(),
            Some("/a b\tc\nd\\e")
        );
        assert_eq!(
            unescape(r"\04").as_deref(),
            Some(r"\04"),
            "a short escape is itself"
        );
        assert_eq!(
            unescape(r"a\x40\999").as_deref(),
            Some(r"a\x40\999"),
            "not octal"
        );
        assert_eq!(unescape(r"\377"), None, "not UTF-8");

        let mounts = "31 22 0:26 / {}/my\\040cgroups rw - cgroup2 cgroup2 rw\n";
        let tree = Tree::new("escaped", "0::/a\n", mounts);
        tree.write("my cgroups/a/memory.max", "8192\n");
        assert_eq!(tree.limit(), Some(8 * KIB));
    }
}
