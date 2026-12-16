//! The visitor contract (GC stage 5a.3, #1053; `PRD/GC_PRD.md` §14): what a
//! root provider and a trace report their values to ([`SlotVisitor`]), the
//! walk state every visitor over a model answers ([`WalkState`]), and what owns
//! the values a collection starts from ([`RootProvider`]), with the pass it
//! reports for ([`RootPass`]).
//!
//! A visitor is generic over its [`ObjectModel`], which names the walk
//! state its visitors answer ([`ObjectModel::Walks`]) and the heap they lend
//! ([`ObjectModel::Heap`]). The embedder's traces (core's `Trace`, its
//! walks and `#[derive(Trace)]`) name the trait through core's alias for
//! its model, `patina_core::SlotVisitor`; an embedder's visitor implements
//! this trait, `unsafe impl SlotVisitor<Model> for V`.
//!
//! A root provider is an unsafe trait too (D3b (a)), generic over the
//! model, `unsafe impl RootProvider<Model> for P`. A crate that forbids
//! unsafe code roots what it owns through an adapter of the embedder's that
//! carries the impl (core's `WeakRoots`, Q3 (a) on #1053).

use crate::host::HostId;
use crate::layout::ObjectModel;
use crate::slot::HeapSlot;
use crate::word::{Address, Word};

/// A model's walk state (D1 (b), Q2 (B) on #1053): the dedup sets and
/// queues of the structures the embedder shares off the heap through `Rc`,
/// which a collection walks once however many paths reach them. Each
/// visitor answers one ([`SlotVisitor::walks`]): its own, or the one its
/// collector was lent for a marking; the embedder's traces record
/// a shared structure in it and queue it, and only [`Self::drain`] walks
/// what is queued, so a visitor that does not drain is shown the edge and
/// never what is behind it.
///
/// It holds no reference to a heap (Q1 (d)): `walks()` lends it to safe
/// code, which may take, swap or keep it, so nothing in it may be trusted
/// to name a live heap. What a provider reads of the heap comes through
/// [`SlotVisitor::heap`], tied to the visitor's borrow.
///
/// `()` is the walk state of a model with none, which `declare_layouts!`
/// gives a model whose `walks:` clause is left out.
pub trait WalkState<M: ObjectModel>: Default + 'static {
    /// Walk one item of queued work, if any is queued, answering whether
    /// there was any. A collector calls it, through
    /// [`ObjectModel::drain_walks`], whenever its own worklist is empty,
    /// until it answers false.
    ///
    /// The drain is the collector's alone (decision 10 on #1053): a trace
    /// or a provider that is lent a visitor never drains its walk state, and
    /// an embedder's walk state may refuse a drain entered from inside a
    /// walk (core's panics in a check build, since a nested drain would
    /// undercount its frame account). Provided: nothing is ever queued.
    #[inline]
    fn drain<V: SlotVisitor<M> + ?Sized>(visitor: &mut V) -> bool {
        let _ = visitor;
        false
    }
}

impl<M: ObjectModel> WalkState<M> for () {}

/// What a root provider and a trace report their values to (`PRD/GC_PRD.md`
/// §14, #682): each value where it lives, as a slot, or by copy, pinned. The
/// collector's marker is one (core's `GcVisitor`); a test is another, which
/// rewrites every slot a provider reports and restores it, to show that each
/// is where the value lives rather than a copy of it.
///
/// A structure outside the heap that holds values and is shared through `Rc`
/// is handed to the embedder's walks, which record it in the visitor's walk
/// state ([`Self::walks`]), once however many paths reach it, and queue it
/// for the walk state's drain, which the collector runs
/// ([`WalkState::drain`]).
///
/// A host payload is reported by its id ([`Self::host`]): only a heap
/// object's trace reports one, so a visitor lent only to root providers
/// never sees one.
///
/// A slot is a [`HeapSlot`], the collector's word cell (D3 (a) on #1053),
/// and a pinned value is its [`Word`]. Safe code can still make a word of
/// its own bits and report it (`Word::from_raw` and a safe trace), and core's
/// marker accepts it without undefined behaviour, since it bounds-checks
/// every index it reads: a logic error until stage 5b makes words
/// addresses.
///
/// # Safety
///
/// An implementation promises, for every report it takes:
/// 1. **Per-slot identity.** After the visit each slot holds the word it
///    held, or the word of the same object at its new address; never any
///    other word. The embedder may read a slot's word back unchecked (core's
///    VM reads a frame's code word so, `Heap::vm_code_parts_unchecked`), so
///    another word there is undefined behaviour. A test visitor that stores
///    another word says, in its `SAFETY`, why nothing reads it: its frames
///    are hand-built and never run, or it restores every slot before the
///    machine runs. One exception, §9.5's broken state: a collector whose
///    marking ends with an ephemeron's key unmarked may store `BWP` into
///    that ephemeron's own key and datum slots, those an [`Self::ephemeron`]
///    report lent included; an embedder reads `BWP` there as a broken
///    ephemeron, never as a reference.
/// 2. **Its walk state.** [`Self::walks`] answers the visitor's own state,
///    or, for a collector's marker, the state
///    [`Collector::collect`](crate::Collector::collect) was lent. This is for
///    completeness, not soundness: nothing unsafe reads the walk state.
/// 3. **The heap it lends.** [`Self::heap`] answers `None`, or a heap that
///    stays alive, and is not mutably borrowed, across all of the visitor's
///    reports, for as long as the visitor lives, and that is the heap whose
///    objects the reported words name. An embedder's provider may keep a raw
///    pointer to it, and what it read through it, across the reports on this
///    clause (core's VM does, for its frames' register maps); that nothing
///    the heap holds is released during the visit follows from it, since
///    releasing needs the heap mutably.
///
/// An implementation without `unsafe` fails the build (D3b (a) on #1053):
///
/// ```compile_fail,E0200
/// use patina_gc::{Address, HeapSlot, HostId, SlotVisitor, Word};
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// pub struct Visitor(());
/// impl SlotVisitor<Model> for Visitor {
///     fn slot(&mut self, _: &HeapSlot) {}
///     fn pinned(&mut self, _: Word) {}
///     fn host(&mut self, _: HostId) {}
///     fn ephemeron(&mut self, _: Address, _: &HeapSlot, _: &HeapSlot) {}
///     fn walks(&mut self) -> &mut () {
///         &mut self.0
///     }
/// }
/// ```
///
/// Its twin, the same `unsafe impl`, compiles:
///
/// ```
/// use patina_gc::{Address, HeapSlot, HostId, SlotVisitor, Word};
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// pub struct Visitor(());
/// // SAFETY: only for the test. It stores into no slot, answers its own
/// // walk state, and lends no heap.
/// unsafe impl SlotVisitor<Model> for Visitor {
///     fn slot(&mut self, _: &HeapSlot) {}
///     fn pinned(&mut self, _: Word) {}
///     fn host(&mut self, _: HostId) {}
///     fn ephemeron(&mut self, _: Address, _: &HeapSlot, _: &HeapSlot) {}
///     fn walks(&mut self) -> &mut () {
///         &mut self.0
///     }
/// }
/// ```
///
/// The heap a visitor lends is tied to its borrow (the third clause): kept
/// past it, in a `'static`, it fails the build,
///
/// ```compile_fail,E0521
/// use std::cell::Cell;
/// pub struct Arena;
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     heap: Arena;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// thread_local! {
///     static KEPT: Cell<Option<&'static Arena>> = const { Cell::new(None) };
/// }
/// pub fn keep(visitor: &mut dyn patina_gc::SlotVisitor<Model>) {
///     KEPT.with(|kept| kept.set(visitor.heap()));
/// }
/// ```
///
/// and its twin, which answers it for the borrow, compiles:
///
/// ```
/// pub struct Arena;
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     heap: Arena;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// pub fn lend<'a>(visitor: &'a dyn patina_gc::SlotVisitor<Model>) -> Option<&'a Arena> {
///     visitor.heap()
/// }
/// ```
pub unsafe trait SlotVisitor<M: ObjectModel> {
    /// A value where it lives, precise, and updatable in place by a
    /// collector that moves; none moves yet. One exception: core's VM
    /// reports a code descriptor's word once for a run of frames that hold
    /// the same word, as the visit left it (#983), which rests on
    /// descriptors never moving.
    fn slot(&mut self, slot: &HeapSlot);

    /// [`Self::slot`] for every slot of a run, a register file's, in order.
    #[inline]
    fn slots(&mut self, slots: &[HeapSlot]) {
        for slot in slots {
            self.slot(slot);
        }
    }

    /// A value by copy, precise, whose referent no collector may move: one
    /// of the tree-walker's, whose heaps never move (§11.4), or one held in
    /// a structure that becomes heap data before anything moves.
    fn pinned(&mut self, word: Word);

    /// The host payload `id` names: a heap object's edge to what it holds
    /// in Rust (`PRD/GC_PRD.md` §14). The marker traces it inside the one
    /// fixpoint (§9.5), once per marking however often it is reported. Only
    /// its owner object's trace reports one: no root provider holds a
    /// [`HostId`], and no payload's trace reports another's, since a
    /// payload lives as long as its owner (§9.9's step 6).
    fn host(&mut self, id: HostId);

    /// An ephemeron's key and datum where they live, beside the ephemeron's
    /// address (`PRD/GC_PRD.md` §14): a collector traces the datum only once
    /// the key is live, and may break both (clause 1's exception). Required
    /// (D5): a forgotten one would be a leak.
    /// Nothing in core reports one yet: the arena's ephemerons keep the
    /// marker's own queue until they move into blocks.
    fn ephemeron(&mut self, ephemeron: Address, key: &HeapSlot, datum: &HeapSlot);

    /// Reserved for guardians (`PRD/GC_PRD.md` §2, decision 11, D16): one
    /// shape covers both of Chez's, with `rep` the same slot as `obj` where
    /// the object is its own representative. Nothing reports one before
    /// stage 7; the default panics, so that a collector that has not
    /// learned guardians cannot drop one silently.
    fn guardian(&mut self, entry: Address, obj: &HeapSlot, rep: &HeapSlot) {
        let _ = (entry, obj, rep);
        unimplemented!("guardians come at stage 7 or later (PRD/GC_PRD.md §2, decision 11)")
    }

    /// This visitor's walk state (D1 (b)), its model's
    /// [`ObjectModel::Walks`]. Every visitor has one, so a visitor that
    /// cannot reach the walks does not compile. A visitor that marks nothing
    /// owns a default one and never drains it. Answer your own state, or the
    /// one your collector was lent (the second clause); nothing that is lent
    /// a visitor (a root provider, a trace) should replace or move it.
    fn walks(&mut self) -> &mut M::Walks;

    /// The heap being marked, for a provider that must read an object to
    /// know what to report: core's VM reads each frame's code descriptor for
    /// its register maps (#943). `None` from a visitor that marks nothing; a
    /// provider then reports conservatively. What it answers is the third
    /// clause's. Typed by the model ([`ObjectModel::Heap`], Q1 (d) on
    /// #1053), and tied to the visitor's borrow: no walk state holds a heap.
    #[inline]
    fn heap(&self) -> Option<&M::Heap> {
        None
    }
}

/// Which collection a root provider reports for (`PRD/GC_PRD.md` §14): a
/// minor one, of the young generation, or a major one, of the whole heap.
/// Every collection is major until generations come; nothing reads the
/// pass before stage 7.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RootPass {
    /// A collection of the young generation.
    Minor,
    /// A collection of the whole heap: every collection today.
    Major,
}

/// Implemented by anything that owns live values a collection starts from
/// (`PRD/GC_PRD.md` §14, #682): it reports each to the visitor it is lent,
/// for the pass given. A provider reaches a collection registered with the
/// heap's [`RootSet`](crate::RootSet), for every collection until its
/// [`RootToken`](crate::RootToken) drops, or lent to one collection by the
/// running machine; the embedder's re-export says which of its providers
/// are which.
///
/// # Safety
///
/// An implementation promises, in every call:
/// 1. **Completeness.** It reports every live value it owns: each where it
///    lives ([`SlotVisitor::slot`]), or by copy ([`SlotVisitor::pinned`])
///    where nothing may move it. A provider that reports through the
///    embedder's traces (core's `Trace`) rests this clause on them, and
///    they are a safe trait: core's derive takes every field apart by name,
///    and core's `check_gc_trace_names.py` reads the hand-written ones, but
///    a trace that misses a value compiles without `unsafe`. Whether the
///    trace (and [`WalkState`]) become unsafe traits goes with stage 5b,
///    once words are addresses and completeness is soundness (decision 13
///    on #1053).
/// 2. **Its own values.** It reports words of the values it holds, and
///    slots it owns, which outlive the call. As with the first clause, this
///    rests on the traces it reports through: safe code can still make a
///    word of its own bits (`Word::from_raw`) and report it through a safe
///    trace, and the embedder's marker accepts any word without undefined
///    behaviour (core's bounds-checks every index it reads), so a forged
///    word is a logic error until stage 5b makes words addresses.
/// 3. **The lend.** It lends the visitor only for the call, to its own
///    traces and helpers, and keeps nothing of it, the walk state included.
/// 4. **Readiness.** [`Self::ready`] answers false whenever a report could
///    not be made now, for example while its values are borrowed
///    exclusively. After `ready` answers true, the call that follows makes
///    every report. A collection asks `ready` only of the providers
///    registered with its heap's root set; one that lends a provider (a
///    machine lending its own state at its safe point, core's `collect_for_tests`)
///    guarantees that provider is ready.
///
/// An implementation without `unsafe` fails the build (D3b (a) on #1053):
///
/// ```compile_fail,E0200
/// use patina_gc::{RootPass, RootProvider, SlotVisitor};
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// pub struct Provider;
/// impl RootProvider<Model> for Provider {
///     fn trace_roots(&self, _: RootPass, _: &mut dyn SlotVisitor<Model>) {}
/// }
/// ```
///
/// Its twin, the same `unsafe impl`, compiles:
///
/// ```
/// use patina_gc::{RootPass, RootProvider, SlotVisitor};
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// pub struct Provider;
/// // SAFETY: only for the test. It holds no value, so reports none, and
/// // keeps nothing of the visitor.
/// unsafe impl RootProvider<Model> for Provider {
///     fn trace_roots(&self, _: RootPass, _: &mut dyn SlotVisitor<Model>) {}
/// }
/// ```
pub unsafe trait RootProvider<M: ObjectModel> {
    /// Report every live value this provider owns to `visitor`, for the
    /// collection `pass` names. Named `trace_roots` (D4 on #1053), not
    /// §14's `trace`, which would collide with the embedder's
    /// `Trace::trace` on a type that has both (E0034).
    fn trace_roots(&self, pass: RootPass, visitor: &mut dyn SlotVisitor<M>);

    /// Whether this provider can report its roots now (D5 on #1053). A
    /// collection waits for every registered provider to be ready, as a
    /// safe point waits when its own roots are unavailable: core's library
    /// registry is not while a load holds it, and tracing without it would
    /// free live values.
    #[inline]
    fn ready(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_model::{self, TestModel};
    use std::any::TypeId;
    use std::collections::HashSet;
    use std::rc::Rc;

    /// What a [`Recording`] visitor was shown.
    #[derive(Debug, PartialEq, Eq)]
    enum Shown {
        Slot(*const HeapSlot, Word),
        Pinned(Word),
        Ephemeron(Address, *const HeapSlot, *const HeapSlot),
    }

    /// Records each report, with each slot's address, and overrides nothing
    /// it need not: `slots` and `guardian` are the defaults.
    #[derive(Default)]
    struct Recording {
        shown: Vec<Shown>,
        walks: (),
    }

    // SAFETY: test-only. It stores into no slot, answers its own walk state,
    // and lends no heap.
    unsafe impl SlotVisitor<TestModel> for Recording {
        fn slot(&mut self, slot: &HeapSlot) {
            self.shown.push(Shown::Slot(slot, slot.load()));
        }
        fn pinned(&mut self, word: Word) {
            self.shown.push(Shown::Pinned(word));
        }
        fn host(&mut self, _: HostId) {
            unreachable!("no host payload is reported here")
        }
        fn ephemeron(&mut self, ephemeron: Address, key: &HeapSlot, datum: &HeapSlot) {
            self.shown.push(Shown::Ephemeron(ephemeron, key, datum));
        }
        fn walks(&mut self) -> &mut () {
            &mut self.walks
        }
    }

    /// A model whose `declare_layouts!` names no walk state and no heap has
    /// `()` for both: its drain answers false at once, and a visitor over it
    /// lends no heap, through `dyn` as directly.
    #[test]
    fn a_model_without_clauses_has_unit_walks_and_heap() {
        assert_eq!(
            TypeId::of::<<TestModel as ObjectModel>::Walks>(),
            TypeId::of::<()>()
        );
        assert_eq!(
            TypeId::of::<<TestModel as ObjectModel>::Heap>(),
            TypeId::of::<()>()
        );
        let mut visitor = Recording::default();
        assert!(!TestModel::drain_walks(&mut visitor));
        let visitor: &mut dyn SlotVisitor<TestModel> = &mut visitor;
        assert!(!TestModel::drain_walks(visitor));
        assert!(!<() as WalkState<TestModel>>::drain(visitor));
        assert!(visitor.heap().is_none());
    }

    /// A node of an `Rc` structure off a toy heap, which several paths
    /// reach.
    struct Node {
        word: Word,
        kids: Vec<Rc<Node>>,
    }

    /// [`DrainModel`]'s walk state: the nodes recorded, by address, and the
    /// ones queued.
    #[derive(Default)]
    struct Diamond {
        seen: HashSet<usize>,
        queue: Vec<Rc<Node>>,
        walked: usize,
    }

    /// What [`DrainModel`]'s visitors lend.
    struct ToyHeap {
        generation: u64,
    }

    crate::declare_layouts! {
        model DrainModel;
        table DRAIN_TABLE;
        walks: Diamond;
        heap: ToyHeap;
    }
    // SAFETY: no field declared fixnum, host or link holds a reference, no kind
    // is written after its initialization unless it has a barrier, and no
    // tag names a foreign object but those `foreign_tags:` names.
    unsafe impl crate::LayoutPromise for DrainModel {}

    /// The model's walk: a node recorded and queued once.
    fn node<V: SlotVisitor<DrainModel> + ?Sized>(visitor: &mut V, node: &Rc<Node>) {
        let walks = visitor.walks();
        if walks.seen.insert(Rc::as_ptr(node) as usize) {
            walks.queue.push(Rc::clone(node));
        }
    }

    impl WalkState<DrainModel> for Diamond {
        fn drain<V: SlotVisitor<DrainModel> + ?Sized>(visitor: &mut V) -> bool {
            let Some(next) = visitor.walks().queue.pop() else {
                return false;
            };
            visitor.walks().walked += 1;
            visitor.pinned(next.word);
            for kid in &next.kids {
                node(visitor, kid);
            }
            true
        }
    }

    /// A marker over the toy heap, which records what it is shown.
    struct Marker<'h> {
        heap: &'h ToyHeap,
        walks: Diamond,
        shown: Vec<u64>,
    }

    // SAFETY: test-only. It stores into no slot, answers its own walk state,
    // and lends the `&'h ToyHeap` it holds, which outlives it.
    unsafe impl SlotVisitor<DrainModel> for Marker<'_> {
        fn slot(&mut self, slot: &HeapSlot) {
            self.shown.push(slot.load().raw());
        }
        fn pinned(&mut self, word: Word) {
            self.shown.push(word.raw());
        }
        fn host(&mut self, _: HostId) {
            unreachable!("no host payload is reported here")
        }
        fn ephemeron(&mut self, _: Address, _: &HeapSlot, _: &HeapSlot) {
            unreachable!("no ephemeron is reported here")
        }
        fn walks(&mut self) -> &mut Diamond {
            &mut self.walks
        }
        fn heap(&self) -> Option<&ToyHeap> {
            Some(self.heap)
        }
    }

    /// The model's provided `drain_walks` is its walk state's drain, which
    /// the `walks:` clause names: drained to a fixpoint, an `Rc` diamond is
    /// walked once a node, the bottom one too, and nothing is left queued.
    /// The `heap:` clause types what the visitor lends.
    #[test]
    fn drain_walks_walks_an_rc_diamond_once_to_a_fixpoint() {
        let bottom = Rc::new(Node {
            word: Word::from_raw(4),
            kids: vec![],
        });
        let left = Rc::new(Node {
            word: Word::from_raw(2),
            kids: vec![Rc::clone(&bottom)],
        });
        let right = Rc::new(Node {
            word: Word::from_raw(3),
            kids: vec![Rc::clone(&bottom)],
        });
        let top = Rc::new(Node {
            word: Word::from_raw(1),
            kids: vec![left, right],
        });
        let heap = ToyHeap { generation: 7 };
        let mut marker = Marker {
            heap: &heap,
            walks: Diamond::default(),
            shown: vec![],
        };
        node(&mut marker, &top);
        node(&mut marker, &top);
        let mut steps = 0;
        while DrainModel::drain_walks(&mut marker) {
            steps += 1;
        }
        marker.shown.sort_unstable();
        assert_eq!(marker.shown, [1, 2, 3, 4]);
        assert_eq!((steps, marker.walks.walked), (4, 4));
        assert!(marker.walks.queue.is_empty());
        let visitor: &mut dyn SlotVisitor<DrainModel> = &mut marker;
        assert_eq!(visitor.heap().map(|heap| heap.generation), Some(7));
        assert!(!DrainModel::drain_walks(visitor));
    }

    /// `slots`' default reports each slot of the run once, in order, where
    /// it lives.
    #[test]
    fn slots_default_reports_each_slot_once_in_order() {
        let mut words = [Word::from_raw(10), Word::from_raw(20), Word::from_raw(30)];
        let slots = HeapSlot::from_mut_slice(&mut words);
        let mut visitor = Recording::default();
        visitor.slots(slots);
        let expected: Vec<Shown> = slots
            .iter()
            .map(|slot| Shown::Slot(slot, slot.load()))
            .collect();
        assert_eq!(visitor.shown, expected);
        assert_eq!(visitor.shown[2], Shown::Slot(&slots[2], Word::from_raw(30)));
    }

    /// A visitor is shown an ephemeron's key and datum where they live, in
    /// the object's words at the offsets its layout gives, through `dyn`:
    /// the trait is dyn-compatible with `ephemeron`.
    #[test]
    fn a_visitor_is_shown_an_ephemeron_s_key_and_datum_where_they_live() {
        let layout = &test_model::Ephemeron::LAYOUT;
        let at = |name: &str| {
            let field = layout.fields.iter().find(|field| field.name == name);
            usize::from(field.expect("the ephemeron's field").offset) / 8
        };
        let (key, datum) = (at("key"), at("datum"));
        let mut words = [Word::from_raw(0); 4];
        words[key] = Word::from_raw(0x51);
        words[datum] = Word::from_raw(0x52);
        let slots = HeapSlot::from_mut_slice(&mut words);
        let object = Address::new(slots.as_ptr().addr());
        let mut recording = Recording::default();
        let visitor: &mut dyn SlotVisitor<TestModel> = &mut recording;
        visitor.ephemeron(object, &slots[key], &slots[datum]);
        assert_eq!(
            recording.shown,
            [Shown::Ephemeron(object, &slots[key], &slots[datum])]
        );
        assert_eq!((key, datum), (1, 2), "after the header");
        assert_eq!(slots[key].load(), Word::from_raw(0x51));
        assert_eq!(slots[datum].load(), Word::from_raw(0x52));
    }

    /// A visitor that has not learned guardians panics when shown one
    /// (D16): `guardian`'s default, which no visitor overrides before stage
    /// 7, cannot drop one silently.
    #[test]
    #[should_panic(expected = "guardians come at stage 7")]
    fn guardian_default_panics() {
        let mut words = [Word::from_raw(1), Word::from_raw(2)];
        let slots = HeapSlot::from_mut_slice(&mut words);
        let visitor: &mut dyn SlotVisitor<TestModel> = &mut Recording::default();
        visitor.guardian(Address::new(0x10), &slots[0], &slots[1]);
    }
}
