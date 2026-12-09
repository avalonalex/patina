//! The memory budget (#907, `PRD/GC_PRD.md` §17.3): moved to `patina-gc`
//! with [`HeapConfig`](crate::HeapConfig), whose `stack_cap` reads it (5a.3,
//! #1053), and re-exported here, the path hosts and tests name it by.
//!
//! One test stays: the Linux test that reads a real address-space limit in
//! a child process, since the child also builds a heap under the limit and
//! reports the reservation it got.

pub use patina_gc::budget::*;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    #[cfg(target_os = "linux")]
    use std::path::PathBuf;

    #[cfg(target_os = "linux")]
    const MIB: u64 = 1 << 20;
    #[cfg(target_os = "linux")]
    const GIB: u64 = 1 << 30;

    /// A procfs and a cgroup hierarchy of the test's own, as
    /// `patina_gc::budget`'s tests build them: `proc/self/cgroup`,
    /// `proc/self/mountinfo`, and the limit files the test writes under the
    /// mount points it names. Removed when dropped.
    #[cfg(target_os = "linux")]
    struct Tree {
        dir: PathBuf,
    }

    #[cfg(target_os = "linux")]
    impl Tree {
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
    }

    #[cfg(target_os = "linux")]
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// A v2 hierarchy mounted at the tree's `cg`, among other mounts.
    #[cfg(target_os = "linux")]
    const V2_MOUNTS: &str = "\
        22 28 0:21 / /sys rw,nosuid,nodev,noexec,relatime shared:7 - sysfs sysfs rw\n\
        23 28 0:22 / /proc rw,nosuid,nodev,noexec,relatime shared:13 - proc proc rw\n\
        31 22 0:26 / {}/cg rw,nosuid,nodev,noexec,relatime shared:9 - cgroup2 cgroup2 rw,nsdelegate,memory_recursiveprot\n";

    /// The environment variables through which
    /// `detection_reads_a_real_address_space_limit_and_a_cgroup_file`
    /// tells its child which procfs to read and where to write what it
    /// read. Test code reads them, never the detection.
    const CHILD_PROC: &str = "PATINA_BUDGET_TEST_PROC";
    const CHILD_REPORT: &str = "PATINA_BUDGET_TEST_REPORT";

    /// The child of
    /// `detection_reads_a_real_address_space_limit_and_a_cgroup_file`: run by
    /// name in a process of its own, under the limit its parent set, it
    /// reads the limits and writes them where the parent asked. Run with the
    /// rest (`--include-ignored`) it has nothing to do.
    #[test]
    #[ignore = "the child process of detection_reads_a_real_address_space_limit_and_a_cgroup_file"]
    fn report_the_limits_to_the_parent() {
        let (Some(proc), Some(report)) =
            (std::env::var_os(CHILD_PROC), std::env::var_os(CHILD_REPORT))
        else {
            return;
        };
        let limits = MemoryLimits::read(Some(Path::new(&proc)));
        let field = |size: Option<u64>| size.map_or("-".to_string(), |n| n.to_string());
        // A heap made under the limit, which sizes its reservation by the
        // real cgroup files, not the injected ones: what that detection
        // asks for, and what the heap got.
        let heap = crate::heap::Heap::new();
        let text = format!(
            "{} {} {} {} {} {} {}\n",
            field(limits.physical),
            field(limits.cgroup),
            field(limits.address_space),
            limits.default_stack_cap(),
            limits.heap_reservation_bytes(),
            MemoryLimits::detect().heap_reservation_bytes(),
            heap.reservation_range().len(),
        );
        std::fs::write(report, text).unwrap();
    }

    /// On Linux, the detection in a process that really is under the limits
    /// (`PRD/GC_PRD.md` §17.3): this test's own binary, run again as a
    /// child under `ulimit -v` of 4 GiB, with its cgroup files injected.
    /// The child reads its soft `RLIMIT_AS` as the limit set, and its
    /// default stack cap fits under a quarter of it; with a 512 MiB cgroup
    /// limit injected as well, the cap is a quarter of that.
    ///
    /// Linux only: macOS refuses to set `RLIMIT_AS`.
    #[test]
    #[cfg(target_os = "linux")]
    fn detection_reads_a_real_address_space_limit_and_a_cgroup_file() {
        type Report = (Option<u64>, Option<u64>, Option<u64>, u64, u64, (u64, u64));
        let run = |name: &str, max: &str| -> Report {
            let tree = Tree::new(name, "0::/job\n", V2_MOUNTS);
            tree.write("cg/job/memory.max", max);
            let report = tree.dir.join("report");
            let status = std::process::Command::new("sh")
                .arg("-c")
                .arg(r#"ulimit -S -v 4194304 && exec "$0" "$@""#)
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "heap::budget::tests::report_the_limits_to_the_parent",
                    "--ignored",
                    "--test-threads=1",
                ])
                .env(CHILD_PROC, tree.proc())
                .env(CHILD_REPORT, &report)
                .status()
                .unwrap();
            assert!(status.success(), "{name}: the child, {status}");
            let text = std::fs::read_to_string(&report).unwrap();
            let fields: Vec<Option<u64>> = text
                .split_whitespace()
                .map(|field| field.parse().ok())
                .collect();
            assert_eq!(fields.len(), 7, "{name}: {text:?}");
            let [physical, cgroup, address_space, cap, heap, real, made] = fields[..] else {
                unreachable!()
            };
            let (cap, heap) = (cap.expect("the cap"), heap.expect("the heap's"));
            let made = (
                real.expect("the real size"),
                made.expect("the heap's reservation"),
            );
            (physical, cgroup, address_space, cap, heap, made)
        };

        let (physical, cgroup, address_space, cap, heap, made) = run("child-max", "max\n");
        let physical = physical.expect("physical memory");
        assert_eq!(cgroup, None);
        assert_eq!(address_space, Some(4 * GIB), "ulimit -v counts KiB");
        assert_eq!(cap, GIB.min(physical / 4).max(STACK_CAP_FLOOR));
        assert!(cap <= GIB, "under a quarter of the address space");
        // The heap's reservation is a quarter of the address space too
        // (T2-20), and a heap made under the limit gets it whole, with no
        // halving. (This child makes no VM, so no stack is reserved beside
        // it; `stack_max_cli.rs` starts the binary, which reserves both,
        // under the same limit.)
        let whole = |size: u64| size & !(HEAP_RESERVATION_UNIT - 1);
        assert_eq!(
            heap,
            whole(GIB.min(physical / 4 * 3)).max(HEAP_RESERVATION_FLOOR)
        );
        let (real, made) = made;
        assert!(real <= GIB, "the real detection's size, {real}");
        assert_eq!(
            made, real,
            "a heap's reservation made whole under ulimit -v"
        );

        let (physical, cgroup, address_space, cap, heap, _) = run("child-512m", "536870912\n");
        assert_eq!(cgroup, Some(512 * MIB));
        assert_eq!(address_space, Some(4 * GIB));
        let budget = physical.expect("physical memory").min(512 * MIB);
        assert_eq!(cap, (budget / 4).max(STACK_CAP_FLOOR));
        assert_eq!(heap, whole(budget / 4 * 3).max(HEAP_RESERVATION_FLOOR));
    }
}
