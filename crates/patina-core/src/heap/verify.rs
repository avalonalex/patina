//! The production heap's verifier (`PRD/GC_PRD.md` §16; GC stage 5a.9 on
//! #1053): `PATINA_GC_VERIFY=1` and `PATINA_GC_VERIFY_ROOTS=1`, and
//! `PATINA_GC_ZEAL=major`, which turns both on.
//!
//! **What it walks.** Before and after each collection, from the same
//! providers the collection is lent (the machine's and the registered ones,
//! `drive_collection`), with the heap's own roots
//! (`trace_heap_roots`): every word they report, and, under
//! `PATINA_GC_VERIFY`, every word of every arena object they reach, by the
//! marker's own object trace (`trace_children`, `trace_host`), with the
//! structures off the heap (environments, continuations, code's literals)
//! walked through a walk state of its own. That state keeps no frame
//! account, so the walk re-stamps no frame and leaves the account as the
//! marking left it (#991). `PATINA_GC_VERIFY_ROOTS` alone checks the roots
//! and the structures off the heap they reach, and traces no arena object:
//! the cheap mode.
//!
//! **What it checks.** Until #1054 nothing is in the small-object space's
//! blocks, so the checks are the arenas' (#621): each reference the walk
//! meets must name a slot of its arena that holds the object it was made
//! for ([`Verdict`]): not one past the arena's end, not one on the free
//! list, and not one freed and reused since. Before a collection that
//! finds a reference the mutator kept past its object's death. After it,
//! it finds a reference the collection's marking missed and its sweep
//! freed while something reachable still named it: an edge the marker's
//! fixpoint, link-table walk or ephemeron rule did not follow, which an
//! accessor's check would report only once the program read it, if ever.
//! The walk follows an ephemeron's key and datum both, strongly: one the
//! collection broke holds neither, and one whose key died unbroken is
//! reported. A pair, in the collector's blocks since 5b.5 (#1054), is
//! checked by its word: in the data, not poisoned, its stamp its
//! granule's. `patina_gc::verify`'s walk of the blocks themselves (start
//! granules, `END` bits, invariant W, live counts) is not run here yet; a
//! later item of #1054 joins it.
//!
//! **What it shares with the marker, and so cannot see.** It traces an
//! object by the marker's code, so a field that code omits is omitted
//! here too: the sentinels (#623) and the trace-name check guard that
//! code. A violation is a defect of the marking around the trace, or of a
//! holder outside the heap, never of the trace's own field list.
//!
//! A check build only: a plain build keeps no stamps, and its walk could
//! see only the bounds, so the variables panic there ([`GcVerify::from_env`])
//! rather than run a lane that verifies nothing.

use std::rc::Rc;

use rustc_hash::FxHashSet;

use super::check::Verdict;
use super::gc::{
    ArenaEdges, BitSet, GcSlotVisitor, RootProvider, trace_children, trace_heap_roots, trace_host,
};
use super::layouts::CoreModel;
use super::trace::Trace;
use super::walks::TreeWalks;
use super::{GC_CHECK, Heap, HostId};
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, HeapSlot, ObjectModel, RootPass, Word};

/// Which verifications a controller runs around each collection.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GcVerify {
    /// `PATINA_GC_VERIFY`: the walk of every object the roots reach.
    pub(crate) heap: bool,
    /// `PATINA_GC_VERIFY_ROOTS`: the roots' words, and those of the
    /// structures off the heap they reach.
    pub(crate) roots: bool,
}

impl GcVerify {
    /// No verification: the default, and every test's that names none.
    pub(crate) const OFF: Self = Self {
        heap: false,
        roots: false,
    };

    /// Both: what `PATINA_GC_ZEAL=major` runs (Q-Z1 (b) on #1053).
    pub(crate) const ALL: Self = Self {
        heap: true,
        roots: true,
    };

    /// Whether anything is verified.
    pub(crate) fn is_on(self) -> bool {
        self.heap || self.roots
    }

    /// The two of them together.
    pub(crate) fn union(self, other: Self) -> Self {
        Self {
            heap: self.heap || other.heap,
            roots: self.roots || other.roots,
        }
    }

    /// The verifications the environment asks for: each variable takes
    /// `1`, or `0`, empty or unset for none. Any other value panics, as an
    /// unknown `PATINA_GC_ZEAL` does, and so does either variable set in a
    /// build without the stale-reference checks ([`require_checks`]).
    pub(crate) fn from_env() -> Self {
        let verify = Self {
            heap: switch("PATINA_GC_VERIFY"),
            roots: switch("PATINA_GC_VERIFY_ROOTS"),
        };
        if verify.is_on() {
            require_checks("PATINA_GC_VERIFY");
        }
        verify
    }
}

/// One verification variable's value: `1` on; `0`, empty or unset off.
fn switch(name: &str) -> bool {
    match std::env::var(name).as_deref() {
        Ok("1") => true,
        Ok("" | "0") | Err(std::env::VarError::NotPresent) => false,
        Ok(other) => panic!("{name}={other}: the values are `1` (on) and `0` or unset (off)"),
        Err(std::env::VarError::NotUnicode(other)) => panic!(
            "{name}={}: the values are `1` (on) and `0` or unset (off)",
            other.to_string_lossy()
        ),
    }
}

/// Panic unless this build keeps the stale-reference stamps (#621), which
/// are all the verifier can check until #1054: `asked` names what asked.
pub(crate) fn require_checks(asked: &str) {
    if !GC_CHECK {
        panic!(
            "{asked}: the verifier reads the stale-reference checks, which this build \
             does not compile in; use a debug build, or release built with \
             `--features patina-core/gc-check`"
        );
    }
}

/// Whether `PATINA_GC_PROTECT_FREE=1` asks the heap's collector to protect
/// `PROT_NONE` every run of blocks that are all free at the end of a major
/// (5b.1, #1054; `patina_gc::Spaces::set_protect_free_runs`), so that a
/// stale reference into one faults where it is read. A check build's
/// detector, for lanes that run one interpreter a process: the zeal lane
/// (`scripts/run_gc_zeal.sh`) sets it. It takes `1`, or `0`, empty or unset
/// for off, as the verifier's variables do.
///
/// # Panics
///
/// On another value, or where it is set in a build without the checks.
pub(crate) fn protect_free_runs_from_env() -> bool {
    const NAME: &str = "PATINA_GC_PROTECT_FREE";
    let on = switch(NAME);
    if on && !GC_CHECK {
        panic!(
            "{NAME}=1: the protection of free runs is a check build's; use a debug \
             build, or release built with `--features patina-core/gc-check`"
        );
    }
    on
}

/// When a verification runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Before the collection's marking.
    Before,
    /// After its sweep, before its finish and the backend's work after it.
    After,
}

/// A reference that failed its check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Violation {
    /// Its arena.
    pub(crate) arena: &'static str,
    /// The reference.
    pub(crate) word: TaggedValue,
    /// What the stamps say of it.
    pub(crate) verdict: Verdict,
    /// The arena object whose field held it; `None` for a root, or a word
    /// of a structure off the heap.
    pub(crate) from: Option<TaggedValue>,
}

/// What one verification walked, and what it found.
#[derive(Debug, Default)]
pub(crate) struct Report {
    /// The arena objects it reached.
    pub(crate) objects: u64,
    /// The references it checked.
    pub(crate) words: u64,
    /// The checks that failed, in the order met.
    pub(crate) violations: Vec<Violation>,
}

/// Verify `heap` from `providers` and its own roots, as `verify` asks, and
/// panic with the report if a check failed. Nothing when `verify` is off.
pub(crate) fn run(
    heap: &Heap,
    providers: &[&dyn RootProvider<CoreModel>],
    verify: GcVerify,
    phase: Phase,
) {
    if !verify.is_on() {
        return;
    }
    let report = walk(heap, providers, verify.heap);
    if !report.violations.is_empty() {
        failed(phase, &report);
    }
}

/// The walk: the heap's own roots, then each provider's, then what they
/// reach. `follow` traces the arena objects reached; without it only the
/// roots' words and the structures off the heap they reach are checked.
pub(crate) fn walk(
    heap: &Heap,
    providers: &[&dyn RootProvider<CoreModel>],
    follow: bool,
) -> Report {
    let mut verifier = Verifier {
        heap,
        follow,
        pairs: FxHashSet::default(),
        strings: BitSet::new(heap.strings.len()),
        objects: BitSet::new(heap.objects.len()),
        worklist: Vec::new(),
        walks: TreeWalks::default(),
        seen_link_tables: FxHashSet::default(),
        from: None,
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        tracing: TaggedValue::DEAD_SLOT,
        report: Report::default(),
    };
    trace_heap_roots(heap, &mut verifier);
    for provider in providers {
        provider.trace_roots(RootPass::Major, &mut verifier);
    }
    verifier.drain();
    verifier.report
}

#[cold]
#[inline(never)]
fn failed(phase: Phase, report: &Report) -> ! {
    use std::fmt::Write as _;
    let when = match phase {
        Phase::Before => "before a collection",
        Phase::After => "after a collection",
    };
    let mut message = format!(
        "GC verifier, {when}: {} reference(s) failed over {} objects and {} words checked",
        report.violations.len(),
        report.objects,
        report.words
    );
    for violation in report.violations.iter().take(8) {
        let what = match violation.verdict {
            Verdict::Live => "live".to_string(),
            Verdict::Freed => "names a free slot".to_string(),
            Verdict::Reused { was, now } => {
                format!("names a slot freed and reused since (generation {was}, now {now})")
            }
            Verdict::OutOfRange => "is past its arena's end".to_string(),
        };
        let from = match violation.from {
            Some(object) => format!("a field of object {object:?}"),
            None => "a root, or a structure off the heap".to_string(),
        };
        // An object of the blocks is named by its address, which has no
        // index.
        let _ = if violation.word.is_in_blocks() {
            write!(
                message,
                "\n  {} at {:#x} {what}, held by {from}",
                violation.arena,
                Address::of_word(violation.word.to_word()).get()
            )
        } else {
            write!(
                message,
                "\n  {} slot {} {what}, held by {from}",
                violation.arena,
                violation.word.heap_index()
            )
        };
    }
    panic!("{message}")
}

/// The walk's visitor: what it has reached, what it has still to trace,
/// and what it found.
struct Verifier<'h> {
    heap: &'h Heap,
    follow: bool,
    /// The pairs reached, by address (5b.5, #1054).
    pairs: FxHashSet<usize>,
    strings: BitSet,
    objects: BitSet,
    worklist: Vec<TaggedValue>,
    /// A walk state with no frame account: it records, queues and dedups,
    /// and re-stamps nothing.
    walks: TreeWalks,
    /// The link tables traced, by `Rc` address, as the marker keeps them.
    seen_link_tables: FxHashSet<usize>,
    /// The object being traced, for a violation's report.
    from: Option<TaggedValue>,
    /// The same object, for a check build's owner check of the payloads it
    /// reports (`trace_host`).
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    tracing: TaggedValue,
    report: Report,
}

impl Verifier<'_> {
    /// Check one value: an immediate passes; a reference must name a live
    /// slot of its own generation, and is queued, if new, to be traced.
    fn check(&mut self, tv: TaggedValue) {
        let heap = self.heap;
        // A pair, a VM closure (5c.4), or a code descriptor in the
        // non-moving space (5c.3, #1055): a block object, checked by its
        // word.
        if tv.is_in_blocks() {
            self.check_pair(tv);
            return;
        }
        let (arena, len, checks, seen, leaf) = if tv.is_string() {
            (
                "string",
                heap.strings.len(),
                &heap.string_checks,
                &mut self.strings,
                true,
            )
        } else if tv.is_arena_object() {
            (
                "object",
                heap.objects.len(),
                &heap.object_checks,
                &mut self.objects,
                false,
            )
        } else {
            return;
        };
        self.report.words += 1;
        let index = tv.heap_index() as usize;
        let verdict = if index >= len {
            Verdict::OutOfRange
        } else {
            checks.verdict(tv)
        };
        if verdict != Verdict::Live {
            self.report.violations.push(Violation {
                arena,
                word: tv,
                verdict,
                from: self.from,
            });
            return;
        }
        if self.follow && seen.set(index) {
            self.report.objects += 1;
            if !leaf {
                self.worklist.push(tv);
            }
        }
    }

    /// [`Self::check`] for a pair, in the collector's blocks since 5b.5
    /// (#1054): its address must be a granule of the data, which is
    /// checked before anything is read; in a check build its car must not
    /// be `GC_POISON`, which the poisoning sweep wrote over every granule
    /// it freed (5b.1), and its stamp must be its granule's, which moves
    /// on when the pair dies, so that a stale word to a granule another
    /// pair took reads as reused. A release
    /// build tells a freed granule from a live one by neither, as it tells
    /// a freed arena slot from a live one by nothing.
    fn check_pair(&mut self, tv: TaggedValue) {
        let regions = self.heap.regions();
        let word = tv.to_word();
        let at = Address::of_word(word);
        self.report.words += 1;
        let verdict = if regions.block_of(at).is_none() || !at.is_aligned(16) {
            Verdict::OutOfRange
        } else if GC_CHECK && regions.slot(at).load() == patina_gc::GC_POISON {
            Verdict::Freed
        } else if let Some(now) = regions.stale_stamp(word) {
            Verdict::Reused {
                was: (word.raw() >> patina_gc::STAMP_SHIFT) as u16,
                now,
            }
        } else {
            Verdict::Live
        };
        if verdict != Verdict::Live {
            self.report.violations.push(Violation {
                arena: if tv.is_pair() {
                    "pair"
                } else if tv.is_vector() {
                    "vector"
                } else if tv.is_closure() {
                    "closure"
                } else {
                    "block object"
                },
                word: tv,
                verdict,
                from: self.from,
            });
            return;
        }
        if self.follow && self.pairs.insert(at.get()) {
            self.report.objects += 1;
            self.worklist.push(tv);
        }
    }

    /// [`Self::check`] for a word a [`GcSlotVisitor`] report carries.
    fn check_word(&mut self, word: Word) {
        // SAFETY: the value goes only to `check`, which bounds-checks its
        // index against the arena before it reads anything, so a word no
        // heap made is reported, never read (`TaggedValue::from_word`'s
        // contract).
        self.check(unsafe { TaggedValue::from_word(word) });
    }

    /// Trace what was queued, the heap's objects and the walk state's
    /// structures, until neither has work.
    fn drain(&mut self) {
        loop {
            if let Some(tv) = self.worklist.pop() {
                self.from = Some(tv);
                let heap = self.heap;
                trace_children(self, heap, tv);
            } else {
                self.from = None;
                if !CoreModel::drain_walks(self) {
                    break;
                }
            }
        }
    }
}

impl ArenaEdges for Verifier<'_> {
    fn value(&mut self, tv: TaggedValue) {
        self.check(tv);
    }

    /// The byte account is the marker's to keep.
    fn payload(&mut self, _bytes: usize) {}

    /// A scope set's index: the scope-set table's own check (#788) keeps it.
    fn scope_set(&mut self, _index: usize) {}

    /// A document entry's index: the document tables' checks (#791) keep
    /// it.
    fn source(&mut self, _index: usize) {}

    /// A unit's link table, once a walk, as the marker traces it, but with
    /// no test switch to pass over its entries: the positive control of
    /// the walk after a collection (`SkipLinkEntries`) needs this walk to
    /// reach what that switch hides from the marker.
    fn link_table(&mut self, links: &Rc<crate::link_table::LinkTable>) {
        if self.seen_link_tables.insert(Rc::as_ptr(links) as usize) {
            links.trace(self);
        }
    }

    /// Both edges, strongly: a broken ephemeron holds neither, and one the
    /// collection should have broken holds a reference to a freed key.
    fn ephemeron_pair(&mut self, _tv: TaggedValue, pair: Option<(TaggedValue, TaggedValue)>) {
        if let Some((key, datum)) = pair {
            self.check(key);
            self.check(datum);
        }
    }

    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn set_tracing(&mut self, tv: TaggedValue) {
        self.tracing = tv;
    }

    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn tracing(&self) -> TaggedValue {
        self.tracing
    }
}

/// The verifier as a root provider sees it: every word reported is
/// checked.
// SAFETY: (1) it stores into no slot: it loads each word and checks what
// it loaded; (2) `walks` answers its own field; (3) `heap` answers the
// `&'h Heap` the walk holds, which outlives the visitor and so every
// report, which no `&mut Heap` can coexist with, and whose objects are the
// ones the reported words name: the walk is of that heap's roots.
unsafe impl GcSlotVisitor<CoreModel> for Verifier<'_> {
    fn slot(&mut self, slot: &HeapSlot) {
        self.check_word(slot.load());
    }

    fn pinned(&mut self, word: Word) {
        self.check_word(word);
    }

    fn host(&mut self, id: HostId) {
        let heap = self.heap;
        trace_host(self, heap, id);
    }

    fn ephemeron(&mut self, _ephemeron: Address, key: &HeapSlot, datum: &HeapSlot) {
        self.check_word(key.load());
        self.check_word(datum.load());
    }

    fn walks(&mut self) -> &mut TreeWalks {
        &mut self.walks
    }

    fn heap(&self) -> Option<&Heap> {
        Some(self.heap)
    }
}

// The verdicts are the stale-reference stamps', which only a check build
// keeps: a plain test build reads every reference as live.
#[cfg(test)]
#[cfg(any(debug_assertions, feature = "gc-check"))]
mod tests {
    use super::*;
    use crate::environment::Environment;
    use crate::heap::gc::{Collector, DynSlotVisitor, MarkSweepCollector, drive_collection};
    use crate::heap::walks;
    use crate::tagged_value::HeapIndex;
    use std::cell::Cell;

    /// Reports the values it holds, pinned, and the frames it holds,
    /// through core's walk, at every trace.
    #[derive(Default)]
    struct Roots {
        values: Vec<TaggedValue>,
        frames: Vec<Rc<Environment>>,
    }

    impl Roots {
        fn of(values: &[TaggedValue]) -> Self {
            Self {
                values: values.to_vec(),
                ..Self::default()
            }
        }
    }

    // SAFETY: test-only. It reports every value it holds, and each frame
    // through core's walk, and keeps nothing of the visitor.
    unsafe impl RootProvider<CoreModel> for Roots {
        fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
            for &value in &self.values {
                visitor.pinned(value.to_word());
            }
            for frame in &self.frames {
                walks::env(visitor, frame);
            }
        }
    }

    /// A pair a collection with no roots has freed.
    fn freed_pair(heap: &mut Heap) -> TaggedValue {
        let dead = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::fixnum(2));
        MarkSweepCollector::new().collect(heap, &[&Roots::default()]);
        dead
    }

    fn violation(word: TaggedValue, verdict: Verdict, from: Option<TaggedValue>) -> Violation {
        Violation {
            arena: "pair",
            word,
            verdict,
            from,
        }
    }

    /// A heap whose roots reach only live slots walks clean, and counts
    /// what it reached: a list of three pairs in a vector, and a string.
    #[test]
    fn a_heap_whose_references_are_live_walks_clean() {
        let mut heap = Heap::new();
        let list = heap.alloc_pair(TaggedValue::fixnum(3), TaggedValue::NULL);
        let list = heap.alloc_pair(TaggedValue::fixnum(2), list);
        let list = heap.alloc_pair(TaggedValue::fixnum(1), list);
        let string = heap.alloc_string("kept".to_string());
        let vector = heap.alloc_vector(vec![list, string]);
        let roots = Roots::of(&[vector]);
        let report = walk(&heap, &[&roots], true);
        assert!(report.violations.is_empty(), "{report:?}");
        assert_eq!(report.objects, 5);
        // The root, the vector's two elements, two cdrs.
        assert_eq!(report.words, 5);
        // The roots alone: the one word.
        let report = walk(&heap, &[&roots], false);
        assert_eq!((report.objects, report.words), (0, 1), "{report:?}");
        assert!(report.violations.is_empty(), "{report:?}");
    }

    /// A root naming a slot on the free list, in either mode.
    #[test]
    fn a_root_naming_a_free_slot_is_reported() {
        let mut heap = Heap::new();
        let dead = freed_pair(&mut heap);
        for follow in [true, false] {
            let report = walk(&heap, &[&Roots::of(&[dead])], follow);
            assert_eq!(
                report.violations,
                vec![violation(dead, Verdict::Freed, None)]
            );
        }
    }

    /// A root naming a slot freed and reused since: a legal value again,
    /// which only the generation tells apart.
    #[test]
    fn a_root_naming_a_reused_slot_is_reported() {
        let mut heap = Heap::new();
        let dead = freed_pair(&mut heap);
        // Past a check build's quarantine of the freed granule, then into
        // it (5b.5, #1054).
        MarkSweepCollector::new().collect(&mut heap, &[&Roots::default()]);
        MarkSweepCollector::new().collect(&mut heap, &[&Roots::default()]);
        let granule = |pair: TaggedValue| Address::of_word(pair.to_word());
        let tenant = (0..1 << 16)
            .map(|_| heap.alloc_pair(TaggedValue::fixnum(5), TaggedValue::fixnum(6)))
            .find(|&tenant| granule(tenant) == granule(dead))
            .expect("the granule is reused");
        let report = walk(&heap, &[&Roots::of(&[dead, tenant])], true);
        assert_eq!(
            report.violations,
            vec![violation(
                dead,
                Verdict::Reused {
                    was: dead.generation(),
                    now: tenant.generation()
                },
                None
            )]
        );
    }

    /// A field naming a free slot: the heap's walk reports it with its
    /// holder, and the roots' walk, which traces no object, does not.
    #[test]
    fn a_field_naming_a_free_slot_is_reported_by_the_heap_walk() {
        let mut heap = Heap::new();
        let dead = freed_pair(&mut heap);
        let holder = heap.alloc_vector(vec![TaggedValue::fixnum(0), dead]);
        let roots = Roots::of(&[holder]);
        let report = walk(&heap, &[&roots], true);
        assert_eq!(
            report.violations,
            vec![violation(dead, Verdict::Freed, Some(holder))]
        );
        assert!(walk(&heap, &[&roots], false).violations.is_empty());
    }

    /// A reference past its arena's end, reported, never read; for a pair
    /// and a vector, in the blocks since 5b.5 (#1054) and 5d.2 (#1056), an
    /// address outside their data.
    #[test]
    fn a_reference_past_its_arena_is_reported() {
        let heap = Heap::new();
        let end = heap.strings.len() as HeapIndex;
        // SAFETY: the value goes only to the verifier, which bounds-checks
        // its index before it reads anything: the case under test.
        let past = unsafe { TaggedValue::string(end + 5) };
        let below = heap.regions().data_base().get() as u64 - 64;
        // SAFETY: as `past`'s: the verifier checks the address is a
        // granule of the data before it reads anything.
        let outside = unsafe { TaggedValue::from_word(Word::from_raw(below | 0b011)) };
        let report = walk(&heap, &[&Roots::of(&[outside])], true);
        assert_eq!(
            report.violations,
            vec![violation(outside, Verdict::OutOfRange, None)]
        );
        // SAFETY: as `outside`'s.
        let vector = unsafe { TaggedValue::from_word(Word::from_raw(below | 0b100)) };
        let report = walk(&heap, &[&Roots::of(&[vector])], true);
        assert_eq!(
            report.violations,
            vec![Violation {
                arena: "vector",
                ..violation(vector, Verdict::OutOfRange, None)
            }]
        );
        let report = walk(&heap, &[&Roots::of(&[past])], true);
        assert_eq!(
            report.violations,
            vec![Violation {
                arena: "string",
                ..violation(past, Verdict::OutOfRange, None)
            }]
        );
    }

    /// A frame's value, walked off the heap: reported with no holder.
    #[test]
    fn a_frame_naming_a_free_slot_is_reported() {
        let shared = crate::heap::new_shared_heap();
        let dead = freed_pair(&mut shared.borrow_mut());
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(Environment::child_frame(global));
        frame.bind("stale", dead);
        let roots = Roots {
            frames: vec![frame],
            ..Roots::default()
        };
        let report = walk(&shared.borrow(), &[&roots], false);
        assert_eq!(
            report.violations,
            vec![violation(dead, Verdict::Freed, None)]
        );
    }

    /// The driver walks before the collection: a root holding a freed
    /// pair is reported there, before the marker's own check would see it.
    #[test]
    #[should_panic(expected = "GC verifier, before a collection: 1 reference(s) failed")]
    fn the_driver_verifies_before_the_collection() {
        let mut heap = Heap::new();
        let dead = freed_pair(&mut heap);
        let roots = Roots::of(&[dead]);
        drive_collection(
            &mut MarkSweepCollector::new(),
            &mut heap,
            &[&roots],
            GcVerify::ALL,
        );
    }

    /// Reports its value to every trace but the second, the marker's, of
    /// a verified collection: a root the marking missed, which its sweep
    /// frees while the root still names it.
    struct HiddenFromTheMarker {
        value: TaggedValue,
        traces: Cell<u32>,
    }

    // SAFETY: test-only. It reports its value, or nothing, and keeps
    // nothing of the visitor; the value it hides is the defect under test.
    unsafe impl RootProvider<CoreModel> for HiddenFromTheMarker {
        fn trace_roots(&self, _pass: RootPass, visitor: &mut DynSlotVisitor<'_>) {
            let trace = self.traces.get();
            self.traces.set(trace + 1);
            if trace != 1 {
                visitor.pinned(self.value.to_word());
            }
        }
    }

    /// The driver walks after the collection, from the same providers: a
    /// root the marking missed is reported there.
    #[test]
    #[should_panic(expected = "GC verifier, after a collection: 1 reference(s) failed")]
    fn the_driver_verifies_after_the_collection() {
        let mut heap = Heap::new();
        let value = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let roots = HiddenFromTheMarker {
            value,
            traces: Cell::new(0),
        };
        drive_collection(
            &mut MarkSweepCollector::new(),
            &mut heap,
            &[&roots],
            GcVerify::ALL,
        );
    }

    /// The twin of the two above with the verifier off: the collection
    /// runs to its end and reports nothing, so the panics above are the
    /// verifier's.
    #[test]
    fn without_the_verifier_the_driver_reports_neither() {
        let mut heap = Heap::new();
        let value = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let roots = HiddenFromTheMarker {
            value,
            traces: Cell::new(1),
        };
        drive_collection(
            &mut MarkSweepCollector::new(),
            &mut heap,
            &[&roots],
            GcVerify::OFF,
        );
        assert_eq!(roots.traces.get(), 2);
        assert!(heap.was_swept(value));
    }

    /// The walk keeps no frame account, so a verified collection counts
    /// and settles a frame as an unverified one does (#991): a walk that
    /// counted would re-stamp the frame for the epoch, and the marking's
    /// own count, at the same epoch, would find it counted. The frame is a
    /// closure's, charged at its capture, and reached through the
    /// closure's payload, as a tree-walker frame is.
    #[test]
    fn a_verified_collection_counts_frames_as_an_unverified_one_does() {
        use crate::cps_expr::{CpsExpr, CpsExprKind, LambdaShape};
        let account = |verify: GcVerify| {
            let shared = crate::heap::new_shared_heap();
            let global = Rc::new(Environment::with_heap(&shared));
            let frame = Rc::new(Environment::child_frame(global));
            for name in ["a", "b", "c", "d"] {
                frame.bind(name, TaggedValue::fixnum(1));
            }
            let shape = Rc::new(LambdaShape {
                params: vec![],
                variadic: None,
                cont_param: Rc::from("k"),
                body: CpsExpr::rc(CpsExprKind::Literal(TaggedValue::NULL)),
                binding_scopes: Rc::new(crate::ScopeSet::new()),
            });
            let mut heap = shared.borrow_mut();
            let closure = heap.alloc_closure(shape, frame);
            let roots = Roots::of(&[closure]);
            let mut accounts = Vec::new();
            for _ in 0..3 {
                drive_collection(&mut MarkSweepCollector::new(), &mut heap, &[&roots], verify);
                accounts.push(heap.frame_account());
            }
            accounts
        };
        let unverified = account(GcVerify::OFF);
        assert_ne!(unverified[0].0, 0, "the frame is counted: {unverified:?}");
        assert_eq!(account(GcVerify::ALL), unverified);
    }
}
