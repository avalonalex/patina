//! The ephemeron fixpoint by key against the round-based one it replaced
//! (5a.12b, #1053, #609).
//!
//! Each shape is built twice, on two heaps, the same way: one is marked by
//! [`run_mark_phase`], whose ephemerons wait on their keys, and the other by
//! [`run_mark_phase_by_rounds`], the fixpoint core ran until 5a.12b, which
//! rescans every pending ephemeron each round. The two must mark the same
//! objects and break the same ephemerons. The shapes are #609's: a chain in
//! either order, a key that only a closure's frame or code reaches (the
//! order #130 got wrong, when payloads were traced outside the fixpoint),
//! keys of every kind, and random graphs over all of them.

use std::rc::Rc;

use super::Heap;
use super::gc::DynSlotVisitor;
use super::gc::{MarkBits, run_mark_phase, run_mark_phase_by_rounds};
use super::layouts::CoreModel;
use crate::ScopeSet;
use crate::cps_expr::{CpsExpr, CpsExprKind, LambdaShape};
use crate::environment::Environment;
use crate::tagged_value::TaggedValue;
use patina_gc::{RootPass, RootProvider};

/// Roots, each reported pinned.
struct Roots(Vec<TaggedValue>);

// SAFETY: test-only. It reports every value it holds, pinned, and keeps
// nothing of the visitor.
unsafe impl RootProvider<CoreModel> for Roots {
    fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
        for &value in &self.0 {
            visitor.pinned(value.to_word());
        }
    }
}

/// A shape: its roots, and every value it made, ephemerons among them.
struct Shape {
    roots: Vec<TaggedValue>,
    made: Vec<TaggedValue>,
}

/// What one marking found: each made value's mark, each ephemeron's
/// brokenness, the arenas' counts, and the fixpoint's key checks.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    marked: Vec<Option<bool>>,
    broken: Vec<Option<bool>>,
    counts: [usize; 4],
}

fn outcome(heap: &mut Heap, shape: &Shape, mut marks: MarkBits) -> (Outcome, u64) {
    let marked = shape.made.iter().map(|&v| marks.is_marked(v)).collect();
    let broken = shape
        .made
        .iter()
        .map(|&v| heap.ephemeron_state(v).map(|pair| pair.is_none()))
        .collect();
    let m = marks.marked();
    let counts = [m.pairs, m.vectors, m.strings, m.objects];
    // Finish the collection, so that the heap is left as one leaves it.
    heap.queue_dead_finals(&marks);
    heap.sweep(&mut marks);
    let checks = heap.gc_last_ephemeron_checks();
    (
        Outcome {
            marked,
            broken,
            counts,
        },
        checks,
    )
}

/// Mark `build`'s shape both ways and hold the two to the same outcome;
/// answer it, with the key checks of the marking by key and of the one by
/// rounds.
fn compare(build: impl Fn(&mut Heap) -> Shape) -> (Outcome, u64, u64) {
    let mut by_key = Heap::new();
    let shape = build(&mut by_key);
    let (marks, _) = run_mark_phase(&mut by_key, &[&Roots(shape.roots.clone())]);
    let (ours, ours_checks) = outcome(&mut by_key, &shape, marks);

    let mut by_rounds = Heap::new();
    let shape = build(&mut by_rounds);
    let marks = run_mark_phase_by_rounds(&mut by_rounds, &[&Roots(shape.roots.clone())]);
    let (theirs, their_checks) = outcome(&mut by_rounds, &shape, marks);

    assert_eq!(
        ours, theirs,
        "the marking by key and the one by rounds differ"
    );
    (ours, ours_checks, their_checks)
}

fn pair(heap: &mut Heap, n: i64) -> TaggedValue {
    heap.alloc_pair(TaggedValue::fixnum(n), TaggedValue::NULL)
}

/// A closure whose code holds `literal` and whose frame holds `held`.
fn closure(heap: &mut Heap, literal: TaggedValue, held: TaggedValue) -> TaggedValue {
    let env = Rc::new(Environment::namespace(heap));
    env.define_in(heap, "held", held);
    closure_over(heap, literal, env)
}

fn closure_over(heap: &mut Heap, literal: TaggedValue, env: Rc<Environment>) -> TaggedValue {
    let shape = Rc::new(LambdaShape {
        params: vec![],
        variadic: None,
        cont_param: Rc::from("k"),
        body: Rc::new(CpsExpr::new(CpsExprKind::Literal(literal))),
        binding_scopes: Rc::new(ScopeSet::new()),
    });
    heap.alloc_closure(shape, env)
}

/// `e_i = (make-ephemeron k_i k_(i+1))`, the program holding `k_from` and
/// the ephemerons in the order given: #609's chain, live from `k_from` on
/// and broken before it.
fn chain(heap: &mut Heap, n: usize, forward: bool, from: usize) -> Shape {
    let keys: Vec<_> = (0..=n).map(|i| pair(heap, i as i64)).collect();
    let mut ephemerons: Vec<_> = (0..n)
        .map(|i| heap.alloc_ephemeron(keys[i], keys[i + 1]))
        .collect();
    let mut made = keys.clone();
    made.extend(&ephemerons);
    if !forward {
        ephemerons.reverse();
    }
    let mut roots = vec![keys[from]];
    roots.extend(ephemerons);
    Shape { roots, made }
}

/// #609's chain, in either order, whole and with its first half dead: the
/// same marking both ways, and by key one check per ephemeron, where the
/// rounds take about n²/2 in one of the orders.
#[test]
fn a_chain_marks_the_same_in_either_order() {
    // Smaller under Miri, which interprets every step.
    let n = if cfg!(miri) { 64 } else { 400 };
    let mut slowest = 0;
    for forward in [true, false] {
        for from in [0, n / 2] {
            let (_, ours, theirs) = compare(|heap| chain(heap, n, forward, from));
            assert_eq!(ours, n as u64, "one check per ephemeron met");
            slowest = slowest.max(theirs);
        }
    }
    assert!(
        slowest >= (n * n / 4) as u64,
        "the rounds' n² in one order: {slowest}"
    );
}

/// A key that only a closure reaches, through its frame or its code,
/// where the closure is another ephemeron's datum: the payload is traced
/// inside the fixpoint, so its key wakes its ephemeron in the same marking
/// (#130's order traced payloads after it, and broke this one).
#[test]
fn a_key_only_a_payload_reaches_wakes_its_ephemeron() {
    for through_code in [false, true] {
        let (outcome, ..) = compare(|heap| {
            let k1 = pair(heap, 1);
            let k2 = pair(heap, 2);
            let d2 = heap.alloc_vector(vec![TaggedValue::fixnum(3)]);
            let e2 = heap.alloc_ephemeron(k2, d2);
            let held = if through_code {
                closure(heap, k2, TaggedValue::NULL)
            } else {
                closure(heap, TaggedValue::NULL, k2)
            };
            let e1 = heap.alloc_ephemeron(k1, held);
            Shape {
                roots: vec![e2, e1, k1],
                made: vec![k1, k2, d2, e2, held, e1],
            }
        });
        // Neither is broken, and the second's datum is kept: the two
        // markings share their tracing, so this is held on its own too.
        assert_eq!(outcome.broken[3], Some(false), "e2 is kept");
        assert_eq!(outcome.broken[5], Some(false), "e1 is kept");
        assert_eq!(outcome.marked[2], Some(true), "e2's datum is marked");
    }
}

/// Keys of every kind: a string, a vector, an interned symbol (a root),
/// an immediate, the ephemeron itself, and a key its own datum holds.
#[test]
fn keys_of_every_kind_mark_the_same() {
    compare(|heap| {
        let string = heap.alloc_string("key".into());
        let vector = heap.alloc_vector(vec![TaggedValue::fixnum(1)]);
        let symbol = heap.intern_symbol("fixpoint-test-key");
        let mut made = vec![string, vector];
        let mut roots = Vec::new();
        for key in [string, vector, symbol, TaggedValue::fixnum(7)] {
            let datum = pair(heap, 0);
            let e = heap.alloc_ephemeron(key, datum);
            made.extend([datum, e]);
            roots.push(e);
        }
        // A string key reached only through a live ephemeron's datum.
        let late = heap.alloc_string("late".into());
        let holder = heap.alloc_vector(vec![late]);
        let waits = heap.alloc_ephemeron(late, TaggedValue::fixnum(9));
        let first = heap.alloc_ephemeron(vector, holder);
        // A key its own datum holds, and nothing else.
        let own = pair(heap, 5);
        let own_datum = heap.alloc_vector(vec![own]);
        let selfish = heap.alloc_ephemeron(own, own_datum);
        made.extend([late, holder, waits, first, own, own_datum, selfish]);
        roots.extend([waits, first, selfish, vector]);
        Shape { roots, made }
    });
}

/// A small generator for the random graphs.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) % n as u64) as usize
    }
}

/// Random graphs of pairs, vectors, strings, closures and ephemerons, with
/// cycles, held by a few roots: the same marking both ways, every seed.
#[test]
fn random_graphs_mark_the_same() {
    let seeds: u64 = if cfg!(miri) { 8 } else { 64 };
    for seed in 0..seeds {
        compare(|heap| {
            let mut rng = Lcg(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let mut made = Vec::new();
            let mut pairs = Vec::new();
            let mut vectors = Vec::new();
            let mut frames = Vec::new();
            for i in 0..12 {
                let p = pair(heap, i);
                pairs.push(p);
                made.push(p);
                let v = heap.alloc_vector(vec![TaggedValue::NULL; 2]);
                vectors.push(v);
                made.push(v);
                made.push(heap.alloc_string(format!("s{i}")));
            }
            for _ in 0..4 {
                let env = Rc::new(Environment::namespace(heap));
                let pick = made[rng.below(made.len())];
                made.push(closure_over(heap, pick, Rc::clone(&env)));
                frames.push(env);
            }
            for _ in 0..16 {
                let key = made[rng.below(made.len())];
                let datum = made[rng.below(made.len())];
                made.push(heap.alloc_ephemeron(key, datum));
            }
            for &p in &pairs {
                let car = made[rng.below(made.len())];
                heap.set_car(p, car);
            }
            for &v in &vectors {
                for k in 0..2 {
                    let value = made[rng.below(made.len())];
                    heap.vector_set(v, k, value);
                }
            }
            for env in &frames {
                let held = made[rng.below(made.len())];
                env.define_in(heap, "held", held);
            }
            let roots = (0..3).map(|_| made[rng.below(made.len())]).collect();
            Shape { roots, made }
        });
    }
}
