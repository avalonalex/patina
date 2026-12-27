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
//! #637 and #656), and a frame that grows after its charge is charged the
//! growth at the define (4f.6b), so that a loop of closures or captures
//! collects as often as the memory they keep alive calls for.
//! These run the shapes of #606, #637 and #656, and ruling 6's acceptance
//! tests on #782, through the CLI with no GC variable set, on the backends
//! they concern, and read what the heap reports in `gc-stats`, the frame
//! account's own figure, `host-frame-bytes`, among it.
//!
//! The frame figures the docs below derive from, 64-bit, `patina-core`'s
//! pins: a frame with inline slots, 200 B (`RC_COUNTS + size_of::<Environment>()`);
//! a call's frame binding one to three parameters under their scopes, 572 B,
//! its scoped table at capacity 3; a level's two continuation entries,
//! `LEVEL_LINK_BYTES`, 208 B; a closure's slot, 72 B; so a non-tail level
//! with a `let`'s frame of temporaries, 572 + 200 + 208 = 980 B
//! (`a_non_tail_level_is_980_bytes`). A `let` is an immediately applied
//! lambda: a closure over the current frame, which charges that frame, at
//! 572 B, the first time in an epoch.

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
(define keys '(collections bytes-allocated bytes-reclaimed live-bytes committed-bytes
               host-frame-bytes))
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
    /// `host-frame-bytes`' growth across the workload (#991).
    frames: u64,
    /// `host-frame-bytes` after it.
    frames_after: u64,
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
    let [c0, a0, r0, l0, m0, f0, c1, a1, r1, l1, m1, f1] = counts[..] else {
        panic!("{backend:?}: want twelve counts, got {stdout:?}")
    };
    Report {
        collections: c1 - c0,
        allocated: a1 - a0,
        reclaimed: r1 - r0,
        live: l1.saturating_sub(l0),
        committed: m1.saturating_sub(m0),
        frames: f1.saturating_sub(f0),
        frames_after: f1,
    }
}

/// Run `body` on `backend` as [`run`] does, with `(frames)` defined to read
/// `host-frame-bytes`, and answer every integer it printed, one a line: for
/// a test that reads the figure partway through.
fn run_lines(backend: &[&str], body: &str) -> Vec<i64> {
    let dir = TempDir::new().unwrap();
    let program = format!(
        "(import (scheme base) (scheme write) (patina debug))
(define (frames) (cdr (assq 'host-frame-bytes (gc-stats))))
{body}
"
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
    stdout
        .lines()
        .map(|line| {
            line.trim()
                .parse()
                .unwrap_or_else(|_| panic!("not an integer in {stdout:?}"))
        })
        .collect()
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
/// 130 MB and collects about every 8 MiB of it, where it used to collect once.
#[test]
fn deep_vm_captures_collect_by_bytes() {
    let workload = "(define (at-depth d thunk) (if (= d 0) (thunk) (+ 1 (at-depth (- d 1) thunk))))
(at-depth 1000
  (lambda ()
    (let loop ((i 0))
      (when (< i 1000) (call/cc (lambda (k) k)) (loop (+ i 1))))
    0))";
    let r = run(&[], workload);
    // About 130 KB a capture: 1,000 frames and their registers.
    assert!(r.allocated > 1000 * 100_000, "{r:?}");
    assert!(r.collections >= r.allocated / FLOOR / 2, "{r:?}");
    assert!(r.reclaimed > r.allocated * 9 / 10, "{r:?}");
    assert!(r.committed < 4 * FLOOR, "{r:?}");
}

/// Captures a program keeps are live bytes, which raise the interval: 900
/// kept captures, about 115 MB, collect three times, where a trigger that
/// left them out of L would collect at every 8 MiB of them, fourteen times.
#[test]
fn kept_vm_captures_raise_the_interval() {
    let workload = "(define kept '())
(define (at-depth d thunk) (if (= d 0) (thunk) (+ 1 (at-depth (- d 1) thunk))))
(at-depth 1000
  (lambda ()
    (let loop ((i 0))
      (when (< i 900) (set! kept (cons (call/cc (lambda (k) k)) kept)) (loop (+ i 1))))
    0))";
    let r = run(&[], workload);
    assert!(r.allocated > 900 * 100_000, "{r:?}");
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
/// settlement at each collection lets the dead closures' frames go.
/// Charged their 72-byte slot alone, 100,000 of them allocated about 7 MB
/// and did not collect. The bound below is 500 bytes a closure, under the
/// 644 bytes each is charged (129.4 MB for the 200,000, debug,
/// 2026-12-02).
/// The tree-walker only: a VM closure is charged its bytes in the blocks,
/// its descriptor's word and its free variables, and keeps no frame alive.
///
/// 200,000 closures since #990, where there were 100,000: the garbage made
/// after the last collection is never let go in the reading, up to one
/// interval of 8 MiB, so the share depends on where the last
/// collection falls unless the loop runs well over ten intervals.
///
/// What was let go is in two totals since 5c.11 (#1055): the closures' own
/// 16 bytes in `bytes-reclaimed`, and their frames, external bytes, which no
/// total counts as they leave, so they show as what was charged and is not
/// held: `host-frame-bytes` after the loop is one interval's at most.
#[test]
fn garbage_tree_walker_closures_collect_by_what_they_capture() {
    const CLOSURES: u64 = 200_000;
    let workload = "(define (make-adder n) (lambda (x) (+ x n)))
(let loop ((i 0) (sum 0))
  (if (< i 200000) (loop (+ i 1) (+ sum ((make-adder i) 1))) sum))";
    let r = run(&["--tree-walker"], workload);
    assert!(r.allocated > CLOSURES * 500, "{r:?}");
    assert!(r.collections >= CLOSURES * 500 / FLOOR, "{r:?}");
    assert!(r.reclaimed > CLOSURES * 16 * 9 / 10, "{r:?}");
    assert!(r.frames < r.allocated / 10, "{r:?}");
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
    // The levels are external bytes, let go by the collections (5c.11,
    // #1055): what is held after the loop is one interval's at most.
    assert!(r.reclaimed > 0, "{r:?}");
    assert!(r.frames < r.allocated / 10, "{r:?}");
    assert!(r.committed < 4 * FLOOR, "{r:?}");
}

/// Captures a program keeps are live bytes on the tree-walker too (#656),
/// as `kept_vm_captures_raise_the_interval` holds for the VM: 100 kept
/// captures, each at the bottom of its own 1,000-deep recursion and so
/// about 98 MB in all, collect twice (three times until 5e.4's boost, #1057,
/// put the third past the end), where a trigger that left them out of L
/// would collect at every 8 MiB of them, eleven times.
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
    assert!(r.collections >= 2, "{r:?}");
    // L counted the captures: the first collection, at the floor, found
    // them all live, and so did the second, after twice that.
    assert!(r.live > 3 * FLOOR, "{r:?}");
    assert!(r.collections * 2 < r.allocated / FLOOR, "{r:?}");
}

/// Captures that share a tail are charged for it once (#656): 20,000 made
/// in a loop at the bottom of one 1,000-deep recursion, `samedepth1000`'s
/// shape. The first is charged the thousand levels and each later one its
/// own allocation and the level its iteration made: since #991 that
/// level's links, `LEVEL_LINK_BYTES`, its frame charged already by the
/// `(lambda (k) k)` closure over it. The loop allocates about 1,120 bytes a
/// capture (22.4 MB, 2 collections, debug, 2026-12-22), 105 fewer than
/// before the capture and the closure became 16 B handles in the blocks
/// (5c.5, #1055), where it allocated about 2,160 under #656's 980-byte
/// estimate a level. The lower bound, 1,020 bytes, sits between that and
/// what the loop allocates when the level's links are left out, about 200
/// bytes a capture less, which fails it. Charged the whole chain each, it would allocate hundreds of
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
    assert!(r.allocated > CAPTURES * 1_020, "{r:?}");
    assert!(r.allocated < CAPTURES * 8_000, "{r:?}");
    assert!(r.collections < 10, "{r:?}");
}

/// `(fib 25)`, about 243,000 calls, makes no collection and charges no
/// frame, on either backend (ruling 6 on #782, its row of `PRD/GC_PRD.md`'s
/// stage 4f): `fib` is a closure over the global namespace, and no closure
/// or capture is made under a call, so no frame is charged, and
/// `host-frame-bytes` reads 0 before and after (0 on the VM unless a host
/// builds a specifier over a raw frame, #1003, or a macro is defined over
/// one, #1026, neither of which this program does).
/// Measured 0 collections and 0 frame bytes on both, allocating about 9 KB
/// (debug, 2026-12-03).
///
/// It replaces #995's `fib_25_drives_no_collection` (4f.1, collections 0
/// on both backends), whose assertion it includes.
#[test]
fn fib_25_drives_no_collection_and_charges_no_frame() {
    let workload = "(define (fib n) (if (< n 2) n (+ (fib (- n 1)) (fib (- n 2)))))
(fib 25)";
    for backend in BOTH_BACKENDS {
        let r = run(backend, workload);
        assert_eq!(r.collections, 0, "{backend:?}: {r:?}");
        assert_eq!(r.frames, 0, "{backend:?}: {r:?}");
        assert_eq!(r.frames_after, 0, "{backend:?}: {r:?}");
    }
}

/// A deep recursion with no `let` charges no frame (ruling 6): 100,000
/// levels, each a call's frame and a frame of temporaries, and no payload
/// captures any of them, so nothing is charged and nothing collects. The
/// CPS trampoline runs it on the CLI's main thread. Measured 0 collections,
/// 0 frame bytes, about 9 KB allocated (debug, 2026-12-03).
#[test]
fn a_let_free_deep_recursion_charges_no_frame() {
    let workload = "(define (down d) (if (= d 0) 0 (+ 1 (down (- d 1)))))
(down 100000)";
    let r = run(&["--tree-walker"], workload);
    assert_eq!(r.collections, 0, "{r:?}");
    assert_eq!(r.frames, 0, "{r:?}");
    assert!(r.allocated < 1 << 20, "{r:?}");
}

/// A capture at the bottom of a 1,000-deep recursion with a `let` per level
/// is charged every level (ruling 6). Without the capture (B) each level's
/// `let` closure charges `down`'s frame, 572 B, so 572,000 B; with it (A) the
/// capture also charges each level's `let` frame (572 B), its frame of
/// temporaries (200 B) and its links (208 B), 980 B a level, and the
/// bottom's `call/cc` lambda frame and level, about 1 KB. Measured: B
/// 572,000 B, A 1,552,572 B, A − B = 980,572 B, no collection either (debug,
/// 2026-12-03). A capture charged only the top level, or every second one,
/// falls under the lower bound. The workload, about 1.55 MB, is under the
/// 8 MiB floor, so `host-frame-bytes` is everything charged.
///
/// Then A with the capture kept through `k`: after a collection the whole
/// chain is in the account, its `down` frames counted as parents, 1,552,000
/// B measured, and counted once: a marking that counted a frame or a level
/// twice would read near twice that, over the upper bound of 1,600 B a
/// level; once `k` is dropped, a collection takes all of it out (0
/// measured).
#[test]
fn a_capture_under_a_let_per_level_is_charged_every_level() {
    let a = "(define k #f)
(define (down d)
  (if (= d 0) (call/cc (lambda (c) (set! k c) 0)) (let ((x d)) (+ 1 (down (- x 1))))))
(down 1000)";
    let b = "(define k #f)
(define (down d) (if (= d 0) 0 (let ((x d)) (+ 1 (down (- x 1))))))
(down 1000)";
    let (ra, rb) = (run(&["--tree-walker"], a), run(&["--tree-walker"], b));
    assert_eq!(ra.collections, 0, "{ra:?}");
    assert_eq!(rb.collections, 0, "{rb:?}");
    let capture = ra.frames - rb.frames;
    assert!(capture >= 1000 * 950, "{ra:?} {rb:?}");
    assert!(capture <= 1000 * 1_020, "{ra:?} {rb:?}");

    let kept = format!(
        "{a}
(gc) (write (frames)) (newline)
(write (cdr (assq 'committed-bytes (gc-stats)))) (newline)
(set! k #f) (gc) (write (frames)) (newline)"
    );
    let lines = run_lines(&["--tree-walker"], &kept);
    let [held, _committed, dropped] = lines[..] else {
        panic!("want three figures, got {lines:?}")
    };
    assert!(held >= 1000 * 1_500, "{lines:?}");
    assert!(held <= 1000 * 1_600, "counted once: {lines:?}");
    assert!(dropped < 10_000, "{lines:?}");
}

/// 2,000 captures at the bottom of a 100,000-deep recursion collect a
/// handful of times, with and without a `let` per level (ruling 6), where
/// the old per-capture shape would charge each the whole tail, about
/// 200 GB in all. The threshold is max(8 MiB, 2L).
///
/// Without a `let`, the descent charges nothing; the first capture charges
/// the tail, 100,000 × 980 B, 98 MB, which posts one collection; the marking
/// counts the tail into L, so the next needs about 196 MB more; the other
/// captures charge their own allocation and a level or two each, about
/// 2.6 MB in all. Measured: 1 collection, 100.5 MB (debug, 2026-12-03).
///
/// With a `let`, the descent charges 572 + 72 B a level, 64 MB in all, and
/// L, with the next threshold, grows geometrically, collecting at about 8,
/// 23 and 64 MB; the first capture then charges each level's `let` frame,
/// temporaries and links, 98 MB. Measured: 3 collections, 166.8 MB (debug,
/// 2026-12-03), about 0.6 s each variant.
///
/// The bounds: at least one collection and at most six; the tail charged
/// (over 900 B a level), and charged once, not 2,000 times, nor a second
/// time after the collection — which would read about 199 MB without a
/// `let` and 265 MB with one. Each variant's upper bound is its derivation
/// with room: without a `let` 1,300 B a level and 2,000 B a capture, 134
/// MB; with one, the descent's 644 B and the tail's 980 B a level, 10% over,
/// and 2,000 B a capture, 183 MB. On the CPS trampoline, so no thread of its
/// own.
#[test]
fn captures_under_a_100000_deep_recursion_collect_a_handful_of_times() {
    const DEPTH: u64 = 100_000;
    const CAPTURES: u64 = 2_000;
    let captures = "(at-depth 100000
  (lambda ()
    (let loop ((i 0)) (when (< i 2000) (call/cc (lambda (c) c)) (loop (+ i 1))))
    0))";
    for (at_depth, upper) in [
        (
            "(define (at-depth d thunk) (if (= d 0) (thunk) (+ 1 (at-depth (- d 1) thunk))))",
            DEPTH * 1_300 + CAPTURES * 2_000,
        ),
        (
            "(define (at-depth d thunk)
  (if (= d 0) (thunk) (let ((x d)) (+ 1 (at-depth (- x 1) thunk)))))",
            DEPTH * (644 + 980) * 11 / 10 + CAPTURES * 2_000,
        ),
    ] {
        let r = run(&["--tree-walker"], &format!("{at_depth}\n{captures}"));
        assert!(r.collections >= 1, "{at_depth}: {r:?}");
        assert!(r.collections <= 6, "{at_depth}: {r:?}");
        assert!(r.allocated > DEPTH * 900, "{at_depth}: {r:?}");
        assert!(r.allocated < upper, "{at_depth}: {r:?}");
    }
}

/// A second capture's tail stays in L after the first dies (ruling 6 (iv);
/// `patina-core`'s `a_second_captures_tail_stays_in_l_after_the_first_dies`
/// in Scheme): two captures at the bottom of one 1,000-deep recursion share
/// its tail. With both kept, a collection holds the tail, at 980 B a level
/// (`at-depth`'s frame binds two parameters, at capacity 3 and 572 B);
/// with the first dropped, only its own bottom level leaves; with both
/// dropped, all of it. Measured 980,816, 980,608 and 0 B (debug,
/// 2026-12-03). The upper bound, 1,000 B a level, fails a marking that
/// counts a frame or a level twice.
#[test]
fn a_second_captures_tail_stays_in_l_after_the_first_dies() {
    let body = "(define (at-depth d thunk) (if (= d 0) (thunk) (+ 1 (at-depth (- d 1) thunk))))
(define k1 #f)
(define k2 #f)
(at-depth 1000
  (lambda () (call/cc (lambda (k) (set! k1 k))) (call/cc (lambda (k) (set! k2 k))) 0))
(gc) (write (frames)) (newline)
(set! k1 #f) (gc) (write (frames)) (newline)
(set! k2 #f) (gc) (write (frames)) (newline)";
    let lines = run_lines(&["--tree-walker"], body);
    let [both, second, none] = lines[..] else {
        panic!("want three figures, got {lines:?}")
    };
    assert!(both >= 1000 * 950, "{lines:?}");
    assert!(both <= 1000 * 1_000, "counted once: {lines:?}");
    assert!(second >= 1000 * 950, "{lines:?}");
    assert!(second <= both, "{lines:?}");
    assert!(second >= both - 5_000, "{lines:?}");
    assert!(none < 10_000, "{lines:?}");
}

/// A define into a frame a closure has captured is charged as it grows the
/// frame (#991, 4f.6b): `f`'s body closes over its frame, still empty, with
/// its first definition's lambda, charging the frame at 200 B, and binding
/// `a` makes the frame's scoped table, 372 B more, so 572 B at the first
/// reading, taken in `x`'s initializer. Five bindings land before the
/// second, in `y`'s: `x` and `b` fill the table's capacity of 3, and `c`,
/// the fourth binding, takes it to capacity 7, 356 B more (8 buckets
/// against 4, at 89 B a bucket: `patina-core`'s `hash_table_bytes`), so 928
/// B; `d` and `e` fit. Each is charged at the define, not booked at the
/// next collection: with the charge dropped the figures read 200, 200 and
/// 928. Once the frame is held by `keep` across a collection, the account
/// holds it at what it holds, the figure after the defines. Measured 572,
/// 928 and 928 B (debug and release, 2026-12-03), pinned on 64-bit, where
/// the figures are `patina-core`'s pins.
#[test]
fn a_define_into_a_captured_frame_is_charged_as_it_grows() {
    let body = "(define keep #f)
(define (f)
  (define a (lambda () b))
  (define x (begin (set! keep a) (write (frames)) (newline) 0))
  (define b 1)
  (define c 2)
  (define d 3)
  (define e 4)
  (define y (begin (write (frames)) (newline) 0))
  (a))
(f)
(gc) (write (frames)) (newline)";
    let lines = run_lines(&["--tree-walker"], body);
    let [captured, grown, held] = lines[..] else {
        panic!("want three figures, got {lines:?}")
    };
    assert!(captured > 0, "{lines:?}");
    assert!(
        grown > captured,
        "the growth charged at the define: {lines:?}"
    );
    #[cfg(target_pointer_width = "64")]
    assert_eq!(
        (captured, grown - captured),
        (572, 356),
        "the growth charged exactly: {lines:?}"
    );
    assert_eq!(held, grown, "held at what it holds: {lines:?}");
}

/// #637's remainder: a loop of closures over wide frames is bounded. Each
/// call's frame binds ten parameters under their scopes, its table grown
/// past capacity 3 and 7 to 14, 16 buckets, so 200 + 16 × 89 + 16 = 1,640 B
/// (`patina-core`'s `frame_bytes_of_a_ten_parameter_frame`), and each
/// closure is charged it, where #637's estimate charged 572; a closure costs
/// 16 B more since 5c.5, 72 before. Measured: 165.9 MB over the 100,000
/// calls, about 1,660 B a call, 19 collections, and 6.5 MB of frames held
/// after, less than one interval's (debug, 2026-12-23). The frames let go are
/// external bytes since 5c.11 (#1055), so `bytes-reclaimed` is the closures'
/// own 16 B each.
#[test]
fn a_wide_frame_closure_churn_is_bounded() {
    const CALLS: u64 = 100_000;
    let workload = "(define (wide a b c d e f g h i j) (lambda () (+ a j)))
(let loop ((i 0)) (when (< i 100000) (wide i 1 2 3 4 5 6 7 8 9) (loop (+ i 1))))";
    let r = run(&["--tree-walker"], workload);
    assert!(r.allocated > CALLS * 1_500, "{r:?}");
    assert!(r.collections >= r.allocated / FLOOR / 2, "{r:?}");
    assert!(r.reclaimed > CALLS * 16 * 9 / 10, "{r:?}");
    assert!(r.committed < 4 * FLOOR, "{r:?}");
    assert!(r.frames_after < FLOOR, "{r:?}");
}

/// #637's remainder: a frame ten closures share is charged once. Of two
/// loops of 20,000 calls, `ten` makes ten closures over each call's frame
/// and `one` one: each call charges its frame once, 572 B, and the nine
/// extra closures add a handle each, 16 B since 5c.5 (#1055), and a pair
/// each, so the difference lies between 9 × 16 B and 9 × 300 B a call; a frame charged per closure
/// would add 9 × 572 B a call more, above the upper bound. And the frame is
/// charged, not only charged no more than once: `one` allocates over
/// 572 + 16 B a call, which a closure charged its handle alone falls under.
/// Measured: 517 B a call apart, `one` 638 B a call (debug, 2026-12-22),
/// from 870 and 688 while a closure was a 72 B slot.
#[test]
fn a_frame_ten_closures_share_is_charged_once() {
    const CALLS: u64 = 20_000;
    let closures = |n: usize| vec!["(lambda () x)"; n].join(" ");
    let ten = format!(
        "(define (ten x) (list {}))
(let loop ((i 0)) (when (< i 20000) (ten i) (loop (+ i 1))))",
        closures(10)
    );
    let one = "(define (one x) (list (lambda () x)))
(let loop ((i 0)) (when (< i 20000) (one i) (loop (+ i 1))))";
    let (r10, r1) = (run(&["--tree-walker"], &ten), run(&["--tree-walker"], one));
    assert!(r1.allocated > CALLS * (572 + 16), "{r1:?}");
    let apart = r10.allocated - r1.allocated;
    assert!(apart > CALLS * 9 * 16, "{r10:?} {r1:?}");
    assert!(apart < CALLS * 9 * 300, "{r10:?} {r1:?}");
}

/// The byte trigger beside its count (#663), right after a collection, in each
/// GC mode. The default counts bytes and collects again after max(8 MiB,
/// 2 × `live-bytes`, less the compiled code in it): the floor with a small
/// heap, twice that with a kept vector of 2 M elements. `PATINA_GC_STRESS=N` counts polls instead,
/// and `PATINA_GC=0` neither, so there it reads `#f`. Every collection is a
/// major.
#[test]
fn each_trigger_shows_beside_its_count() {
    const KEYS: &str = "(write (map (lambda (key) (cdr (assq key (gc-stats))))
            '(live-bytes bytes-since-gc bytes-trigger collections minors majors
              code-bytes)))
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
                // Code compiled since the collection is no part of its L, and
                // the form that reads this is all there is.
                const FORM: u64 = 16 << 10;
                let (live, since, bytes_trigger) = (count(0), count(1), values[2]);
                let code = count(6);
                let (collections, minors, majors) = (count(3), count(4), count(5));
                let context = format!("{backend:?} {mode} {kept:?}: {stdout}");
                match mode {
                    "default" => {
                        assert!(code > 0, "{context}: the libraries' code");
                        let paced = |code: u64| FLOOR.max(2 * (live - code));
                        let either = paced(code)..=paced(code.saturating_sub(FORM));
                        assert!(either.contains(&count(2)), "{context}");
                        assert!(since < count(2), "{context}");
                    }
                    _ => assert_eq!(bytes_trigger, "#f", "{context}"),
                }
                if !kept.is_empty() {
                    assert!(2 * live > FLOOR, "{context}: the kept vector should lift L");
                }
                assert_eq!((minors, majors), (0, collections), "{context}");
            }
        }
    }
}
