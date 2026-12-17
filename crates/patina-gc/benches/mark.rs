//! The mark microbenchmark (GC stage 5a.11, #1053): the constants of a
//! major's pause budget (`PRD/GC_PRD.md` §9.10), measured on `TestModel`
//! layouts by `MarkRegion`'s major.
//!
//! The budget is c + a·(frames in all rooted stacks) + b·(live MiB), with
//! c ≤ 1 ms, a ≤ 15 ms per million frames and b ≤ 0.35 ms per live MiB, and
//! no term in dead objects or committed heap. This measures:
//!
//! - **b**, for four shapes, the slope of the pause over the live MiB, at
//!   three sizes: pairs; and §9.10's records, closures and vectors, which
//!   the model, having no record or closure kind, builds as vectors of
//!   their sizes (a record of five fields, a closure of its code
//!   descriptor and two free variables);
//! - **a**, for frames of eight registers that a provider reports as slots,
//!   half of them values: the slope of the pause over the frames. It is
//!   the marker's share of a frame; core's walk of its own frames, under
//!   their maps, is not in it;
//! - **c**, the pause of a major with nothing live, and the fits'
//!   intercepts;
//! - the terms §9.10 rules out, at a fixed live list whose blocks it
//!   shares with a dead one of r pairs after each live pair, both marked
//!   by two majors before the dead one is dropped. The blocks were taken
//!   at major 0, so the catch-up sweep runs at the third major and every
//!   second one after (`Spaces::catch_up_sweep`): the six majors from the
//!   drop are, in order, a sweep that finds nothing yet to clear (the dead
//!   pairs still hold the last epoch), a major with no sweep, the sweep
//!   that frees the dead pairs' start bytes, no sweep, a sweep with
//!   nothing to free, no sweep. Each is timed as the best over the runs'
//!   heaps, and three readings come apart: the dead term, the freeing
//!   sweep's major over the later sweep's; the committed term, a sweep's
//!   major over the next major's, which the pause keeps until the
//!   post-pause work leaves it (#1057); and the live set's spread, the
//!   last major's ns per live pair as r grows, against its own r = 0 row.
//!
//! **Parity.** Nothing is allocated between the timed majors, so a block
//! the catch-up sweep last swept is swept again every second major
//! (`Spaces::catch_up_sweep`, which skips a block swept by the last
//! major): the majors alternate between a dearer and a cheaper pause.
//! Each figure is the best of its parity's majors, and the one reported is
//! the dearer parity's, since §9.10 bounds the largest pause; the cheaper
//! one is printed beside it.
//!
//! Run it in release, with the model:
//!
//! ```text
//! cargo bench -p patina-gc --features test-model --bench mark
//! cargo bench -p patina-gc --features test-model --bench mark -- --quick
//! ```
//!
//! `--quick` runs small sizes and one major of each parity, as a smoke
//! test; `--only NAME` runs one part (`c`, a shape's name, `frames` or
//! `dead`), as a profiler wants; `--runs N` sets the majors timed of each
//! parity, at least one. The timings are wall time around `major`, after
//! one warm-up, on one thread.

use std::cell::RefCell;
use std::hint::black_box;
use std::time::{Duration, Instant};

use patina_gc::layout::KindLayout;
use patina_gc::space::blocks::BLOCK;
use patina_gc::test_model::{CodeDesc, TestModel, Vector, init_headered, init_pair};
use std::ptr::NonNull;

use patina_gc::{
    Address, HeapSlot, MarkRegion, Mutator, MutatorSet, Reservation, RootPass, RootProvider,
    RootSet, Roots, SlotVisitor, WeakRegistry, Word, default_vm,
};

const MIB: usize = 1 << 20;
const PAIR: u64 = 0b0100;
const VECTOR: u64 = 0b0110;
const OTHER: u64 = 0b1111;

fn fixnum(n: u64) -> Word {
    Word::from_raw(n << 3)
}

/// The roots of a run: words, pinned, and frames of registers, reported a
/// frame at a time as slots.
struct Frames {
    roots: Vec<Word>,
    registers: RefCell<Vec<Word>>,
    per_frame: usize,
}

// SAFETY: it reports every word it holds, the roots pinned and the
// registers as slots of its own vector, which it keeps borrowed for the
// call; it keeps nothing of the visitor.
unsafe impl RootProvider<TestModel> for Frames {
    fn trace_roots(&self, _: RootPass, visitor: &mut dyn SlotVisitor<TestModel>) {
        for &word in &self.roots {
            visitor.pinned(word);
        }
        let mut registers = self.registers.borrow_mut();
        for frame in registers.chunks_mut(self.per_frame) {
            visitor.slots(HeapSlot::from_mut_slice(frame));
        }
    }

    fn ready(&self) -> bool {
        true
    }
}

/// A collector over a reservation of `MiB`s, with one carrier bound to it
/// and registered with the set its majors are lent (declared first, so it
/// goes first).
struct Heap {
    gc: MarkRegion<TestModel>,
    mutators: MutatorSet,
    /// A leaked box, freed by `drop`: held by a raw pointer, so moving
    /// the heap retags nothing and the set's pointer stays valid, as a
    /// `Box` field would not (`MutatorSet::register`).
    mutator: NonNull<Mutator>,
    weak: WeakRegistry<'static, TestModel>,
}

impl Drop for Heap {
    fn drop(&mut self) {
        self.mutators = MutatorSet::new();
        // SAFETY: the box `new` leaked, which the set no longer reaches.
        let mut mutator = unsafe { Box::from_raw(self.mutator.as_ptr()) };
        self.gc.unbind_mutator(&mut mutator);
    }
}

impl Heap {
    fn new(mib: usize) -> Self {
        let reservation = Reservation::new_in(default_vm(), mib * MIB, mib * MIB)
            .expect("the bench's reservation");
        let mut heap = Self {
            gc: MarkRegion::with_reservation(reservation).expect("a collector"),
            mutators: MutatorSet::new(),
            mutator: NonNull::from(Box::leak(Box::new(Mutator::new()))),
            weak: WeakRegistry::default(),
        };
        // SAFETY: the box just leaked, not registered yet.
        heap.gc.bind_mutator(unsafe { heap.mutator.as_mut() });
        // SAFETY: the leaked box stays at its address for the heap's life,
        // and the set is cleared before it is unbound and freed; nothing
        // takes `&mut` to it meanwhile.
        unsafe { heap.mutators.register(heap.mutator) };
        heap
    }

    /// The carrier, shared.
    fn mutator(&self) -> &Mutator {
        // SAFETY: the box `new` leaked, freed only by `drop`.
        unsafe { self.mutator.as_ref() }
    }

    fn pair(&self, car: Word, cdr: Word) -> Word {
        let p = self.gc.alloc(self.mutator(), 16);
        // SAFETY: 16 new bytes of the spaces' data, 16-aligned, unread.
        unsafe { init_pair(p, car, cdr) };
        Word::from_raw(p.addr().get() as u64 | PAIR)
    }

    /// A new object of `kind` with a tail of `len`, its words fixnum 0.
    fn headered(&self, kind: KindLayout, tag: u64, len: usize) -> Word {
        let bytes = kind.size_for(len).expect("a size");
        let p = self.gc.alloc(self.mutator(), bytes);
        // SAFETY: `bytes` new bytes of the spaces' data, 16-aligned, every
        // request a multiple of 16, unread.
        unsafe { init_headered(p, kind.id, len) };
        Word::from_raw(p.addr().get() as u64 | tag)
    }

    fn set(&self, object: Word, k: usize, value: Word) {
        let at = Address::new((object.raw() & !15) as usize + 8 * k);
        self.gc.spaces().regions().slot(at).store(value);
    }

    /// A major from `frames`: its wall time.
    fn major(&mut self, frames: &Frames) -> Duration {
        let lent: [&dyn RootProvider<TestModel>; 1] = [frames];
        let set = RootSet::default();
        let roots = Roots::new(&lent, &set);
        let start = Instant::now();
        black_box(
            self.gc
                .major(&mut self.mutators, &roots, &mut (), &mut self.weak),
        );
        start.elapsed()
    }

    /// The best of `runs` majors of each parity from `frames`, after one:
    /// the dearer parity's, then the cheaper's (the module comment's
    /// parity).
    fn best(&mut self, frames: &Frames, runs: usize) -> (Duration, Duration) {
        self.major(frames);
        let (mut even, mut odd) = (Duration::MAX, Duration::MAX);
        for _ in 0..runs {
            even = even.min(self.major(frames));
            odd = odd.min(self.major(frames));
        }
        (even.max(odd), even.min(odd))
    }

    fn committed_mib(&self) -> f64 {
        let blocks = self.gc.spaces().pool().committed_blocks() as f64;
        blocks * BLOCK as f64 / MIB as f64
    }
}

/// A live list of `live` pairs and a dead one of `ratio` pairs after each
/// live pair, in the same blocks.
fn mixed(heap: &Heap, live: usize, ratio: usize) -> (Word, Word) {
    let (mut kept, mut lost) = (fixnum(0), fixnum(0));
    for k in 0..live {
        kept = heap.pair(fixnum(k as u64), kept);
        for _ in 0..ratio {
            lost = heap.pair(fixnum(k as u64), lost);
        }
    }
    (kept, lost)
}

/// A shape of live data: its name, the bytes of one object (or of one unit
/// of several), and a builder of `n` units reachable from the word it
/// answers.
struct Shape {
    name: &'static str,
    unit_bytes: usize,
    objects_per_unit: usize,
    build: fn(&Heap, usize) -> Word,
}

/// A list of pairs, each car a fixnum.
fn pairs(heap: &Heap, n: usize) -> Word {
    (0..n).fold(fixnum(0), |list, k| heap.pair(fixnum(k as u64), list))
}

/// A chain of five-word records (48 bytes): the next record, three
/// fixnums, and a field naming one shared pair.
fn records(heap: &Heap, n: usize) -> Word {
    let shared = heap.pair(fixnum(1), fixnum(2));
    (0..n).fold(fixnum(0), |next, k| {
        let r = heap.headered(Vector::LAYOUT, VECTOR, 5);
        heap.set(r, 1, next);
        heap.set(r, 2, fixnum(k as u64));
        heap.set(r, 3, fixnum(3));
        heap.set(r, 4, shared);
        heap.set(r, 5, fixnum(5));
        r
    })
}

/// A chain of closures (32 bytes): a shared code descriptor and two free
/// variables, the next closure and a fixnum.
fn closures(heap: &Heap, n: usize) -> Word {
    let code = heap.headered(CodeDesc::LAYOUT, OTHER, 0);
    (0..n).fold(fixnum(0), |next, k| {
        let c = heap.headered(Vector::LAYOUT, VECTOR, 3);
        heap.set(c, 1, code);
        heap.set(c, 2, next);
        heap.set(c, 3, fixnum(k as u64));
        c
    })
}

/// A chain of 15-element vectors (128 bytes), the first element the next
/// vector, each other a pair of its own (16 bytes).
fn vectors(heap: &Heap, n: usize) -> Word {
    (0..n).fold(fixnum(0), |next, k| {
        let v = heap.headered(Vector::LAYOUT, VECTOR, 15);
        heap.set(v, 1, next);
        for e in 2..=15 {
            heap.set(v, e, heap.pair(fixnum(k as u64), fixnum(e as u64)));
        }
        v
    })
}

const SHAPES: [Shape; 4] = [
    Shape {
        name: "pairs",
        unit_bytes: 16,
        objects_per_unit: 1,
        build: pairs,
    },
    Shape {
        name: "records",
        unit_bytes: 48,
        objects_per_unit: 1,
        build: records,
    },
    Shape {
        name: "closures",
        unit_bytes: 32,
        objects_per_unit: 1,
        build: closures,
    },
    Shape {
        name: "vectors",
        unit_bytes: 128 + 14 * 16,
        objects_per_unit: 15,
        build: vectors,
    },
];

/// The least-squares line through `points`: its slope and intercept.
fn fit(points: &[(f64, f64)]) -> (f64, f64) {
    let n = points.len() as f64;
    let (sx, sy) = points
        .iter()
        .fold((0.0, 0.0), |(sx, sy), &(x, y)| (sx + x, sy + y));
    let (mx, my) = (sx / n, sy / n);
    let (sxy, sxx) = points.iter().fold((0.0, 0.0), |(sxy, sxx), &(x, y)| {
        (sxy + (x - mx) * (y - my), sxx + (x - mx) * (x - mx))
    });
    let slope = sxy / sxx;
    (slope, my - slope * mx)
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let quick = args.iter().any(|a| a == "--quick");
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let only = value("--only");
    let part = |name: &str| only.as_deref().is_none_or(|o| o == name);
    let runs: usize = value("--runs")
        .map(|n| n.parse().expect("--runs takes a count"))
        .unwrap_or(if quick { 1 } else { 5 });
    assert!(runs >= 1, "--runs takes a count of at least 1");
    let live_mib: &[usize] = if quick { &[1, 2] } else { &[8, 32, 128] };
    let frame_counts: &[usize] = if quick {
        &[1_000, 10_000]
    } else {
        &[100_000, 1_000_000, 4_000_000]
    };
    // Dead pairs after each live one, at the dead term's fixed live set.
    let ratios: &[usize] = if quick { &[0, 2] } else { &[0, 4, 16] };
    let none = || Frames {
        roots: Vec::new(),
        registers: RefCell::new(Vec::new()),
        per_frame: 8,
    };

    // c: nothing live, on a fresh heap.
    let mut empty = Duration::ZERO;
    if part("c") {
        let mut heap = Heap::new(64);
        empty = heap.best(&none(), runs * 4).0;
        println!(
            "c: a major with nothing live: {:.1} µs (budget 1 ms)",
            empty.as_secs_f64() * 1e6
        );
    }

    // b: each shape at each live size.
    println!();
    println!(
        "{:<9} {:>9} {:>10} {:>9} {:>9} {:>11}",
        "shape", "live MiB", "objects", "pause ms", "other ms", "ns/object"
    );
    let mut bs = Vec::new();
    for shape in SHAPES.iter().filter(|s| part(s.name)) {
        let mut points = Vec::new();
        for &mib in live_mib {
            let units = mib * MIB / shape.unit_bytes;
            let mut heap = Heap::new(mib * 3 + 16);
            let root = (shape.build)(&heap, units);
            let frames = Frames {
                roots: vec![root],
                ..none()
            };
            let (pause, other) = heap.best(&frames, runs);
            let marked = heap.gc.last_mark().marked_bytes as f64 / MIB as f64;
            let objects = units * shape.objects_per_unit;
            println!(
                "{:<9} {:>9.1} {:>10} {:>9.3} {:>9.3} {:>11.2}",
                shape.name,
                marked,
                objects,
                ms(pause),
                ms(other),
                pause.as_nanos() as f64 / objects as f64
            );
            points.push((marked, ms(pause)));
        }
        let (slope, intercept) = fit(&points);
        bs.push((shape.name, slope, intercept));
    }

    // a: frames of eight registers, half values, over a small live set.
    println!();
    let mut points = Vec::new();
    for &frames in frame_counts.iter().filter(|_| part("frames")) {
        let mut heap = Heap::new(64);
        let shared: Vec<Word> = (0..64).map(|k| heap.pair(fixnum(k), fixnum(0))).collect();
        let registers: Vec<Word> = (0..frames * 8)
            .map(|k| {
                if k % 2 == 0 {
                    shared[k / 2 % shared.len()]
                } else {
                    fixnum(k as u64)
                }
            })
            .collect();
        let roots = Frames {
            roots: Vec::new(),
            registers: RefCell::new(registers),
            per_frame: 8,
        };
        let (pause, other) = heap.best(&roots, runs);
        println!(
            "frames {:>9}: pause {:>8.3} ms (other {:>8.3}), {:>6.2} ns per frame",
            frames,
            ms(pause),
            ms(other),
            pause.as_nanos() as f64 / frames as f64
        );
        points.push((frames as f64 / 1e6, ms(pause)));
    }
    let (a, a_intercept) = fit(&points);

    // The terms §9.10 rules out, at a fixed live set: the six majors
    // after the drop (the module comment has the sequence), each the best
    // over `runs` heaps built alike.
    println!();
    let live_pairs = if quick { MIB / 16 } else { 8 * MIB / 16 };
    let mut dead_points = Vec::new();
    let mut committed_points = Vec::new();
    for &ratio in ratios.iter().filter(|_| part("dead")) {
        let dead_mib = (live_pairs * ratio * 16) as f64 / MIB as f64;
        let mut after = [Duration::MAX; 6];
        let mut committed = 0.0;
        for _ in 0..runs {
            let mut heap = Heap::new(live_pairs * 16 * (ratio + 1) * 2 / MIB + 16);
            let (kept, lost) = mixed(&heap, live_pairs, ratio);
            let both = Frames {
                roots: vec![kept, lost],
                ..none()
            };
            heap.major(&both);
            heap.major(&both);
            let frames = Frames {
                roots: vec![kept],
                ..none()
            };
            for t in &mut after {
                *t = (*t).min(heap.major(&frames));
            }
            committed = heap.committed_mib();
        }
        let [_, _, freeing, quiet, sweep, last] = after.map(ms);
        let dead = freeing - sweep;
        let sweeping = sweep - quiet.min(last);
        println!(
            "dead {:>6.1} MiB at {:>6.1} MiB committed: majors {}; dead {:>7.3} ms, sweep {:>7.3} ms, {:>6.2} ns per live pair",
            dead_mib,
            committed,
            after.map(|t| format!("{:.3}", ms(t))).join(" "),
            dead,
            sweeping,
            after[5].as_nanos() as f64 / live_pairs as f64
        );
        dead_points.push((dead_mib, dead));
        committed_points.push((committed, sweeping));
    }
    let (per_dead, _) = fit(&dead_points);
    let (per_committed, _) = fit(&committed_points);

    if only.is_some() {
        return;
    }
    println!();
    println!("Against PRD §9.10's major budget:");
    for (name, slope, intercept) in &bs {
        println!(
            "  b ({name:<8}) = {slope:.3} ms per live MiB (budget 0.35), intercept {intercept:.3} ms"
        );
    }
    println!(
        "  a = {a:.2} ms per million frames of 8 registers (budget 15), intercept {a_intercept:.3} ms"
    );
    println!(
        "  c = {:.1} µs with nothing live (budget 1 ms)",
        empty.as_secs_f64() * 1e6
    );
    println!(
        "  dead term = {per_dead:.4} ms per dead MiB; committed term (the catch-up sweep) = {per_committed:.4} ms per committed MiB (budget: none of either)"
    );
    println!("  spread: the ns per live pair above, against its r = 0 row");
}
