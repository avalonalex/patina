//! The default collector counts bytes, not objects (#606).
//!
//! Its trigger used to fire after `max(65,536, 2 × live)` allocations, so an
//! object's size did not count: 500 vectors of 100,000 elements peaked at
//! 414 MB with no collection, and 20,000 VM continuations captured 1,000
//! frames deep at 3.2 GB with one. It now fires after `max(8 MiB, 2·L)` bytes,
//! each object charged its slot and its payload, a VM capture its snapshot,
//! and L, the bytes the last collection found live, counts the snapshots it
//! kept. A tree-walker closure and capture are charged the frames they
//! capture, each frame once an epoch at what it holds, and a capture the
//! continuation levels it is the first to hold (#991, after the estimates of
//! #637 and #656), so that a loop of closures or captures collects as often
//! as the memory they keep alive calls for.
//! These run the shapes of #606, #637 and #656 through the CLI with no GC
//! variable set, on the backends they concern, and read what the heap
//! reports in `gc-stats`.

mod common;

use common::{BOTH_BACKENDS, patina_command};
use tempfile::TempDir;

/// Before the workload: a collection that takes the garbage the libraries
/// left, which the default mode does not collect while they load, and the
/// counts after it.
const PRELUDE: &str = "(gc)
(define before (gc-stats))
";

/// The byte keys a program writes before and after its workload, in this
/// order.
const REPORT: &str = "(define after (gc-stats))
(define keys '(collections bytes-allocated bytes-reclaimed live-bytes committed-bytes))
(write (map (lambda (key) (cdr (assq key before))) keys))
(write (map (lambda (key) (cdr (assq key after))) keys))
(newline)
";

/// The adaptive interval's floor, `heap::gc::DEFAULT_MIN_BYTES`.
const FLOOR: u64 = 8 << 20;

/// What the workload did to the heap: each key's growth across it, so the
/// bootstrap's allocation, its garbage and its live set count against no
/// bound, however `lib/scheme` grows.
#[derive(Debug)]
struct Report {
    collections: u64,
    allocated: u64,
    reclaimed: u64,
    live: u64,
    committed: u64,
}

/// Run [`PRELUDE`], `workload` and [`REPORT`] on `backend`, in the default
/// GC mode, and parse what it wrote.
fn run(backend: &[&str], workload: &str) -> Report {
    let dir = TempDir::new().unwrap();
    let program = format!(
        "(import (scheme base) (scheme write) (patina debug))\n{PRELUDE}{workload}\n{REPORT}"
    );
    std::fs::write(dir.path().join("program.scm"), &program).unwrap();
    let mut args = backend.to_vec();
    args.push("program.scm");
    let output = patina_command(dir.path(), &args, &[])
        .env_remove("PATINA_GC")
        .env_remove("PATINA_GC_STRESS")
        .env_remove("PATINA_GC_ZEAL")
        .output()
        .expect("spawn patina");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "patina {args:?} failed\nstdout: {stdout}\nstderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let counts: Vec<u64> = stdout
        .replace(['(', ')'], " ")
        .split_whitespace()
        .map(|n| {
            n.parse()
                .unwrap_or_else(|_| panic!("not a count in {stdout:?}"))
        })
        .collect();
    let [c0, a0, r0, l0, m0, c1, a1, r1, l1, m1] = counts[..] else {
        panic!("{backend:?}: want ten counts, got {stdout:?}")
    };
    Report {
        collections: c1 - c0,
        allocated: a1 - a0,
        reclaimed: r1 - r0,
        live: l1.saturating_sub(l0),
        committed: m1.saturating_sub(m0),
    }
}

/// #606's first program, at 200 vectors: 160 MB in 200 allocations, which an
/// object count never collected on. The bytes collect it about every 8 MiB,
/// and the heap grows by a few vectors' worth across it, not all of them.
#[test]
fn large_garbage_vectors_collect_by_bytes() {
    let workload = "(let loop ((i 0))
  (when (< i 200) (make-vector 100000 0) (loop (+ i 1))))";
    for backend in BOTH_BACKENDS {
        let r = run(backend, workload);
        assert!(r.allocated > 160_000_000, "{backend:?}: {r:?}");
        assert!(
            r.collections >= r.allocated / FLOOR / 2,
            "{backend:?}: {r:?}"
        );
        assert!(r.reclaimed > r.allocated * 9 / 10, "{backend:?}: {r:?}");
        assert!(r.committed < 4 * FLOOR, "{backend:?}: {r:?}");
    }
}

/// The deeper a VM capture, the more it copies, and the trigger is charged
/// what it copied: #606's second program, at 1,000 captures, allocates about
/// 150 MB and collects about every 8 MiB of it, where it used to collect once.
#[test]
fn deep_vm_captures_collect_by_bytes() {
    let workload = "(define (at-depth d thunk) (if (= d 0) (thunk) (+ 1 (at-depth (- d 1) thunk))))
(at-depth 1000
  (lambda ()
    (let loop ((i 0))
      (when (< i 1000) (call/cc (lambda (k) k)) (loop (+ i 1))))
    0))";
    let r = run(&[], workload);
    // About 150 KB a capture: 1,000 frames and their registers.
    assert!(r.allocated > 1000 * 100_000, "{r:?}");
    assert!(r.collections >= r.allocated / FLOOR / 2, "{r:?}");
    assert!(r.reclaimed > r.allocated * 9 / 10, "{r:?}");
    assert!(r.committed < 4 * FLOOR, "{r:?}");
}

/// Captures a program keeps are live bytes, which raise the interval: 600
/// kept captures, about 90 MB, collect three times, where a trigger that
/// left them out of L would collect at every 8 MiB of them, eleven times.
#[test]
fn kept_vm_captures_raise_the_interval() {
    let workload = "(define kept '())
(define (at-depth d thunk) (if (= d 0) (thunk) (+ 1 (at-depth (- d 1) thunk))))
(at-depth 1000
  (lambda ()
    (let loop ((i 0))
      (when (< i 600) (set! kept (cons (call/cc (lambda (k) k)) kept)) (loop (+ i 1))))
    0))";
    let r = run(&[], workload);
    assert!(r.allocated > 600 * 100_000, "{r:?}");
    assert!(r.collections >= 1, "{r:?}");
    // L counted what the last collection kept: most of what was captured
    // before it.
    assert!(r.live > r.allocated / 2, "{r:?}");
    assert!(r.collections * 2 < r.allocated / FLOOR, "{r:?}");
}

/// #637: every tree-walker closure keeps the frame it captures alive until a
/// collection finds it dead (its drain drops the frame since #990), and is
/// charged for it — since #991 the frame's `frame_bytes`, measured at its
/// first capture: each `(make-adder i)` closes over a fresh frame binding
/// one parameter under its scopes, 572 bytes on a 64-bit target, which
/// #637's estimate charged every closure until then — so a loop of garbage
/// closures collects about every 8 MiB of what they hold, and the
/// settlement at each collection reclaims the dead closures' frames.
/// Charged their 72-byte slot alone, 100,000 of them allocated about 7 MB
/// and did not collect. The bound below is 500 bytes a closure, under the
/// 644 bytes each is charged (129.4 MB for the 200,000, debug,
/// 2026-12-02).
/// The tree-walker only: a VM closure is a `VmClosure`, charged its free
/// variables, and keeps no frame alive.
///
/// 200,000 closures since #990, where there were 100,000: the garbage made
/// after the last collection is never reclaimed in the reading, up to one
/// interval of 8 MiB, so the reclaimed share depends on where the last
/// collection falls unless the loop runs well over ten intervals. At 732
/// bytes a closure 100,000 cleared 90%; at #990's 644 (the 88-byte
/// `Rc<Procedure>` box gone, its slab entry charged as the slab's growth,
/// once) they made 7 collections and left 6.8 MB after the last, 89.6%
/// reclaimed (debug, 2026-12-02). At 200,000 the share is at least 93%
/// wherever the last collection falls: 15 collections, 96.9%.
#[test]
fn garbage_tree_walker_closures_collect_by_what_they_capture() {
    const CLOSURES: u64 = 200_000;
    let workload = "(define (make-adder n) (lambda (x) (+ x n)))
(let loop ((i 0) (sum 0))
  (if (< i 200000) (loop (+ i 1) (+ sum ((make-adder i) 1))) sum))";
    let r = run(&["--tree-walker"], workload);
    assert!(r.allocated > CLOSURES * 500, "{r:?}");
    assert!(r.collections >= CLOSURES * 500 / FLOOR, "{r:?}");
    assert!(r.reclaimed > r.allocated * 9 / 10, "{r:?}");
    assert!(r.committed < 4 * FLOOR, "{r:?}");
}

/// #656: a tree-walker capture holds the chain of continuation levels below
/// it, Rust memory the heap did not count, and is charged each level it is
/// the first to capture in an epoch: since #991 the level's frames at
/// `frame_bytes` and its two continuation entries, `LEVEL_LINK_BYTES` (208
/// bytes on a 64-bit target), in `patina-core`, where #656 charged an
/// estimate of 980. `deep`'s levels are a call's frame and a frame of
/// temporaries each, about 982 bytes a level measured (196.4 MB for the
/// 200 captures, 22 collections, debug, 2026-12-02). So captures made and
/// dropped at the bottom of a 1,000-deep recursion collect about every
/// 8 MiB of what they hold. Charged its slot alone, each cost the trigger
/// under 1,000 bytes for about a megabyte, and 200 of them never collected.
/// The bound below is 900 bytes a level, under the measurement.
/// The tree-walker only: a VM capture is charged what it copies (#606).
#[test]
fn garbage_tree_walker_captures_collect_by_the_levels_they_hold() {
    const CAPTURES: u64 = 200;
    const DEPTH: u64 = 1000;
    let workload = "(define (deep n)
  (if (= n 0) (call/cc (lambda (k) 1)) (+ 1 (deep (- n 1)))))
(let loop ((i 0))
  (when (< i 200) (deep 1000) (loop (+ i 1))))";
    let r = run(&["--tree-walker"], workload);
    assert!(r.allocated > CAPTURES * DEPTH * 900, "{r:?}");
    assert!(r.collections >= r.allocated / FLOOR / 2, "{r:?}");
    assert!(r.reclaimed > r.allocated * 9 / 10, "{r:?}");
    assert!(r.committed < 4 * FLOOR, "{r:?}");
}

/// Captures a program keeps are live bytes on the tree-walker too (#656),
/// as `kept_vm_captures_raise_the_interval` holds for the VM: 100 kept
/// captures, each at the bottom of its own 1,000-deep recursion and so
/// about 98 MB in all, collect three times, where a trigger that left them
/// out of L would collect at every 8 MiB of them, eleven times.
#[test]
fn kept_tree_walker_captures_raise_the_interval() {
    const CAPTURES: u64 = 100;
    const DEPTH: u64 = 1000;
    let workload = "(define kept '())
(define (deep n)
  (if (= n 0)
      (call/cc (lambda (k) (set! kept (cons k kept)) 1))
      (+ 1 (deep (- n 1)))))
(let loop ((i 0))
  (when (< i 100) (deep 1000) (loop (+ i 1))))";
    let r = run(&["--tree-walker"], workload);
    assert!(r.allocated > CAPTURES * DEPTH * 900, "{r:?}");
    assert!(r.collections >= 1, "{r:?}");
    // L counted what the last collection kept: most of what was captured
    // before it.
    assert!(r.live > r.allocated / 2, "{r:?}");
    assert!(r.collections * 2 < r.allocated / FLOOR, "{r:?}");
}

/// Captures that share a tail are charged for it once (#656): 20,000 made
/// in a loop at the bottom of one 1,000-deep recursion, `samedepth1000`'s
/// shape. The first is charged the thousand levels and each later one its
/// own allocation and the level its iteration made: since #991 that
/// level's links, `LEVEL_LINK_BYTES`, its frame charged already by the
/// `(lambda (k) k)` closure over it. The loop allocates about 1,225 bytes a
/// capture (24.5 MB, 2 collections, debug, 2026-12-03), where it allocated
/// about 2,160 under #656's 980-byte estimate a level. The lower bound,
/// 1,130 bytes, sits between that and what the loop allocates when the
/// level is not charged: about 1,033 bytes a capture with its links left
/// out, and 994 with `charge_levels` charging nothing (scratch builds, the
/// same day). Charged the whole chain each, it would allocate hundreds of
/// kilobytes a capture, gigabytes in all, and collect hundreds of times.
/// That a collection's marking re-stamps the tail, so that captures after it
/// do not charge it again, is `patina-core`'s to show (`level_tests` and the
/// collector's frame account tests): charged again at each of the two
/// collections it would add about 80 bytes a capture, inside both bounds.
#[test]
fn tree_walker_captures_over_one_tail_are_charged_for_it_once() {
    const CAPTURES: u64 = 20_000;
    let workload = "(define (at-depth d thunk) (if (= d 0) (thunk) (+ 1 (at-depth (- d 1) thunk))))
(at-depth 1000
  (lambda ()
    (let loop ((i 0))
      (when (< i 20000) (call/cc (lambda (k) k)) (loop (+ i 1))))
    0))";
    let r = run(&["--tree-walker"], workload);
    // Each capture is charged its own allocation and a level, and the first
    // the tail as well; none is charged the whole tail.
    assert!(r.allocated > CAPTURES * 1_130, "{r:?}");
    assert!(r.allocated < CAPTURES * 8_000, "{r:?}");
    assert!(r.collections < 10, "{r:?}");
}

/// Each trigger beside its count (#663), right after a collection, in each
/// GC mode. The default counts bytes and collects again after max(8 MiB,
/// 2 × `live-bytes`): the floor with a small heap, twice L with a kept
/// vector of 2 M elements. `PATINA_GC_STRESS=N` counts allocations, and
/// `PATINA_GC=0` neither; a trigger the mode does not use reads `#f`. Every
/// collection is a major.
#[test]
fn each_trigger_shows_beside_its_count() {
    const KEYS: &str = "(write (map (lambda (key) (cdr (assq key (gc-stats))))
            '(live-bytes bytes-since-gc bytes-trigger allocs-since-gc allocs-trigger
              collections minors majors)))
(newline)
";
    let modes: [(&str, &[(&str, &str)]); 3] = [
        ("default", &[]),
        ("stress", &[("PATINA_GC_STRESS", "4096")]),
        ("off", &[("PATINA_GC", "0")]),
    ];
    for backend in BOTH_BACKENDS {
        for (mode, envs) in modes {
            for kept in ["", "(define kept (make-vector 2000000 0))"] {
                let dir = TempDir::new().unwrap();
                let program = format!(
                    "(import (scheme base) (scheme write) (patina debug))\n{kept}\n(gc)\n{KEYS}"
                );
                std::fs::write(dir.path().join("program.scm"), &program).unwrap();
                let mut args = backend.to_vec();
                args.push("program.scm");
                let output = patina_command(dir.path(), &args, &[])
                    .env_remove("PATINA_GC")
                    .env_remove("PATINA_GC_STRESS")
                    .env_remove("PATINA_GC_ZEAL")
                    .envs(envs.iter().copied())
                    .output()
                    .expect("spawn patina");
                let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
                assert!(output.status.success(), "{backend:?} {mode}: {stdout}");
                let values: Vec<&str> = stdout
                    .trim()
                    .trim_matches(|c| c == '(' || c == ')')
                    .split_whitespace()
                    .collect();
                let count = |i: usize| -> u64 {
                    values[i]
                        .parse()
                        .unwrap_or_else(|_| panic!("{backend:?} {mode}: {stdout}"))
                };
                let (live, since, bytes_trigger, allocs, allocs_trigger) =
                    (count(0), count(1), values[2], count(3), values[4]);
                let (collections, minors, majors) = (count(5), count(6), count(7));
                let context = format!("{backend:?} {mode} {kept:?}: {stdout}");
                match mode {
                    "default" => {
                        assert_eq!(bytes_trigger, FLOOR.max(2 * live).to_string(), "{context}");
                        assert!(since < FLOOR.max(2 * live), "{context}");
                        assert_eq!(allocs_trigger, "#f", "{context}");
                    }
                    "stress" => {
                        assert_eq!((bytes_trigger, allocs_trigger), ("#f", "4096"), "{context}");
                        assert!(allocs < 4096, "{context}");
                    }
                    _ => assert_eq!((bytes_trigger, allocs_trigger), ("#f", "#f"), "{context}"),
                }
                if !kept.is_empty() {
                    assert!(2 * live > FLOOR, "{context}: the kept vector should lift L");
                }
                assert_eq!((minors, majors), (0, collections), "{context}");
            }
        }
    }
}
