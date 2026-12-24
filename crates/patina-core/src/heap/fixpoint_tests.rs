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
//!
//! Each shape is built a third time and marked by `MarkRegion<CoreModel>`
//! with the arenas lent as its foreign space (5a.12c's groundwork,
//! `heap/arena_space.rs`): the collector the switch will drive, whose
//! marker resolves the ephemerons in its own fixpoint and runs core's
//! object trace through the space. It must mark, break and count what
//! `run_mark_phase` does, live bytes included.

use std::rc::Rc;

use super::arena_space::mark_with_region;
use super::gc::DynSlotVisitor;
use super::gc::{MarkBits, run_mark_phase, run_mark_phase_by_rounds};
use super::layouts::CoreModel;
use super::{Heap, SharedHeap, new_shared_heap};
use crate::ScopeSet;
use crate::SourceLocation;
use crate::cps_expr::{CpsExpr, CpsExprKind, LambdaShape};
use crate::environment::Environment;
use crate::heap::handles::Owned;
use crate::link_table::LinkTable;
use crate::scope::{ScopeId, ScopeSet as Scopes};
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

/// A shape: its roots, and every value it made, ephemerons among them,
/// and the handles that hold some of them, kept until it is marked.
#[derive(Default)]
struct Shape {
    roots: Vec<TaggedValue>,
    made: Vec<TaggedValue>,
    #[expect(
        dead_code,
        reason = "kept, not read: the handles root their values until the shape drops"
    )]
    held: Vec<Owned>,
}

/// What one marking found: each made value's mark, each marked ephemeron's
/// brokenness, the arenas' counts, and the bytes it found live, payloads,
/// frames, scope sets and document entries among them.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    marked: Vec<Option<bool>>,
    broken: Vec<Option<bool>>,
    counts: [usize; 4],
    live: usize,
    tables: [usize; 2],
    /// After the collection: the port table's entries, the code store's
    /// entries and pending bodies, and the registry's counts, which the
    /// epilogue's steps 6 to 8 leave, wherever they ran.
    ports: usize,
    code: (usize, usize),
    finals: (usize, usize),
}

/// How a marking's collection is finished: as `MarkSweepCollector`
/// finishes one, or after a major of `MarkRegion` whose epilogue ran the
/// classification and the table passes (`mark_with_region`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Finish {
    Classify,
    AfterEpilogue,
}

fn outcome(heap: &mut Heap, shape: &Shape, mut marks: MarkBits, finish: Finish) -> (Outcome, u64) {
    // A pair's mark is the region's after its major (5b.5, #1054).
    let marked: Vec<Option<bool>> = shape
        .made
        .iter()
        .map(|&v| {
            // The reference marker's set holds no immortal object, which is
            // live without a mark (5c.5, #1055); the region answers for one.
            marks
                .is_marked(v)
                .map(|marked| marked || heap.is_immortal(v))
                .or_else(|| Some(heap.survives(&marks, v)))
        })
        .collect();
    // Asked of the survivors alone: a major of `MarkRegion` has freed a dead
    // ephemeron's granules by now (5c.10), and reading it is a stale read.
    let broken = (shape.made.iter().zip(&marked))
        .map(|(&v, &marked)| {
            let state = (marked == Some(true)).then(|| heap.ephemeron_state(v))?;
            state.map(|pair| pair.is_none())
        })
        .collect();
    let m = marks.marked();
    let counts = [m.pairs, m.vectors, m.strings, m.objects];
    let live = marks.live_bytes();
    let tables = [marks.scope_sets.count_ones(), marks.sources.count_ones()];
    // Finish the collection, so that the heap is left as one leaves it.
    match finish {
        Finish::Classify => {
            heap.queue_dead_finals(&marks);
            heap.sweep(&mut marks);
        }
        Finish::AfterEpilogue => {
            heap.sweep_after_epilogue(&mut marks);
        }
    }
    let checks = heap.gc_last_ephemeron_checks();
    (
        Outcome {
            marked,
            broken,
            counts,
            live,
            tables,
            ports: heap.handles.ports().len(),
            code: heap.handles.code().counts(),
            finals: heap.handles.finals().counts(),
        },
        checks,
    )
}

/// Mark `build`'s shape three ways and hold them to the same outcome;
/// answer it, with the key checks of the marking by key and of the one by
/// rounds.
fn compare(build: impl Fn(&mut Heap) -> Shape) -> (Outcome, u64, u64) {
    compare_shared(|shared| build(&mut shared.borrow_mut()))
}

/// [`compare`] for a shape built through the heap's cell, which a unit's
/// link table is linked in.
fn compare_shared(build: impl Fn(&SharedHeap) -> Shape) -> (Outcome, u64, u64) {
    let shared = new_shared_heap();
    let shape = build(&shared);
    let mut by_key = shared.borrow_mut();
    let (marks, _) = run_mark_phase(&mut by_key, &[&Roots(shape.roots.clone())]);
    let (ours, ours_checks) = outcome(&mut by_key, &shape, marks, Finish::Classify);
    drop(by_key);

    let shared = new_shared_heap();
    let shape = build(&shared);
    let mut by_rounds = shared.borrow_mut();
    let marks = run_mark_phase_by_rounds(&mut by_rounds, &[&Roots(shape.roots.clone())]);
    let (theirs, their_checks) = outcome(&mut by_rounds, &shape, marks, Finish::Classify);

    assert_eq!(
        ours, theirs,
        "the marking by key and the one by rounds differ"
    );

    drop(by_rounds);

    let shared = new_shared_heap();
    let shape = build(&shared);
    let mut by_region = shared.borrow_mut();
    // The heap's own collector, which holds its pairs (5b.5, #1054).
    let mut collector = by_region.take_region();
    let marks = mark_with_region(
        &mut collector,
        &mut by_region,
        &[&Roots(shape.roots.clone())],
    );
    by_region.put_region(collector);
    let (region, _) = outcome(&mut by_region, &shape, marks, Finish::AfterEpilogue);
    assert_eq!(
        ours, region,
        "run_mark_phase and MarkRegion over the arenas differ"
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
    heap.alloc_closure(shape(literal), env)
}

/// A lambda's shape whose body is `literal`.
pub(super) fn shape(literal: TaggedValue) -> Rc<LambdaShape> {
    Rc::new(LambdaShape {
        params: vec![],
        variadic: None,
        cont_param: Rc::from("k"),
        body: Rc::new(CpsExpr::new(CpsExprKind::Literal(literal))),
        binding_scopes: Rc::new(ScopeSet::new()),
    })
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
    Shape {
        roots,
        made,
        ..Shape::default()
    }
}

/// A VM closure is traced by its descriptor's count whichever marking
/// reaches it (5c.4, #1055): the reference walk's `trace_vm_closure` and
/// the region's scan of the layout's tail mark the same values, and count
/// the same closures, descriptors and bytes. Closures of no free variable
/// and of several, each holding values only it reaches; one that a closure
/// holds; one whose free variables pass the space's largest object, in the
/// vector it spills into; closures that die, with their descriptors; and
/// ephemerons keyed by a closure and holding one.
#[test]
fn vm_closures_mark_the_same() {
    let code = |heap: &mut Heap, unit: u64, nfree: usize| {
        let nfree = u16::try_from(nfree).unwrap();
        heap.alloc_vm_code(Box::new(()), Box::new([]), unit, LinkTable::empty(), nfree)
    };
    compare(|heap| {
        let mut made = Vec::new();
        let mut roots = Vec::new();
        for (unit, n) in [
            0usize,
            1,
            2,
            3,
            40,
            super::block_code::ClosureCounts::MAX_INLINE + 1,
        ]
        .into_iter()
        .enumerate()
        {
            for keep in [true, false] {
                let free: Vec<TaggedValue> = (0..n)
                    .map(|i| match i % 3 {
                        0 => pair(heap, i as i64),
                        1 => {
                            let held = pair(heap, i as i64);
                            heap.alloc_vector(vec![held])
                        }
                        _ => TaggedValue::fixnum(i as i64),
                    })
                    .collect();
                let desc = code(heap, 2 * unit as u64 + u64::from(keep), n);
                let closure = heap.alloc_vm_closure(desc, &free);
                made.extend(&free);
                made.extend([desc, closure]);
                if keep {
                    roots.push(closure);
                }
            }
        }
        let inner_code = code(heap, 100, 0);
        let inner = heap.alloc_vm_closure(inner_code, &[]);
        let outer_code = code(heap, 101, 1);
        let outer = heap.alloc_vm_closure(outer_code, &[inner]);
        let datum = pair(heap, 7);
        let kept_code = code(heap, 102, 1);
        let kept_free = pair(heap, 8);
        let kept = heap.alloc_vm_closure(kept_code, &[kept_free]);
        let by_closure = heap.alloc_ephemeron(outer, kept);
        let dead_code = code(heap, 103, 1);
        let dead = heap.alloc_vm_closure(dead_code, &[datum]);
        let broken = heap.alloc_ephemeron(dead, datum);
        made.extend([
            inner_code, inner, outer_code, outer, kept_code, kept_free, kept, dead_code, dead,
            datum, by_closure, broken,
        ]);
        roots.extend([outer, by_closure, broken]);
        Shape {
            roots,
            made,
            ..Shape::default()
        }
    });
}

/// Parameters and primitives mark the same whichever marking reaches them
/// (5c.5, #1055): a parameter's value and converter are found by the
/// reference walk's arm and by the region's scan of the layout, with and
/// without a converter, kept and dead; a primitive is immortal, so it is
/// live and counted whether or not anything reaches it, and an ephemeron it
/// keys keeps its datum.
#[test]
fn parameters_and_primitives_mark_the_same() {
    use crate::procedure::{Arity, Procedure};
    compare(|heap| {
        let primitive = |heap: &mut Heap| {
            let name: Rc<str> = Rc::from("scheme.base/car");
            heap.alloc_procedure(Procedure::primitive("car", Arity::Exact(1), name, None))
        };
        let (reached, unreached) = (primitive(heap), primitive(heap));
        let mut made = vec![reached, unreached];
        let mut roots = Vec::new();
        for keep in [true, false] {
            for converter in [None, Some(reached), Some(pair(heap, 3))] {
                let held = pair(heap, 4);
                let value = heap.alloc_vector(vec![held]);
                let parameter = heap.alloc_parameter(value, converter);
                made.extend([held, value, parameter]);
                made.extend(converter);
                if keep {
                    roots.push(parameter);
                }
            }
        }
        // A parameter only another's value holds.
        let inner_value = pair(heap, 5);
        let inner = heap.alloc_parameter(inner_value, None);
        let outer = heap.alloc_parameter(inner, None);
        // Keys that are immortal, reached by nothing else, and a dead one.
        let datum = pair(heap, 6);
        let by_primitive = heap.alloc_ephemeron(unreached, datum);
        let dead_key = heap.alloc_parameter(TaggedValue::NULL, None);
        let lost = pair(heap, 7);
        let broken = heap.alloc_ephemeron(dead_key, lost);
        made.extend([
            inner_value,
            inner,
            outer,
            datum,
            by_primitive,
            dead_key,
            lost,
            broken,
        ]);
        roots.extend([outer, by_primitive, broken]);
        Shape {
            roots,
            made,
            ..Shape::default()
        }
    });
}

/// The handles over a host payload mark the same whichever marking reaches
/// them (5c.5, #1055): a tree-walker closure, a captured continuation and an
/// environment specifier, kept and dead, each holding a value only its
/// payload reaches; the reference walk traces a payload from its owner, and
/// the region from the id in the owner's host field, beside a VM closure's
/// code entry of the same index, which the marker's ids must keep apart. A
/// continuation's stacks count in the live bytes; closures of one lambda
/// share its shape; and ephemerons keyed by a handle, and by a value only a
/// payload holds, wait on the payload's trace.
#[test]
fn handles_over_host_payloads_mark_the_same() {
    use super::host_payloads::tests::capture;
    use crate::cont_value::ContEnv;
    let (outcome, ..) = compare(|heap| {
        let mut made = Vec::new();
        let mut roots = Vec::new();
        let namespace = |heap: &mut Heap, held: TaggedValue| {
            let env = Rc::new(Environment::namespace(heap));
            env.define_in(heap, "held", held);
            env
        };
        for i in 0..6 {
            let keep = i % 2 == 0;
            let held: Vec<_> = (0..4).map(|k| pair(heap, 10 * i + k)).collect();
            let closed = closure(heap, held[0], held[1]);
            let env = namespace(heap, held[2]);
            let mut k = capture(env, ContEnv::new());
            Rc::get_mut(&mut k)
                .expect("a capture of this test's")
                .exception_handlers
                .reserve(i as usize);
            let k = heap.alloc_continuation(k);
            let env = namespace(heap, held[3]);
            let specifier = heap.alloc_environment_specifier(env, keep);
            // A code entry at each index a payload has.
            let nfree = 1;
            let links = LinkTable::empty();
            let code = heap.alloc_vm_code(Box::new(()), Box::new([]), i as u64, links, nfree);
            let vm = heap.alloc_vm_closure(code, &[closed]);
            if keep {
                roots.extend([k, specifier, vm]);
            }
            made.extend(held);
            made.extend([closed, k, specifier, code, vm]);
        }
        // Keys: a dead handle, and a value only a live payload holds.
        let datum = pair(heap, 100);
        let inner = pair(heap, 101);
        let holder = closure(heap, inner, TaggedValue::NULL);
        let by_inner = heap.alloc_ephemeron(inner, datum);
        let dead_key = closure(heap, TaggedValue::NULL, TaggedValue::NULL);
        let lost = pair(heap, 102);
        let broken = heap.alloc_ephemeron(dead_key, lost);
        made.extend([datum, inner, holder, by_inner, dead_key, lost, broken]);
        roots.extend([by_inner, broken, holder]);
        Shape {
            roots,
            made,
            ..Shape::default()
        }
    });
    // Each odd group is dead, its handles and what they held; the last seven
    // are `datum` to `broken`.
    let marked = |i: usize| outcome.marked[i] == Some(true);
    for (group, values) in (0..6).zip((0..54).collect::<Vec<_>>().chunks(9)) {
        for &i in values {
            assert_eq!(marked(i), group % 2 == 0, "value {i} of group {group}");
        }
    }
    let last: Vec<bool> = (54..61).map(marked).collect();
    assert_eq!(last, [true, true, true, true, false, false, true]);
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
                ..Shape::default()
            }
        });
        // Neither is broken, and the second's datum is kept: the two
        // markings share their tracing, so this is held on its own too.
        assert_eq!(outcome.broken[3], Some(false), "e2 is kept");
        assert_eq!(outcome.broken[5], Some(false), "e1 is kept");
        assert_eq!(outcome.marked[2], Some(true), "e2's datum is marked");
    }
}

/// Keys of every kind: a string, a vector, an interned symbol (held),
/// an immediate, the ephemeron itself, and a key its own datum holds.
#[test]
fn keys_of_every_kind_mark_the_same() {
    compare(|heap| {
        let string = heap.alloc_str("key");
        let vector = heap.alloc_vector(vec![TaggedValue::fixnum(1)]);
        let bytes = heap.alloc_bytevector([7; 100]);
        let symbol = heap.intern_symbol("fixpoint-test-key");
        let mut made = vec![string, vector, bytes];
        let mut roots = Vec::new();
        for key in [string, vector, bytes, symbol, TaggedValue::fixnum(7)] {
            let datum = pair(heap, 0);
            let e = heap.alloc_ephemeron(key, datum);
            made.extend([datum, e]);
            roots.push(e);
        }
        // A string key reached only through a live ephemeron's datum.
        let late = heap.alloc_str("late");
        let holder = heap.alloc_vector(vec![late]);
        let waits = heap.alloc_ephemeron(late, TaggedValue::fixnum(9));
        let first = heap.alloc_ephemeron(vector, holder);
        // A key its own datum holds, and nothing else.
        let own = pair(heap, 5);
        let own_datum = heap.alloc_vector(vec![own]);
        let selfish = heap.alloc_ephemeron(own, own_datum);
        made.extend([late, holder, waits, first, own, own_datum, selfish]);
        roots.extend([waits, first, selfish, vector, bytes]);
        Shape {
            roots,
            made,
            ..Shape::default()
        }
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
            Shape {
                roots,
                made,
                ..Shape::default()
            }
        });
    }
}

/// The set made of these scope ids, not minted, so that the process's
/// scope counter is left as it was.
fn scopes(ids: &[usize]) -> Scopes {
    let mut set = Scopes::new();
    for &id in ids {
        set.add_scope(ScopeId(id));
    }
    set
}

/// What the random shapes never make, which the arena space must trace and
/// count as `run_mark_phase` does: a unit's link table, which keeps the
/// value it links, under a code descriptor; identifiers with a scope set
/// and a document entry, one dead; a value only a handle keeps; the
/// default prompt tag, which only the heap keeps; and a closure over a
/// captured frame, whose bytes the frame account counts.
#[test]
fn the_heaps_own_roots_and_tables_mark_the_same() {
    let (outcome, ..) = compare_shared(|shared| {
        let linked = pair(&mut shared.borrow_mut(), 1);
        let table = Rc::new(LinkTable::new(Box::new([Rc::from("x")])));
        let namespace = Rc::new(Environment::with_heap(shared));
        namespace.define(shared, "x", linked);
        table.link_in(shared, &namespace);
        let mut heap = shared.borrow_mut();
        let code = heap.alloc_vm_code(Box::new(()), Box::new([]), 7, table, 0);
        let plain = heap.alloc_identifier(Rc::from("plain"), scopes(&[921, 922]));
        let at = SourceLocation::new("fixpoint.scm", 3, 5);
        let sourced = heap
            .alloc_identifier_formed(plain, Some(&at))
            .expect("an identifier");
        let dead = heap.alloc_identifier(Rc::from("dead"), scopes(&[923]));
        let handled = pair(&mut heap, 2);
        let held = heap.hold(handled);
        let tag = heap.default_prompt_tag();
        let framed = pair(&mut heap, 3);
        let frame = Environment::child_frame(Rc::new(Environment::namespace(&heap)));
        frame.bind_scoped_definition("y", Scopes::new(), framed);
        let closure = closure_over(&mut heap, TaggedValue::NULL, Rc::new(frame));
        Shape {
            roots: vec![code, sourced, closure],
            made: vec![
                linked, code, plain, sourced, dead, handled, tag, framed, closure,
            ],
            held: vec![held],
        }
    });
    assert_eq!(
        outcome.marked,
        [true, true, false, true, false, true, true, true, true].map(Some),
        "the linked value, the handle's and the frame's kept, the dead identifiers not"
    );
}

/// A binding record keeps its cell, the record it reads through and what
/// each cell holds, and a dead one keeps nothing (5c.8, #1055): the
/// sentinel of `trace_block_object`'s lines for the two, which fails with
/// one deleted, as `block_records`' own is of the layout's roles.
#[test]
fn records_and_cells_mark_the_same() {
    let (outcome, ..) = compare(|heap| {
        let zero = TaggedValue::fixnum(0);
        let [own, inherited, dead] = [1, 2, 3].map(|n| pair(heap, n));
        let [own_cell, inherited_cell, dead_cell] =
            [own, inherited, dead].map(|value| heap.alloc_global_cell(value, zero));
        let parent = heap.alloc_binding_record(inherited_cell, None, zero);
        let record = heap.alloc_binding_record(own_cell, Some(parent), zero);
        let dead_record = heap.alloc_binding_record(dead_cell, Some(parent), zero);
        Shape {
            roots: vec![record],
            made: vec![
                record,
                own_cell,
                own,
                parent,
                inherited_cell,
                inherited,
                dead_record,
                dead_cell,
                dead,
            ],
            ..Shape::default()
        }
    });
    assert_eq!(
        outcome.marked,
        [true, true, true, true, true, true, false, false, false].map(Some),
        "what the record reaches, and nothing of the dead one's"
    );
}

/// The kinds of a word or two mark the same whichever marking reaches them
/// (5c.10, #1055): the sentinel of `trace_block_object`'s lines for them,
/// each of which fails this with it deleted, as `trace_sentinels`' own are
/// of the layouts' roles. A cell's value, a promise's box and what the box
/// holds in either state, a box two promises share, and a tag's name are
/// reached by the reference walk and by the region's scan alike; a dead
/// one's are not; a marker is immortal; and a promise and a cell key an
/// ephemeron, kept and dead.
#[test]
fn cells_promises_and_tags_mark_the_same() {
    use crate::core_syntax::CoreForm;
    use crate::heap::PromiseState::{Delayed, Forced};
    let (outcome, ..) = compare(|heap| {
        let mut made = Vec::new();
        let mut roots = Vec::new();
        for keep in [true, false] {
            let [in_cell, thunk, value, shared] = [1, 2, 3, 4].map(|n| pair(heap, n));
            let cell = heap.alloc_mutable_cell(in_cell);
            let delayed = heap.alloc_promise(Delayed(thunk));
            let forced = heap.alloc_promise(Forced(value));
            let outer = heap.alloc_promise(Delayed(TaggedValue::NULL));
            let inner = heap.alloc_promise(Delayed(shared));
            heap.promise_update(outer, inner);
            let tag = heap.alloc_prompt_tag("t");
            let (_, name) = heap.prompt_tag_parts(tag).expect("a tag");
            let placeholder = heap.alloc_label_placeholder(5);
            let holders = [cell, delayed, forced, inner, tag, placeholder];
            let boxes = [delayed, forced, inner].map(|p| heap.promise_box(p).expect("a promise"));
            made.extend(holders);
            made.extend(boxes);
            made.extend([in_cell, thunk, value, shared, name]);
            if keep {
                roots.extend(holders);
            }
        }
        let marker = heap.core_syntax(CoreForm::If);
        let [by_kept, by_dead] = [5, 6].map(|n| pair(heap, n));
        let kept_key = roots[1];
        let whole = heap.alloc_ephemeron(kept_key, by_kept);
        let dead_key = heap.alloc_mutable_cell(TaggedValue::NULL);
        let broken = heap.alloc_ephemeron(dead_key, by_dead);
        let by_marker = pair(heap, 7);
        let never = heap.alloc_ephemeron(marker, by_marker);
        made.extend([marker, by_kept, by_dead, dead_key, by_marker]);
        roots.extend([whole, broken, never]);
        Shape {
            roots,
            made,
            ..Shape::default()
        }
    });
    let mut expected = vec![true; 14];
    expected.extend(vec![false; 14]);
    expected.extend([true, true, false, false, true]);
    let expected: Vec<Option<bool>> = expected.into_iter().map(Some).collect();
    assert_eq!(outcome.marked, expected, "what each reached holder keeps");
}

/// Flonums and complex numbers mark the same whichever marking reaches them
/// (5c.10, #1055), as the test above: a complex number keeps its two parts,
/// a flonum nothing, though its bits read as a reference to a pair, and
/// either keys an ephemeron, kept and dead.
#[test]
fn numbers_mark_the_same() {
    let (outcome, ..) = compare(|heap| {
        let (mut made, mut roots) = (Vec::new(), Vec::new());
        let named = pair(heap, 1);
        let looks_like_it = heap.alloc_real(f64::from_bits(named.raw()));
        for keep in [true, false] {
            let (real, imag) = (heap.alloc_real(1.5), heap.alloc_real(2.5));
            let complex = heap.alloc_complex(real, imag);
            let datum = pair(heap, 2);
            let ephemeron = heap.alloc_ephemeron(imag, datum);
            made.extend([real, imag, complex, datum]);
            roots.push(ephemeron);
            if keep {
                roots.push(complex);
            }
        }
        made.extend([looks_like_it, named]);
        roots.push(looks_like_it);
        Shape {
            roots,
            made,
            ..Shape::default()
        }
    });
    let mut expected = vec![Some(true); 4];
    expected.extend([Some(false); 4]);
    expected.extend([Some(true), Some(false)]);
    assert_eq!(outcome.marked, expected, "what each reached number keeps");
}

/// Bignums and ratnums, as flonums and complex numbers above (5d.4, #1056):
/// a ratnum keeps its two parts, a bignum nothing, though a limb of it reads
/// as a reference to a pair, and either keys an ephemeron, kept and dead.
#[test]
fn exact_numbers_mark_the_same() {
    use num_bigint::BigInt;
    let (outcome, ..) = compare(|heap| {
        let (mut made, mut roots) = (Vec::new(), Vec::new());
        let named = pair(heap, 1);
        let looks_like_it = heap.alloc_bigint((BigInt::from(1) << 64) + named.raw());
        for keep in [true, false] {
            let ratnum = heap.alloc_rational(num_rational::BigRational::new(
                BigInt::from(3).pow(100),
                BigInt::from(2).pow(200),
            ));
            let (num, den) = heap.ratnum_parts(ratnum).expect("a ratnum");
            let datum = pair(heap, 2);
            let ephemeron = heap.alloc_ephemeron(den, datum);
            made.extend([num, den, ratnum, datum]);
            roots.push(ephemeron);
            if keep {
                roots.push(ratnum);
            }
        }
        made.extend([looks_like_it, named]);
        roots.push(looks_like_it);
        Shape {
            roots,
            made,
            ..Shape::default()
        }
    });
    let mut expected = vec![Some(true); 4];
    expected.extend([Some(false); 4]);
    expected.extend([Some(true), Some(false)]);
    assert_eq!(outcome.marked, expected, "what each reached number keeps");
}

/// Records and `values` objects mark the same whichever marking reaches them
/// (5d.5, #1056), as the tests above: a record keeps its type and its
/// fields, a `values` object its values, a dead one nothing, and either keys
/// an ephemeron, kept and dead; of a few, and of more than a block holds.
#[test]
fn records_and_values_mark_the_same() {
    let (outcome, ..) = compare(|heap| {
        let (mut made, mut roots) = (Vec::new(), Vec::new());
        for keep in [true, false] {
            for len in [2, 2_000] {
                let [first, last, one, other] = [1, 2, 3, 4].map(|n| pair(heap, n));
                let record_type = heap.alloc_record_type("t", &vec!["f"; len]);
                let mut fields = vec![TaggedValue::NULL; len];
                (fields[0], fields[len - 1]) = (first, last);
                let record = heap.alloc_record(record_type, &fields);
                (fields[0], fields[len - 1]) = (one, other);
                let values = heap.alloc_values(fields);
                let [by_record, by_values] = [5, 6].map(|n| pair(heap, n));
                roots.push(heap.alloc_ephemeron(record, by_record));
                roots.push(heap.alloc_ephemeron(values, by_values));
                made.extend([record_type, first, last, record, by_record]);
                made.extend([one, other, values, by_values]);
                if keep {
                    roots.extend([record, values]);
                }
            }
        }
        Shape {
            roots,
            made,
            ..Shape::default()
        }
    });
    let expected: Vec<_> = (0..36).map(|i| Some(i < 18)).collect();
    assert_eq!(outcome.marked, expected, "what each reached object keeps");
}

/// The VM's continuations mark the same whichever marking reaches them
/// (5d.6, #1056), as the tests above: either kind keeps the values among its
/// words, past the fixnums and the retired registers beside them, a dead
/// one nothing, and either keys an ephemeron, kept and dead; of a few words,
/// and of more than a block holds.
#[test]
fn vm_continuations_mark_the_same() {
    let (outcome, ..) = compare(|heap| {
        let (mut made, mut roots) = (Vec::new(), Vec::new());
        for keep in [true, false] {
            for gap in [1, 2_000] {
                for delimited in [false, true] {
                    let [first, last, by] = [1, 2, 3].map(|n| pair(heap, n));
                    let head = [TaggedValue::fixnum(7), first];
                    let mut frames = vec![TaggedValue::DEAD_SLOT; gap];
                    frames.push(last);
                    let stack = crate::ValueSlot::from_mut_slice(&mut frames);
                    let continuation = if delimited {
                        heap.alloc_vm_delimited_continuation(head, stack, |_, _| {})
                    } else {
                        let ids = std::iter::once(TaggedValue::fixnum(8));
                        heap.alloc_vm_continuation(head, ids, stack, |_, _| {})
                    };
                    roots.push(heap.alloc_ephemeron(continuation, by));
                    made.extend([first, last, by, continuation]);
                    if keep {
                        roots.push(continuation);
                    }
                }
            }
        }
        Shape {
            roots,
            made,
            ..Shape::default()
        }
    });
    let expected: Vec<_> = (0..32).map(|i| Some(i < 16)).collect();
    assert_eq!(outcome.marked, expected, "what each continuation keeps");
}

/// Error objects and record types mark the same whichever marking reaches
/// them (5c.10, #1055), as the tests above: an error object keeps its three
/// words, a record type its name and its fields' names, a dead one nothing,
/// and either keys an ephemeron, kept and dead.
#[test]
fn conditions_and_record_types_mark_the_same() {
    let (outcome, ..) = compare(|heap| {
        let (mut made, mut roots) = (Vec::new(), Vec::new());
        for keep in [true, false] {
            let [message, irritant, extra, name, field] = [1, 2, 3, 4, 5].map(|n| pair(heap, n));
            let irritants = heap.alloc_pair(irritant, TaggedValue::NULL);
            let condition = heap.alloc_condition(5, message, irritants, extra);
            let names = heap.alloc_vector(vec![field]);
            let record_type = heap.alloc_record_type_over(name, names);
            let [by_condition, by_type] = [6, 7].map(|n| pair(heap, n));
            roots.push(heap.alloc_ephemeron(condition, by_condition));
            roots.push(heap.alloc_ephemeron(record_type, by_type));
            made.extend([condition, message, irritants, irritant, extra]);
            made.extend([record_type, name, names, field, by_condition, by_type]);
            if keep {
                roots.extend([condition, record_type]);
            }
        }
        Shape {
            roots,
            made,
            ..Shape::default()
        }
    });
    let mut expected = vec![Some(true); 11];
    expected.extend([Some(false); 11]);
    assert_eq!(outcome.marked, expected, "what each reached holder keeps");
}

/// Identifiers mark the same whichever marking reaches them (5c.10, #1055),
/// as the tests above: each keeps its name, which no table holds here, and
/// its scope set's and its location's entries, a dead one nothing, and
/// either keys an ephemeron, kept and dead.
#[test]
fn identifiers_mark_the_same() {
    let (outcome, ..) = compare(|heap| {
        let (mut made, mut roots) = (Vec::new(), Vec::new());
        for (keep, scope, column) in [(true, 931, 1), (false, 932, 6)] {
            let name = pair(heap, 1);
            let scopes = heap.scope_sets.intern(scopes(&[scope]));
            let source = (heap.documents).intern(&SourceLocation::new("i.scm", 1, column));
            let identifier = heap.alloc_identifier_data(crate::heap::IdentifierData {
                name,
                scopes,
                source,
                written: false,
                relinked: true,
            });
            let datum = pair(heap, 2);
            roots.push(heap.alloc_ephemeron(identifier, datum));
            made.extend([identifier, name, datum]);
            if keep {
                roots.push(identifier);
            }
        }
        Shape {
            roots,
            made,
            ..Shape::default()
        }
    });
    let mut expected = vec![Some(true); 3];
    expected.extend([Some(false); 3]);
    assert_eq!(
        outcome.marked, expected,
        "what each reached identifier keeps"
    );
    // The empty set's bit and the kept identifier's, and its location's.
    assert_eq!(outcome.tables, [2, 1]);
}

/// Macros and ports mark the same whichever marking reaches them (5c.10,
/// #1055), as the tests above: a macro keeps its literals, what its payload
/// holds and its template scopes' set, and is counted live with the relinks
/// the payload carries, a port keeps nothing, a dead one of either nothing,
/// and either keys an ephemeron, kept and dead.
#[test]
fn macros_and_ports_mark_the_same() {
    use crate::binding_record::{BindingCell, BindingLink, CarriedRelink, Record};
    let (outcome, ..) = compare(|heap| {
        let (mut made, mut roots) = (Vec::new(), Vec::new());
        for (keep, scope) in [(true, 951), (false, 952)] {
            let (literal, held) = (pair(heap, 1), pair(heap, 2));
            let cell = BindingCell::free(heap, held);
            let record = Record::new(heap, cell);
            let relink = CarriedRelink::new(
                Rc::from("secret.1"),
                ScopeId(1),
                Rc::from("secret"),
                BindingLink::new(record),
            );
            let mut body = (*super::host_payloads::tests::compiled_macro(None)).clone();
            body.definition_scopes = scopes(&[scope]);
            let mac = heap.alloc_macro_with_relinks(Rc::new(body), vec![literal], vec![relink]);
            let port = heap.alloc_port(crate::port::Port::new_output_string());
            for key in [mac, port] {
                let datum = pair(heap, 3);
                roots.push(heap.alloc_ephemeron(key, datum));
                made.extend([key, datum]);
                if keep {
                    roots.push(key);
                }
            }
            made.extend([literal, held]);
        }
        Shape {
            roots,
            made,
            ..Shape::default()
        }
    });
    let mut expected = vec![Some(true); 6];
    expected.extend([Some(false); 6]);
    assert_eq!(outcome.marked, expected, "what each reached object keeps");
    // The empty set's bit and the kept macro's; and the kept port's entry.
    assert_eq!((outcome.tables[0], outcome.ports), (2, 1));
}

/// What the epilogue's steps 6 to 8 judge — plain and file ports, the
/// owners of host payloads, code descriptors — finished alike, whether the
/// classification and the table passes run around core's sweep or in
/// `MarkRegion`'s epilogue, in contract order (5a.12c, #1053): the same
/// entries queued, taken out and pending.
#[test]
fn the_epilogues_tables_finish_the_same() {
    let fs = Rc::new(crate::vfs::MemoryFs::new());
    let (outcome, ..) = compare(|heap| {
        let kept_file =
            heap.alloc_port(crate::port::Port::open_output_file("/kept", &*fs).expect("a file"));
        let dead_file =
            heap.alloc_port(crate::port::Port::open_output_file("/dead", &*fs).expect("a file"));
        let kept_plain = heap.alloc_port(crate::port::Port::new_output_string());
        let dead_plain = heap.alloc_port(crate::port::Port::new_input_string("x".into()));
        let kept_closure = closure(heap, TaggedValue::NULL, TaggedValue::fixnum(1));
        let dead_closure = closure(heap, TaggedValue::NULL, TaggedValue::fixnum(2));
        let links = || Rc::new(LinkTable::new(Box::new([])));
        let kept_code = heap.alloc_vm_code(Box::new(()), Box::new([]), 1, links(), 0);
        let dead_code = heap.alloc_vm_code(Box::new(()), Box::new([]), 2, links(), 0);
        Shape {
            roots: vec![kept_file, kept_plain, kept_closure, kept_code],
            made: vec![
                kept_file,
                dead_file,
                kept_plain,
                dead_plain,
                kept_closure,
                dead_closure,
                kept_code,
                dead_code,
            ],
            held: Vec::new(),
        }
    });
    assert_eq!(
        outcome.marked,
        [true, false, true, false, true, false, true, false].map(Some),
    );
    assert_eq!(
        outcome.ports, 3,
        "the dead plain port taken out, the file kept for its drain"
    );
    assert_eq!(outcome.code, (1, 1), "the dead descriptor's body pending");
    assert_eq!(
        outcome.finals,
        (1, 2),
        "the live file registered; the dead file and the dead closure's payload queued"
    );
}
