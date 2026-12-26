//! The conformance suite (GC stage 5a.8, #1053; `PRD/GC_PRD.md` §14): the
//! entries every collector over a model must pass, run on each collector
//! the suite knows.
//!
//! **Its collectors.** §14 names four: `MarkRegion<TestModel>`, a
//! `NullGc<TestModel>`, a complete reference collector over `TestModel`,
//! and the production `MarkRegion<CoreModel>`, which core's own
//! `heap::fixpoint_tests` holds instead. Nothing implements `Collector` before the
//! `MarkRegion` impl (Q-N2 (b) placed the allocator's state; the payload
//! table is the model's since Q-W1 (b)), so the suite drives each through
//! [`UnderTest`], an adapter over what a collection is lent today: the
//! [`MutatorSet`], the [`Roots`] view and the [`WeakRegistry`], which
//! lends the payload table. It lives in the crate, under `cfg(test)`, and
//! moves to `tests/` over `Collector` with the impl.
//!
//! - [`MarkRegion`], through its inherent major with a table lent;
//! - [`null_gc::NullGc`]: retires the buffers and frees nothing, so it
//!   never reports a collection complete;
//! - [`reference::Reference`]: marks by a search and resolves ephemerons
//!   and payloads in rounds until a round adds nothing, sharing no tracing
//!   code with the marker, then sweeps through the same spaces.
//!
//! **How an entry judges.** Each entry builds a heap, works out what a
//! collection must keep by a search over the graph it built (`expect`),
//! collects, and checks two things. Soundness, of every collector: nothing
//! the search reaches is freed or broken, and nothing it reaches is queued.
//! Completeness, of a collection that reports itself complete (clause 5):
//! what it keeps, breaks and queues is exactly what the search says. A
//! collector declares whether it completes ([`UnderTest::COMPLETES`]), and
//! the suite holds it to that, so an entry is not vacuous on the two that
//! do.
//!
//! **What waits.** "A young value stored into an old payload through
//! `store` surviving the next minor": no heap runs a minor before stage 7,
//! so the entry is written and ignored, with that reason. With two
//! `Mutator`s, the suite retires both buffers; their logs come with stage
//! 7 too.

use crate::collector::MutatorSet;
use crate::collector::WeakRegistry;
use crate::finalize::FinalKind;
use crate::layout::KindLayout;
use crate::mark_region::{EpilogueStep, MarkRegion};
use crate::meta::STATE;
use crate::mutator::TestCarrier;
use crate::reservation::Reservation;
use crate::roots::{RootSet, Roots};
use crate::space::blocks::{BLOCK, GRANULES_PER_BLOCK, MEDIUM_MAX, SMALL_MAX};
use crate::space::sos::{BumpBuffer, LocalAllocator, Spaces};
use crate::test_model::{
    Cell, CodeDesc, Cont, Ephemeron, HostHandle, Name, Pair, Proc, Str, TestModel, Vector,
    init_headered, init_pair, init_proc, proc_meta,
};
use crate::verify::{VerifyPhase, verify_with_hosts};
use crate::visit::{RootPass, RootProvider, SlotVisitor};
use crate::vm::VecBacked;
use crate::weak::HostTable;
use crate::weak::test_table::TestHosts;
use crate::word::{Address, BWP, Word};

mod null_gc;
mod reference;

/// What one collection reports to the suite.
#[derive(Clone, Debug)]
pub(crate) struct Outcome {
    /// Whether it reports itself complete (the contract's clause 5).
    pub(crate) complete: bool,
    /// The epilogue's steps, in the order it ran them (clause 1).
    pub(crate) steps: Vec<EpilogueStep>,
    /// Its ephemeron work, where it counts it: each ephemeron met, plus
    /// each time one was looked at again.
    pub(crate) ephemeron_work: Option<u64>,
}

/// A collector the suite drives, over `TestModel`, through what a
/// collection is lent before the `Collector` impl (the module docs).
pub(crate) trait UnderTest: Sized {
    /// Whether a collection lent a payload table, over a heap the suite
    /// built, reports itself complete.
    const COMPLETES: bool;
    /// Whether its ephemeron work is linear in the ephemerons (§9.5), which
    /// the chain entry counts.
    const LINEAR: bool;
    /// Whether it marks what it keeps in the spaces' metadata, which the
    /// verifier reads after it ([`VerifyPhase::AfterMajor`]).
    const MARKS: bool;

    /// The collector over `reservation`.
    fn with_reservation(reservation: Reservation) -> Self;

    /// The spaces it allocates in.
    fn spaces(&self) -> &Spaces;

    /// A complete-or-not major: retire the buffers of every carrier of
    /// `mutators`, each bound to the collector's spaces, trace `roots`, run
    /// the epilogue, classifying `weak`'s entries and pruning the payload
    /// table it lends.
    fn collect(
        &mut self,
        mutators: &mut MutatorSet,
        roots: &Roots<'_, TestModel>,
        weak: &mut WeakRegistry<'_, TestModel>,
    ) -> Outcome;

    /// Whether the last collection kept `object`, a word of an object
    /// allocated before it.
    fn kept(&self, object: Word) -> bool;
}

impl UnderTest for MarkRegion<TestModel> {
    const COMPLETES: bool = true;
    const LINEAR: bool = true;
    const MARKS: bool = true;

    fn with_reservation(reservation: Reservation) -> Self {
        MarkRegion::with_reservation(reservation).expect("a block")
    }

    fn spaces(&self) -> &Spaces {
        MarkRegion::spaces(self)
    }

    fn collect(
        &mut self,
        mutators: &mut MutatorSet,
        roots: &Roots<'_, TestModel>,
        weak: &mut WeakRegistry<'_, TestModel>,
    ) -> Outcome {
        let stats = self.major(mutators, roots, &mut (), weak);
        let counts = self.last_mark().counts;
        Outcome {
            complete: stats.complete,
            steps: self.steps_run().to_vec(),
            ephemeron_work: Some(counts.ephemerons_scanned + counts.ephemerons_woken),
        }
    }

    fn kept(&self, object: Word) -> bool {
        marked(MarkRegion::spaces(self), object)
    }
}

/// Whether `object`'s start granule carries this epoch's mark, or it is
/// immortal, which no major marks and none frees (5c.1, #1055).
pub(crate) fn marked(spaces: &Spaces, object: Word) -> bool {
    if spaces.regions().is_immortal(object) {
        return true;
    }
    let meta = spaces.regions().meta(start_of(object));
    meta.load() & STATE == spaces.epoch().get()
}

/// The first byte of the object `word` names: its tag and, in a check
/// build, its stamp masked.
pub(crate) fn start_of(word: Word) -> Address {
    Address::of_word(word)
}

fn fixnum(n: u64) -> Word {
    Word::from_raw(n << 3)
}

/// §9.9's steps by number, step 4 removed.
const SECTION_9_9: [u8; 10] = [1, 2, 3, 5, 6, 7, 8, 9, 10, 11];

/// A provider that reports the words it holds, pinned.
struct Words(Vec<Word>);

// SAFETY: test-only. It reports every word it holds, pinned, and keeps
// nothing of the visitor.
unsafe impl RootProvider<TestModel> for Words {
    fn trace_roots(&self, pass: RootPass, visitor: &mut dyn SlotVisitor<TestModel>) {
        assert_eq!(pass, RootPass::Major);
        for &word in &self.0 {
            visitor.pinned(word);
        }
    }
}

/// Where a suite heap allocates its objects (5c.1, #1055).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Placement {
    /// Every object in the small-object space.
    Small,
    /// Every other object of each carrier in the non-moving space, an
    /// ephemeron excepted, which is allocated only in the small-object
    /// space (§9.5), and one over 8 KiB, which is the large-object space's;
    /// and, in the random graphs, immortal leaves.
    Mixed,
}

/// A heap under a collector `C`: its spaces, two carriers bound to them
/// and registered with the set a collection is lent (declared first, so it
/// goes first), the registry and the payload table.
pub(crate) struct Heap<C: UnderTest> {
    gc: C,
    placement: Placement,
    /// Each carrier's allocations so far, which `Placement::Mixed`
    /// alternates by.
    allocated: [std::cell::Cell<u32>; 2],
    mutators: MutatorSet,
    carriers: [TestCarrier; 2],
    /// The registry between collections, lending no table: each
    /// collection lends `hosts` through one made from it (`lend_hosts`).
    weak: WeakRegistry<'static, TestModel>,
    hosts: TestHosts,
}

impl<C: UnderTest> Drop for Heap<C> {
    fn drop(&mut self) {
        self.mutators = MutatorSet::new();
        for carrier in &mut self.carriers {
            // SAFETY: the set is cleared above.
            self.gc.spaces().unbind(unsafe { carrier.get_mut() });
        }
    }
}

impl<C: UnderTest> Heap<C> {
    fn of(bytes: usize, placement: Placement) -> Self {
        let reservation = Reservation::new_in(Box::new(VecBacked), bytes, bytes).unwrap();
        let mut heap = Self {
            gc: C::with_reservation(reservation),
            placement,
            allocated: Default::default(),
            mutators: MutatorSet::new(),
            carriers: [TestCarrier::new(), TestCarrier::new()],
            weak: WeakRegistry::default(),
            hosts: TestHosts::default(),
        };
        for carrier in &mut heap.carriers {
            // SAFETY: not registered yet.
            heap.gc.spaces().bind(unsafe { carrier.get_mut() });
            // SAFETY: a `TestCarrier` stays at its address for the heap's
            // life, and the set is cleared before it is unbound or dropped;
            // nothing takes `&mut` to it meanwhile.
            unsafe { heap.mutators.register(carrier.ptr()) };
        }
        heap
    }

    /// Carrier `m`'s buffer and allocator.
    fn local(&self, m: usize) -> (&BumpBuffer, &LocalAllocator) {
        self.gc.spaces().local(self.carriers[m].get())
    }

    fn new(placement: Placement) -> Self {
        Self::of(2 << 20, placement)
    }

    /// An object of `kind` with a tail of `len`, every word but its header
    /// fixnum 0, allocated by mutator `m`, where the heap's placement puts
    /// it.
    fn alloc_by(&self, m: usize, kind: &KindLayout, len: usize) -> Word {
        let n = self.allocated[m].get();
        self.allocated[m].set(n + 1);
        let old =
            self.placement == Placement::Mixed && kind.id != Ephemeron::LAYOUT.id && n % 2 == 1;
        self.alloc_in(m, kind, len, old)
    }

    /// An object of `kind` with a tail of `len` allocated by mutator `m`,
    /// old (in the non-moving space) or not.
    fn alloc_in(&self, m: usize, kind: &KindLayout, len: usize, old: bool) -> Word {
        let bytes = kind.size_for(len).unwrap();
        let spaces = self.gc.spaces();
        let (buf, l) = self.local(m);
        let p = if old && bytes <= SMALL_MAX {
            spaces.alloc_old(l, bytes)
        } else if bytes > MEDIUM_MAX {
            spaces.alloc_slow(buf, l, bytes)
        } else {
            spaces.alloc_small(buf, l, bytes)
        };
        self.init(p, kind, len)
    }

    /// An object of `kind` with a tail of `len` in the immortal space.
    fn alloc_immortal(&self, kind: &KindLayout, len: usize) -> Word {
        let p = self.gc.spaces().alloc_immortal(kind.size_for(len).unwrap());
        self.init(p, kind, len)
    }

    /// The new object of `kind` with a tail of `len` at `p`, initialized,
    /// as a word. A procedure's word 0 is fixnum 0 until its maker writes
    /// its descriptor ([`Self::procedure`]).
    fn init(&self, p: std::ptr::NonNull<u8>, kind: &KindLayout, len: usize) -> Word {
        let spaces = self.gc.spaces();
        if kind.id == Pair::LAYOUT.id {
            // SAFETY: 16 new bytes of the spaces' data, unread.
            unsafe { init_pair(p, fixnum(0), fixnum(0)) };
        } else if kind.id == Proc::LAYOUT.id {
            // SAFETY: the object's new bytes of the spaces' data, unread.
            unsafe { init_proc(p, fixnum(0), len) };
        } else {
            // SAFETY: the object's new bytes of the spaces' data, unread.
            unsafe { init_headered(p, kind.id, len) };
        }
        spaces.regions().stamped(Word::from_raw(
            p.addr().get() as u64 | u64::from(kind.tag.bits()),
        ))
    }

    fn alloc(&self, kind: &KindLayout, len: usize) -> Word {
        self.alloc_by(0, kind, len)
    }

    /// A descriptor of no constants whose procedures have `nfree` free
    /// variables (5c.4, #1055).
    fn descriptor(&self, nfree: u16) -> Word {
        let d = self.alloc(&CodeDesc::LAYOUT, 0);
        self.set(
            d,
            std::mem::offset_of!(CodeDesc, meta) / 8,
            proc_meta(nfree),
        );
        d
    }

    /// A procedure of `code`, a descriptor counting `nfree`, its free
    /// variables fixnum 0.
    fn procedure(&self, code: Word, nfree: usize) -> Word {
        let f = self.alloc(&Proc::LAYOUT, nfree);
        self.set(f, 0, code);
        f
    }

    fn pair(&self, car: Word, cdr: Word) -> Word {
        let p = self.alloc(&Pair::LAYOUT, 0);
        self.set(p, 0, car);
        self.set(p, 1, cdr);
        p
    }

    fn ephemeron(&self, key: Word, datum: Word) -> Word {
        let e = self.alloc(&Ephemeron::LAYOUT, 0);
        self.set(e, 1, key);
        self.set(e, 2, datum);
        e
    }

    /// A host object owning a new payload that holds `words`.
    fn host(&mut self, words: Vec<Word>) -> (Word, u32) {
        let h = self.alloc(&HostHandle::LAYOUT, 0);
        let (id, word) = self.hosts.add(h, words);
        self.set(h, 1, word);
        (h, id.index())
    }

    fn slot_at(object: Word, k: usize) -> Address {
        Address::new(start_of(object).get() + 8 * k)
    }

    fn set(&self, object: Word, k: usize, value: Word) {
        let regions = self.gc.spaces().regions();
        regions.slot(Self::slot_at(object, k)).store(value);
    }

    fn get(&self, object: Word, k: usize) -> Word {
        let regions = self.gc.spaces().regions();
        regions.slot(Self::slot_at(object, k)).load()
    }

    fn committed(&self) -> u32 {
        self.gc.spaces().pool().committed_blocks()
    }

    /// A collection from `roots`, lent by one provider, with both buffers
    /// and the payload table lent; the outcome is checked against the
    /// collector's declarations on the way out.
    fn collect(&mut self, roots: &[Word]) -> Outcome {
        let provider = Words(roots.to_vec());
        let lent: [&dyn RootProvider<TestModel>; 1] = [&provider];
        let set = RootSet::default();
        let view = Roots::new(&lent, &set);
        let dropped = self.hosts.dropped;
        // The verifier, clean before the collection (5a.9) ...
        let hosts: &dyn HostTable<TestModel> = &self.hosts;
        let before = verify_with_hosts(
            self.gc.spaces(),
            &view,
            VerifyPhase::BeforeMajor,
            Some(hosts),
        );
        assert!(before.is_clean(), "verify before: {:?}", before.violations);
        let mut weak = self.weak.lend_hosts(&mut self.hosts);
        let outcome = self.gc.collect(&mut self.mutators, &view, &mut weak);
        self.weak.take_back(weak);
        // Clause 1: §9.9's steps, every one, in order.
        // Held to §9.9's numbers, not to `STEPS`, which a reorder would
        // move with it.
        let numbers: Vec<u8> = outcome.steps.iter().map(|&s| s as u8).collect();
        assert_eq!(numbers, SECTION_9_9, "the epilogue's order");
        // Clause 4: nothing finalized inside the collection.
        assert_eq!(self.hosts.dropped, dropped, "a payload dropped in collect");
        // The collector does what it declares: a suite heap is one whose
        // every word validates, with a table lent.
        assert_eq!(outcome.complete, C::COMPLETES, "completeness as declared");
        // ... and after it, its marks, `END` bits and live counts too, for
        // a collector that marks.
        let phase = if C::MARKS {
            VerifyPhase::AfterMajor
        } else {
            VerifyPhase::BeforeMajor
        };
        let hosts: &dyn HostTable<TestModel> = &self.hosts;
        let after = verify_with_hosts(self.gc.spaces(), &view, phase, Some(hosts));
        assert!(after.is_clean(), "verify after: {:?}", after.violations);
        // Fewer after: a broken ephemeron no longer reaches its key, which
        // the walk before took as strong.
        assert!(
            after.objects <= before.objects,
            "the verifier reached more after"
        );
        outcome
    }
}

// --- The graph the entries build, and what a collection must keep. ---

/// A small generator, with no dependency.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) % n
    }
}

/// An object of a generated graph, and the edges it was given.
#[derive(Clone, Debug)]
enum Node {
    /// A pair, vector, cell, continuation, descriptor or procedure: the
    /// value slots, by word index, and the node each holds, if any.
    Strong(Vec<(usize, Option<usize>)>),
    /// An ephemeron: its key node (none: an immediate key) and its datum.
    Ephemeron {
        key: Option<usize>,
        datum: Option<usize>,
    },
    /// A host object: its payload's slot in the table, and the nodes the
    /// payload holds.
    Host { slot: u32, holds: Vec<usize> },
    /// A string: no value slots.
    Leaf,
    /// A string in the immortal space: live whatever reaches it (5c.1).
    Immortal,
}

/// A graph built in a heap: its nodes' words, their edges, its roots, and
/// the nodes registered for finalization, by id.
struct Graph {
    words: Vec<Word>,
    nodes: Vec<Node>,
    roots: Vec<usize>,
    finals: Vec<(usize, u32)>,
}

/// What a complete collection of a graph does: which nodes it keeps, which
/// ephemerons it breaks, which payloads and finalization ids it queues.
#[derive(Debug, PartialEq, Eq)]
struct Expected {
    reached: Vec<bool>,
    broken: Vec<usize>,
    hosts_queued: Vec<u32>,
    finals_queued: Vec<u32>,
}

/// The lengths of a random graph's large vectors: of one page, of two, and
/// of a block and a page.
const LARGE_SLOTS: [usize; 3] = [1024, 2048, BLOCK / 8 + 1];

impl Graph {
    /// A random graph of `n` nodes over every kind the suite builds.
    fn build<C: UnderTest>(heap: &mut Heap<C>, rng: &mut Lcg, n: usize) -> Self {
        let mut words = Vec::with_capacity(n);
        let mut shapes = Vec::with_capacity(n);
        // A mixed heap's graphs have immortal leaves too.
        let kinds = if heap.placement == Placement::Mixed {
            10
        } else {
            9
        };
        while words.len() < n {
            let (word, shape) = match rng.below(kinds) {
                0 | 1 => (heap.alloc(&Pair::LAYOUT, 0), 0),
                // One vector in eight is a large object (5d.1, #1056), with
                // an edge in its first slot, one inside and its last.
                2 if rng.below(8) == 0 => {
                    let len = LARGE_SLOTS[rng.below(LARGE_SLOTS.len() as u64) as usize];
                    (heap.alloc(&Vector::LAYOUT, len), 1000 + len)
                }
                2 => {
                    let len = rng.below(4) as usize;
                    (heap.alloc(&Vector::LAYOUT, len), 1 + len)
                }
                3 => (heap.alloc(&Cell::LAYOUT, 0), 10),
                4 => {
                    let len = 1 + rng.below(3) as usize;
                    (heap.alloc(&Cont::LAYOUT, len), 20 + len)
                }
                5 => (heap.alloc(&Ephemeron::LAYOUT, 0), 30),
                6 => (heap.alloc(&HostHandle::LAYOUT, 0), 40),
                7 => (heap.alloc(&Str::LAYOUT, 3), 50),
                // A descriptor, then a procedure of it, whose length the
                // descriptor counts (5c.4, #1055); a pair where only one
                // node is left to draw.
                8 if words.len() + 2 <= n => {
                    let nfree = rng.below(4) as u16;
                    let code = heap.descriptor(nfree);
                    words.push(code);
                    shapes.push(70);
                    let nfree = usize::from(nfree);
                    (heap.procedure(code, nfree), 80 + nfree)
                }
                8 => (heap.alloc(&Pair::LAYOUT, 0), 0),
                _ => (heap.alloc_immortal(&Str::LAYOUT, 3), 60),
            };
            words.push(word);
            shapes.push(shape);
        }
        let pick = |rng: &mut Lcg| (rng.below(4) != 0).then(|| rng.below(n as u64) as usize);
        let mut nodes = Vec::with_capacity(n);
        for (i, &shape) in shapes.iter().enumerate() {
            let w = words[i];
            let node = match shape {
                30 => {
                    let key = pick(rng);
                    let datum = pick(rng);
                    let value = |o: Option<usize>| o.map_or(fixnum(i as u64), |j| words[j]);
                    heap.set(w, 1, value(key));
                    heap.set(w, 2, value(datum));
                    Node::Ephemeron { key, datum }
                }
                40 => {
                    let holds: Vec<usize> = (0..rng.below(3))
                        .map(|_| rng.below(n as u64) as usize)
                        .collect();
                    let (id, word) = heap.hosts.add(w, holds.iter().map(|&j| words[j]).collect());
                    heap.set(w, 1, word);
                    Node::Host {
                        slot: id.index(),
                        holds,
                    }
                }
                50 => Node::Leaf,
                60 => Node::Immortal,
                // A descriptor of no constants: no value slot.
                70 => Node::Strong(Vec::new()),
                // A procedure: its descriptor, drawn just before it, at
                // word 0, then its free variables.
                s if (80..1000).contains(&s) => {
                    let mut edges = vec![(0, Some(i - 1))];
                    for k in 1..=s - 80 {
                        let to = pick(rng);
                        heap.set(w, k, to.map_or(fixnum(k as u64), |j| words[j]));
                        edges.push((k, to));
                    }
                    Node::Strong(edges)
                }
                _ => {
                    // A pair's slots are words 0 and 1; a headered kind's
                    // start after its header.
                    let slots: Vec<usize> = match shape {
                        0 => vec![0, 1],
                        10 => vec![1],
                        s if s > 1000 => vec![1, (s - 1000) / 2, s - 1000],
                        s if s > 20 => (1..=s - 20).collect(),
                        s => (1..s).collect(),
                    };
                    let edges = slots
                        .into_iter()
                        .map(|k| {
                            let to = pick(rng);
                            heap.set(w, k, to.map_or(fixnum(k as u64), |j| words[j]));
                            (k, to)
                        })
                        .collect();
                    Node::Strong(edges)
                }
            };
            nodes.push(node);
        }
        let roots = (0..4 + rng.below(24))
            .map(|_| rng.below(n as u64) as usize)
            .collect();
        // About one node in four registered, under ids in no node order.
        // Odd multiplication is a bijection of u32: distinct, unordered.
        let mut finals = Vec::new();
        for i in 0..n {
            if rng.below(4) == 0 {
                finals.push((i, (i as u32).wrapping_mul(2_654_435_761)));
            }
        }
        for &(i, id) in &finals {
            heap.weak.finals.register(words[i], FinalKind::Port, id);
        }
        Self {
            words,
            nodes,
            roots,
            finals,
        }
    }

    /// A search from the roots over the strong edges, then every
    /// ephemeron whose key it reached and every payload whose owner it
    /// reached, in rounds until a round adds nothing. Naive on purpose: it
    /// shares nothing with any collector under test.
    fn expect(&self, roots: &[usize], gone: &Gone) -> Expected {
        let n = self.nodes.len();
        // An immortal node is kept whatever reaches it.
        let mut reached: Vec<bool> = self
            .nodes
            .iter()
            .map(|node| matches!(node, Node::Immortal))
            .collect();
        let mut work = roots.to_vec();
        loop {
            while let Some(i) = work.pop() {
                if std::mem::replace(&mut reached[i], true) {
                    continue;
                }
                match &self.nodes[i] {
                    Node::Strong(edges) => work.extend(edges.iter().filter_map(|e| e.1)),
                    Node::Host { holds, .. } if !gone.weak[i] => work.extend(holds),
                    Node::Host { .. } | Node::Ephemeron { .. } | Node::Leaf | Node::Immortal => {}
                }
            }
            for (i, node) in self.nodes.iter().enumerate() {
                if let Node::Ephemeron {
                    key,
                    datum: Some(d),
                } = node
                    && reached[i]
                    && !gone.weak[i]
                    && key.is_none_or(|k| reached[k])
                    && !reached[*d]
                {
                    work.push(*d);
                }
            }
            if work.is_empty() {
                break;
            }
        }
        let broken = (0..n)
            .filter(|&i| {
                matches!(self.nodes[i], Node::Ephemeron { key: Some(k), .. } if reached[i] && !reached[k] && !gone.weak[i])
            })
            .collect();
        let hosts_queued = (0..n)
            .filter_map(|i| match self.nodes[i] {
                Node::Host { slot, .. } if !reached[i] && !gone.weak[i] => Some(slot),
                _ => None,
            })
            .collect();
        let mut finals_queued: Vec<u32> = self
            .finals
            .iter()
            .filter(|&&(i, _)| !reached[i] && !gone.finalized[i])
            .map(|&(_, id)| id)
            .collect();
        finals_queued.sort_unstable();
        Expected {
            reached,
            broken,
            hosts_queued,
            finals_queued,
        }
    }

    /// What node `i`'s slots hold now: its value slots, an ephemeron's
    /// key and datum, a host object's host word.
    fn slots_of<C: UnderTest>(&self, heap: &Heap<C>, i: usize) -> Vec<Word> {
        let w = self.words[i];
        match &self.nodes[i] {
            Node::Strong(edges) => edges.iter().map(|&(k, _)| heap.get(w, k)).collect(),
            Node::Ephemeron { .. } => vec![heap.get(w, 1), heap.get(w, 2)],
            Node::Host { .. } => vec![heap.get(w, 1)],
            Node::Leaf | Node::Immortal => vec![],
        }
    }

    /// The words of `nodes`.
    fn words_of(&self, nodes: &[usize]) -> Vec<Word> {
        nodes.iter().map(|&i| self.words[i]).collect()
    }
}

/// What earlier collections of a graph did that stays done: the
/// ephemerons they broke and the owners whose payload they queued
/// (`weak`), and the nodes whose finalization they queued (`finalized`).
struct Gone {
    weak: Vec<bool>,
    finalized: Vec<bool>,
}

/// Collect `graph` from `roots`, and check soundness, and completeness
/// where the collection reports it; `gone` marks the nodes an earlier
/// collection already broke or queued, which stay so, and gains what this
/// one broke or queued, for the next round.
fn collect_and_check<C: UnderTest>(
    heap: &mut Heap<C>,
    graph: &Graph,
    roots: &[usize],
    gone: &mut Gone,
    what: &str,
) {
    let want = graph.expect(roots, gone);
    // Each reached node's words before, to hold the survivors to them.
    let before: Vec<Vec<Word>> = (0..graph.nodes.len())
        .map(|i| graph.slots_of(heap, i))
        .collect();
    let outcome = heap.collect(&graph.words_of(roots));
    let kept: Vec<bool> = graph.words.iter().map(|&w| heap.gc.kept(w)).collect();
    let broken: Vec<usize> = (0..graph.nodes.len())
        .filter(|&i| {
            matches!(graph.nodes[i], Node::Ephemeron { .. })
                && want.reached[i]
                && heap.get(graph.words[i], 1) == BWP
                && !gone.weak[i]
        })
        .collect();
    let hosts_queued: Vec<u32> = (0..graph.nodes.len())
        .filter_map(|i| match graph.nodes[i] {
            Node::Host { slot, .. } if !gone.weak[i] && heap.hosts.queued(slot) => Some(slot),
            _ => None,
        })
        .collect();
    let drained: Vec<(FinalKind, u32)> = heap.weak.finals.drain();
    let mut payloads: Vec<u32> = drained
        .iter()
        .filter(|d| d.0 == FinalKind::HostPayload)
        .map(|d| d.1)
        .collect();
    let finals_queued: Vec<u32> = drained
        .iter()
        .filter(|d| d.0 == FinalKind::Port)
        .map(|d| d.1)
        .collect();
    // The drain answers in id order (§14's `drain`).
    assert!(
        drained.is_sorted_by_key(|&(k, id)| (id, k)),
        "{what}: drain order"
    );

    // Soundness, of every collector.
    for (i, &r) in want.reached.iter().enumerate() {
        if r {
            assert!(kept[i], "{what}: reached node {i} freed");
            if !broken.contains(&i) {
                let now = graph.slots_of(heap, i);
                assert_eq!(now, before[i], "{what}: survivor {i}'s words changed");
            }
        }
    }
    for &i in &broken {
        assert!(
            want.broken.contains(&i),
            "{what}: live-key ephemeron {i} broken"
        );
        assert_eq!(
            heap.get(graph.words[i], 2),
            BWP,
            "{what}: {i}'s datum not broken"
        );
    }
    for slot in &hosts_queued {
        assert!(
            want.hosts_queued.contains(slot),
            "{what}: live owner's payload {slot} queued"
        );
    }
    for id in &finals_queued {
        assert!(
            want.finals_queued.contains(id),
            "{what}: live object {id} queued"
        );
    }
    payloads.sort_unstable();
    assert_eq!(
        payloads, hosts_queued,
        "{what}: queued payloads join the drain"
    );

    // Completeness, of a collection that reports it.
    if outcome.complete {
        assert_eq!(kept, want.reached, "{what}: kept set");
        assert_eq!(broken, want.broken, "{what}: broken set");
        assert_eq!(hosts_queued, want.hosts_queued, "{what}: queued payloads");
        assert_eq!(finals_queued, want.finals_queued, "{what}: queued finals");
    }
    // What was broken or queued stays so: the next round's search skips it.
    for &i in &broken {
        gone.weak[i] = true;
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if let Node::Host { slot, .. } = node
            && hosts_queued.contains(slot)
        {
            gone.weak[i] = true;
        }
    }
    for &(i, id) in &graph.finals {
        if finals_queued.contains(&id) {
            gone.finalized[i] = true;
        }
    }
    heap.hosts.drain(&payloads);
}

// --- The entries. ---

/// Random graphs over every kind, collected three times from roots that
/// shrink: what each collection keeps, breaks and queues is what the
/// search says, and never less (soundness), whatever the collector.
pub(crate) fn random_graphs<C: UnderTest>(placement: Placement) {
    let graphs = if cfg!(miri) { 2 } else { 40 };
    let n = if cfg!(miri) { 40 } else { 300 };
    for g in 0..graphs {
        let mut heap = Heap::<C>::new(placement);
        let mut rng = Lcg(g * 7919 + 1);
        let graph = Graph::build(&mut heap, &mut rng, n);
        let mut gone = Gone {
            weak: vec![false; n],
            finalized: vec![false; n],
        };
        let mut roots = graph.roots.clone();
        for round in 0..3 {
            collect_and_check(
                &mut heap,
                &graph,
                &roots,
                &mut gone,
                &format!("graph {g}, round {round}"),
            );
            roots.truncate(roots.len().saturating_sub(1));
        }
    }
}

/// Allocation and tracing: a list through every value kind survives a
/// collection with its words, and what was garbage is allocated again in
/// the blocks it held, not in new ones, by a collector that completes
/// (after a check build's quarantine).
pub(crate) fn allocation_and_tracing<C: UnderTest>(placement: Placement) {
    let mut heap = Heap::<C>::new(placement);
    let cell = heap.alloc(&Cell::LAYOUT, 0);
    let vector = heap.alloc(&Vector::LAYOUT, 2);
    let cont = heap.alloc(&Cont::LAYOUT, 1);
    let string = heap.alloc(&Str::LAYOUT, 5);
    heap.set(cell, 1, vector);
    heap.set(vector, 1, cont);
    heap.set(vector, 2, fixnum(9));
    heap.set(cont, 1, string);
    let root = heap.pair(cell, fixnum(0));
    // A block's worth of garbage pairs, and some more.
    let per_block = GRANULES_PER_BLOCK;
    let blocks = if cfg!(miri) { 2 } else { 6 };
    for k in 0..per_block * blocks {
        heap.pair(fixnum(k as u64), fixnum(0));
    }
    let committed = heap.committed();
    heap.collect(&[root]);
    // A check build's quarantine holds what a collection freed for two
    // more (5b.1, #1054): reuse comes after them.
    if cfg!(any(debug_assertions, feature = "gc-check")) {
        heap.collect(&[root]);
        heap.collect(&[root]);
    }
    for w in [root, cell, vector, cont, string] {
        assert!(heap.gc.kept(w), "{w:?} freed");
    }
    assert_eq!(heap.get(root, 0), cell);
    assert_eq!(heap.get(cell, 1), vector);
    assert_eq!(
        (heap.get(vector, 1), heap.get(vector, 2)),
        (cont, fixnum(9))
    );
    assert_eq!(heap.get(cont, 1), string);
    for k in 0..per_block * blocks {
        heap.pair(fixnum(k as u64), fixnum(0));
    }
    if C::COMPLETES {
        assert!(
            heap.committed() <= committed + 1,
            "{} from {committed}",
            heap.committed()
        );
    }
    // The survivors kept their words through the allocation.
    assert_eq!(heap.get(cont, 1), string);
}

/// Large objects (5d.1, #1056): one is kept with its words where something
/// holds it, with what its first and last slots hold; its garbage's pages
/// are allocated again, by a collector that completes (after a check
/// build's quarantine); and one is an ephemeron's key and datum as any
/// object is.
pub(crate) fn large_objects<C: UnderTest>(placement: Placement) {
    let mut heap = Heap::<C>::new(placement);
    // Under Miri, which walks every word, one dead object of two pages.
    let (len, rounds) = if cfg!(miri) {
        (2100, 1)
    } else {
        (BLOCK / 8 + 1, 4)
    };
    let (first, last) = (
        heap.pair(fixnum(1), fixnum(2)),
        heap.pair(fixnum(3), fixnum(4)),
    );
    let live = heap.alloc(&Vector::LAYOUT, len);
    heap.set(live, 1, first);
    heap.set(live, len, last);
    let string = heap.alloc(&Str::LAYOUT, 2100);
    let datum = heap.alloc(&Vector::LAYOUT, 1024);
    let kept = heap.ephemeron(live, datum);
    let (dead_key, dead_datum) = (
        heap.alloc(&Vector::LAYOUT, 1024),
        heap.alloc(&Vector::LAYOUT, 1024),
    );
    let broken = heap.ephemeron(dead_key, dead_datum);
    let inner = heap.pair(kept, broken);
    let root = heap.pair(live, heap.pair(string, inner));
    for _ in 0..rounds {
        heap.alloc(&Vector::LAYOUT, len);
    }
    let committed = heap.committed();
    heap.collect(&[root]);
    if cfg!(any(debug_assertions, feature = "gc-check")) {
        heap.collect(&[root]);
        heap.collect(&[root]);
    }
    for w in [live, first, last, string, datum, kept] {
        assert!(heap.gc.kept(w), "{w:?} freed");
    }
    assert_eq!((heap.get(live, 1), heap.get(live, len)), (first, last));
    assert_eq!(heap.get(live, len / 2), fixnum(0));
    assert_eq!((heap.get(kept, 1), heap.get(kept, 2)), (live, datum));
    if C::COMPLETES {
        assert_eq!((heap.get(broken, 1), heap.get(broken, 2)), (BWP, BWP));
        assert_eq!(heap.gc.spaces().large().objects, 3);
    }
    for _ in 0..rounds {
        heap.alloc(&Vector::LAYOUT, len);
    }
    if C::COMPLETES {
        assert_eq!(heap.committed(), committed, "the garbage's pages reused");
    }
    assert_eq!((heap.get(live, 1), heap.get(live, len)), (first, last));
}

/// A live-key ephemeron is never broken, and its datum lives; a dead-key
/// one is broken after a complete collection, its datum too, even where the
/// datum refers to its own key.
pub(crate) fn ephemerons_live_and_dead<C: UnderTest>(placement: Placement) {
    let mut heap = Heap::<C>::new(placement);
    let key = heap.pair(fixnum(1), fixnum(0));
    let datum = heap.pair(fixnum(2), fixnum(0));
    let live = heap.ephemeron(key, datum);
    let dead_key = heap.pair(fixnum(3), fixnum(0));
    // The datum holds the key: a strong edge from datum to key must not
    // keep the key alive through the ephemeron.
    let dead_datum = heap.pair(dead_key, fixnum(0));
    let dead = heap.ephemeron(dead_key, dead_datum);
    heap.collect(&[key, live, dead]);
    assert!(heap.gc.kept(datum));
    assert_eq!((heap.get(live, 1), heap.get(live, 2)), (key, datum));
    if C::COMPLETES {
        assert_eq!((heap.get(dead, 1), heap.get(dead, 2)), (BWP, BWP));
        assert!(!heap.gc.kept(dead_key) && !heap.gc.kept(dead_datum));
    } else {
        assert_eq!(
            (heap.get(dead, 1), heap.get(dead, 2)),
            (dead_key, dead_datum)
        );
    }
}

/// The heap's names, one of each spelling: a table that keeps none of them,
/// as core's intern table does.
#[derive(Default)]
struct Names(Vec<(u64, Word)>);

impl Names {
    /// The name spelled `spelling`: the one held, or a new one.
    fn intern<C: UnderTest>(&mut self, heap: &Heap<C>, spelling: u64) -> Word {
        if let Some(&(_, name)) = self.0.iter().find(|&&(s, _)| s == spelling) {
            return name;
        }
        let name = heap.alloc(&Name::LAYOUT, 0);
        heap.set(name, 1, Word::from_raw(spelling));
        self.0.push((spelling, name));
        name
    }

    /// Forget the names the last collection did not keep.
    fn prune<C: UnderTest>(&mut self, heap: &Heap<C>) {
        self.0.retain(|&(_, name)| heap.gc.kept(name));
    }
}

/// Canonicality (§9.5; 5c.12, #1055): an ephemeron never breaks for a key
/// that can be made again as the same object. A name only an ephemeron
/// reaches is kept with its datum, so that the name interned again after
/// the collection, by a table that holds none of its names, is the key; so
/// is one the datum reaches too. A key of the immortal space, as a syntax
/// marker is, never breaks either. What nothing can make again does, a cell
/// here, and a name nothing at all reaches is dropped.
pub(crate) fn canonical_keys<C: UnderTest>(placement: Placement) {
    let mut heap = Heap::<C>::new(placement);
    let mut names = Names::default();
    // Two of each, which the mixed placement puts one in each space.
    let mut held = Vec::new();
    for spelling in 1..=4 {
        let name = names.intern(&heap, spelling);
        let within = if spelling > 2 { name } else { fixnum(0) };
        let datum = heap.pair(within, fixnum(spelling));
        held.push((spelling, heap.ephemeron(name, datum), datum));
    }
    let dropped = names.intern(&heap, 5);
    let marker = heap.alloc_immortal(&Cell::LAYOUT, 0);
    let by_marker = heap.pair(fixnum(6), fixnum(0));
    let never = heap.ephemeron(marker, by_marker);
    let cell = heap.alloc(&Cell::LAYOUT, 0);
    let by_cell = heap.pair(cell, fixnum(0));
    let broken = heap.ephemeron(cell, by_cell);

    let mut roots: Vec<Word> = held.iter().map(|&(_, e, _)| e).collect();
    roots.extend([never, broken]);
    // Twice: what the first kept is as reachable as it was.
    for _ in 0..2 {
        heap.collect(&roots);
        if C::COMPLETES {
            assert!(!heap.gc.kept(dropped), "a name nothing reaches");
            assert_eq!((heap.get(broken, 1), heap.get(broken, 2)), (BWP, BWP));
        }
        names.prune(&heap);
        for &(spelling, e, datum) in &held {
            assert_eq!(heap.get(e, 1), names.intern(&heap, spelling), "{spelling}");
            assert_eq!(heap.get(e, 2), datum, "{spelling}");
            assert!(heap.gc.kept(datum), "{spelling}");
        }
        assert_eq!(
            (heap.get(never, 1), heap.get(never, 2)),
            (marker, by_marker)
        );
        assert!(heap.gc.kept(by_marker));
    }
}

/// A chain of 16 K ephemerons, each keyed on the last one's datum, met in
/// either order: every key is reached and none is broken, and a collector
/// that claims linear work does it in at most two looks per ephemeron. A
/// round-based one's count passes n²/8 in one of the orders, so the count
/// tells the two apart.
pub(crate) fn ephemeron_chain<C: UnderTest>(placement: Placement) {
    let n = if cfg!(miri) { 100 } else { 16 * 1024 };
    let mut worst = 0;
    for reverse in [false, true] {
        let mut heap = Heap::<C>::of(8 << 20, placement);
        let keys: Vec<Word> = (0..=n)
            .map(|i| heap.pair(fixnum(i as u64), fixnum(0)))
            .collect();
        let es: Vec<Word> = (0..n)
            .map(|i| heap.ephemeron(keys[i], keys[i + 1]))
            .collect();
        let mut list = fixnum(0);
        let order: Vec<usize> = if reverse {
            (0..n).collect()
        } else {
            (0..n).rev().collect()
        };
        for &i in &order {
            list = heap.pair(es[i], list);
        }
        let outcome = heap.collect(&[keys[0], list]);
        assert!(keys.iter().all(|&k| heap.gc.kept(k)), "reverse {reverse}");
        assert!(
            es.iter().all(|&e| heap.get(e, 1) != BWP),
            "reverse {reverse}"
        );
        if let Some(work) = outcome.ephemeron_work {
            if C::LINEAR {
                assert!(work <= 2 * n as u64, "reverse {reverse}: {work} looks");
            }
            worst = worst.max(work);
        }
    }
    if !C::LINEAR && worst > 0 {
        assert!(worst >= (n * n / 8) as u64, "{worst} looks");
    }
}

/// Host payloads: a reached owner's payload is traced, and what it holds
/// lives, through a chain of owners only a payload reaches; an unreached
/// owner's payload is queued, joins the registry's queue, and is not
/// dropped inside the collection.
pub(crate) fn host_payloads<C: UnderTest>(placement: Placement) {
    let mut heap = Heap::<C>::new(placement);
    let leaf = heap.pair(fixnum(7), fixnum(0));
    let (inner, inner_slot) = heap.host(vec![leaf]);
    let (outer, outer_slot) = heap.host(vec![inner]);
    let held = heap.pair(fixnum(8), fixnum(0));
    let (lost, lost_slot) = heap.host(vec![held]);
    // An ephemeron keyed on what only a payload holds: the one fixpoint
    // resolves both kinds in either order.
    let datum = heap.pair(fixnum(9), fixnum(0));
    let e = heap.ephemeron(leaf, datum);
    heap.collect(&[outer, e]);
    for w in [outer, inner, leaf, datum] {
        assert!(heap.gc.kept(w), "{w:?} freed");
    }
    assert_eq!(heap.get(e, 2), datum);
    assert!(!heap.hosts.queued(outer_slot) && !heap.hosts.queued(inner_slot));
    let drained = heap.weak.finals.drain();
    if C::COMPLETES {
        assert!(heap.hosts.queued(lost_slot));
        // Once by the collection, and once by each of the verifier's walks,
        // before and after it.
        assert!(heap.hosts.traces(outer_slot) == 3 && heap.hosts.traces(inner_slot) == 3);
        assert_eq!(drained, [(FinalKind::HostPayload, lost_slot)]);
        assert!(!heap.gc.kept(lost) && !heap.gc.kept(held));
    } else {
        assert!(drained.is_empty());
    }
}

/// Finalization: the drain answers the dead in id order, whatever order
/// they were registered in, and only after the collection; teardown's
/// `drain_all` answers the rest, each id once between the two.
pub(crate) fn finalization_drain<C: UnderTest>(placement: Placement) {
    let mut heap = Heap::<C>::new(placement);
    let ids = [40u32, 7, 23, 3, 31, 12];
    let objects: Vec<Word> = ids
        .iter()
        .map(|&id| heap.pair(fixnum(u64::from(id)), fixnum(0)))
        .collect();
    for (&w, &id) in objects.iter().zip(&ids) {
        heap.weak.finals.register(w, FinalKind::Port, id);
    }
    // The even-indexed objects live.
    let live: Vec<Word> = objects.iter().step_by(2).copied().collect();
    heap.collect(&live);
    // Queued, not drained, by the collection.
    let queued = heap.weak.finals.counts().queued;
    let drained: Vec<u32> = heap.weak.finals.drain().into_iter().map(|d| d.1).collect();
    assert_eq!(drained.len(), queued);
    if C::COMPLETES {
        assert_eq!(drained, [3, 7, 12]);
    }
    let rest: Vec<u32> = heap
        .weak
        .finals
        .drain_all()
        .into_iter()
        .map(|d| d.1)
        .collect();
    assert!(rest.is_sorted());
    let mut all: Vec<u32> = drained.iter().chain(&rest).copied().collect();
    all.sort_unstable();
    let mut want = ids.to_vec();
    want.sort_unstable();
    assert_eq!(all, want);
}

/// With two mutators, a collection retires both buffers, and each
/// allocates afresh after; what each allocated lives where it is reached.
/// (Their logs join at stage 7.)
pub(crate) fn two_mutators<C: UnderTest>(placement: Placement) {
    let mut heap = Heap::<C>::new(placement);
    let a = heap.alloc_by(0, &Pair::LAYOUT, 0);
    let b = heap.alloc_by(1, &Pair::LAYOUT, 0);
    heap.set(a, 0, b);
    for m in 0..2 {
        let buf = heap.local(m).0;
        assert_ne!((buf.ap(), buf.limit()), (0, 0));
    }
    heap.collect(&[a]);
    for m in 0..2 {
        let buf = heap.local(m).0;
        assert_eq!((buf.ap(), buf.limit()), (0, 0), "a buffer not retired");
    }
    assert!(heap.gc.kept(a) && heap.gc.kept(b));
    let c = heap.alloc_by(1, &Pair::LAYOUT, 0);
    assert!(c != a && c != b);
    assert_eq!(heap.get(a, 0), b);
}

/// One test per entry, for collector `$collector` in `$placement`.
macro_rules! entries {
    // Each entry ignored under Miri, for its time there: see `suite!`.
    ($collector:ty, $placement:ident, not_on_miri, $($entry:ident),*) => {
        $(
            #[test]
            #[cfg_attr(miri, ignore = "the small placement's run covers it under Miri (5c.1, #1055)")]
            fn $entry() {
                crate::conformance::$entry::<$collector>(
                    crate::conformance::Placement::$placement,
                );
            }
        )*
    };
    ($collector:ty, $placement:ident, $($entry:ident),*) => {
        $(
            #[test]
            fn $entry() {
                crate::conformance::$entry::<$collector>(
                    crate::conformance::Placement::$placement,
                );
            }
        )*
    };
}

/// Instantiate every entry for one collector, in each placement: every
/// object in the small-object space, and objects in the non-moving and
/// immortal spaces too (5c.1, #1055).
macro_rules! suite {
    ($name:ident, $collector:ty) => {
        mod $name {
            use super::*;

            mod small {
                use super::*;
                entries!(
                    $collector,
                    Small,
                    random_graphs,
                    allocation_and_tracing,
                    large_objects,
                    ephemerons_live_and_dead,
                    canonical_keys,
                    ephemeron_chain,
                    host_payloads,
                    finalization_drain,
                    two_mutators
                );
            }

            mod mixed {
                use super::*;
                entries!(
                    $collector,
                    Mixed,
                    random_graphs,
                    ephemerons_live_and_dead,
                    canonical_keys,
                    host_payloads,
                    finalization_drain,
                    two_mutators
                );
                // Ignored under Miri, where the two cost 404 s of the
                // suite's 942 (5c.1, #1055): the chain is ephemerons,
                // which the mixed placement leaves in the small-object
                // space, and both run in full natively. `random_graphs`
                // stays, whose old and immortal nodes the mixed placement
                // is for. `large_objects` is ignored there too: neither
                // placement moves a large object (5d.1, #1056).
                entries!(
                    $collector,
                    Mixed,
                    not_on_miri,
                    allocation_and_tracing,
                    large_objects,
                    ephemeron_chain
                );
            }

            #[test]
            #[ignore = "stage 7: no heap runs a minor, and no payload table has `store`, before then (PRD §14; 5a.8 on #1053)"]
            fn a_young_value_stored_into_an_old_payload_survives_the_next_minor() {
                todo!("stage 7")
            }
        }
    };
}

suite!(on_mark_region, MarkRegion<TestModel>);
suite!(on_null_gc, null_gc::NullGc);
suite!(on_reference, reference::Reference);
