//! The heap verifier (`PRD/GC_PRD.md` §16; GC stage 5a.9, #1053): a walk of
//! everything the roots reach in the blocks, checking each word
//! it meets against the metadata and the layout table, before or after a
//! major.
//!
//! **What it checks.** From every word the roots report, and every word of
//! every object reached, as a [`SlotVisitor`] the roots report to:
//!
//! - a word with a reference's tag names an object of the small-object
//!   space, or a large one at the start of its run (5d.1, #1056), whose
//!   kind the table finds on that tag and, for a headered tag,
//!   on its header ([`Violation::NotAnObject`]): the extent validation the
//!   marker reads objects by (`Regions::object_at`);
//! - invariant W (§5): every word of an object is a value or reads as a
//!   fixnum. A value field's word is checked as above; a fixnum field and an
//!   ephemeron's link, at rest outside a marking, must read as a fixnum
//!   ([`Violation::NotAFixnum`]); a raw field is not read;
//! - no reached object is forwarded: nothing moves before stage 8
//!   ([`Violation::Forwarded`]);
//! - no reached word, a root's or a field's, is [`GC_POISON`], which the
//!   poisoning sweep writes into every free granule in check builds, or
//!   [`DEAD_SLOT`], a retired register's fill ([`Violation::Poison`], 5b.1,
//!   #1054). A stale reference to a dead headered object is refused as
//!   [`Violation::NotAnObject`], its header being poison;
//! - an immortal object reached is walked, and what it holds, or its
//!   payload holds, is an immediate or immortal: no reference to a small,
//!   old or foreign object (M1; [`Violation::ImmortalToMortal`], 5c.1,
//!   #1055), since no major scans it;
//! - in check builds, a reference to an object carries its granule's stamp
//!   ([`Violation::Stale`], 5b.1 PR 3): one that does not names an object
//!   freed since, whose granule may hold another object now, which no
//!   other check here can tell from a live one.
//!
//! After a major ([`VerifyPhase::AfterMajor`]), also, for a heap whose
//! marking was lent its complete roots:
//!
//! - every reached object is marked ([`Violation::Unmarked`]);
//! - its last granule carries `END` ([`Violation::MissingEnd`]);
//! - each swept block's `live_granules`, under this major's count, is the sum of
//!   the reached objects' granules in it ([`Violation::LiveCount`]): a
//!   block that counts more holds a marked extent nothing reaches;
//! - every large object the major kept is one the roots reach
//!   ([`Violation::UnreachedLarge`], 5d.1, #1056): no block counts those.
//!
//! **What it cannot see yet.** Without a start bitmap (K5), a word naming a
//! granule inside a reached object of a headerless kind is
//! indistinguishable from one naming an object there. Remembered-set
//! completeness and watermarks come with stage 7. Each check is shown to
//! fire by a test of its own (§16).
//!
//! **Host payloads.** [`verify`] lends no payload table, so a host field's
//! word is not followed; a crate-private twin follows it through the
//! model's table ([`HostTable`]), as a major lent one
//! through its `WeakRegistry` does.

use std::collections::{HashMap, HashSet};

use crate::host::HostId;
use crate::layout::{FieldRole, GRANULE, ObjectModel, TailRole};
use crate::meta::{END, STATE, STATE_FORWARDED};
use crate::roots::Roots;
use crate::slot::HeapSlot;
use crate::space::blocks::space_id;
use crate::space::sos::Spaces;
use crate::visit::{RootPass, SlotVisitor};
use crate::weak::HostTable;
use crate::word::{Address, DEAD_SLOT, GC_POISON, Word};

/// When a verification runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerifyPhase {
    /// Before a major, or at any point outside one: marks are not read.
    BeforeMajor,
    /// Right after a major, before anything is allocated: marks, `END`
    /// bits and live counts are read too.
    AfterMajor,
}

/// A check that failed: what the verifier found, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Violation {
    /// A word with a reference's tag that names no object of a kind the
    /// table finds there; `from` is the object whose field held it, `None`
    /// for a root or a payload.
    NotAnObject {
        /// The object whose field held it.
        from: Option<Address>,
        /// The word.
        word: Word,
    },
    /// A reached word that is [`GC_POISON`], which only the poisoning sweep
    /// writes into free granules, or [`DEAD_SLOT`], which only a retired
    /// register holds (5b.1, #1054; §16): the object holding it (`from`)
    /// is one a stale reference reached, or a store let a dead register's
    /// fill through. `None` for a root or a payload.
    Poison {
        /// The object whose field held it.
        from: Option<Address>,
        /// The word.
        word: Word,
    },
    /// In check builds, a reference whose stamp is not its granule's
    /// (`Regions::stale_stamp`; ruling T2-1 (a) on #1052, 5b.1 PR 3,
    /// #1054): it names an object freed since it was made, and the granule
    /// holds another object, which is not walked from it. A stale reference
    /// to granules the poisoning sweep filled is reported by their poison
    /// instead ([`Violation::Poison`], [`Violation::NotAnObject`]).
    Stale {
        /// The object whose field held it.
        from: Option<Address>,
        /// The word.
        word: Word,
        /// The granule's stamp.
        granule: u16,
    },
    /// A fixnum field, or an ephemeron's link, whose word does not read as
    /// a fixnum (invariant W).
    NotAFixnum {
        /// The field's address.
        at: Address,
        /// The word.
        word: Word,
    },
    /// A reached object whose start granule says forwarded.
    Forwarded {
        /// The object's start.
        object: Address,
    },
    /// After a major: a reached object its marking did not mark.
    Unmarked {
        /// The object's start.
        object: Address,
    },
    /// After a major: a reached object whose last granule has no `END`.
    MissingEnd {
        /// The object's start.
        object: Address,
    },
    /// After a major: a block whose live count is not the sum of the
    /// granules of the reached objects in it.
    LiveCount {
        /// The block's index.
        block: u32,
        /// What its entry counts (0 where it was counted in another major).
        counted: u32,
        /// What the reached objects in it cover.
        reached: u32,
    },
    /// After a major: a large object it kept that nothing reaches, as
    /// [`Violation::LiveCount`] finds a small one (5d.1, #1056).
    UnreachedLarge {
        /// The object's start.
        object: Address,
    },
    /// A reference held by an immortal object to something mortal: an
    /// object of a swept space or of the foreign space (M1; 5c.1, #1055).
    /// A major never scans an immortal object, so what it holds would be
    /// freed under it.
    ImmortalToMortal {
        /// The immortal object whose field held it.
        from: Address,
        /// The word.
        word: Word,
    },
}

/// What a verification walked, and what it found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VerifyReport {
    /// The objects it reached.
    pub objects: u64,
    /// The words it checked: roots, fields and payload words.
    pub words: u64,
    /// The checks that failed, in the order met.
    pub violations: Vec<Violation>,
}

impl VerifyReport {
    /// Whether every check passed.
    pub fn is_clean(&self) -> bool {
        self.violations.is_empty()
    }
}

/// Verify the heap of `spaces` from `roots`, at `phase` (the module docs
/// say what it checks). Host fields are not followed.
///
/// # Panics
///
/// Where `roots` is not ready ([`Roots::ready`]).
pub fn verify<M: ObjectModel>(
    spaces: &Spaces,
    roots: &Roots<'_, M>,
    phase: VerifyPhase,
) -> VerifyReport {
    verify_with_hosts(spaces, roots, phase, None)
}

/// [`verify`], following each host field through `hosts` to the values its
/// payload holds. Crate-private with the seam.
pub(crate) fn verify_with_hosts<M: ObjectModel>(
    spaces: &Spaces,
    roots: &Roots<'_, M>,
    phase: VerifyPhase,
    hosts: Option<&dyn HostTable<M>>,
) -> VerifyReport {
    assert!(roots.ready(), "verify with roots that are not ready");
    let mut walk = Walk::<M> {
        spaces,
        hosts,
        work: Vec::new(),
        seen: HashMap::new(),
        immortal: HashSet::new(),
        traced: HashSet::new(),
        granules: HashMap::new(),
        report: VerifyReport::default(),
        from: None,
        immortal_from: None,
        walks: M::Walks::default(),
    };
    roots.for_each(|provider| provider.trace_roots(RootPass::Major, &mut walk));
    loop {
        walk.drain();
        if !M::drain_walks(&mut walk) && walk.work.is_empty() {
            break;
        }
    }
    if phase == VerifyPhase::AfterMajor {
        walk.counts();
    }
    walk.report
}

/// The walk's state, and the visitor the roots and payloads report to.
struct Walk<'a, M: ObjectModel> {
    spaces: &'a Spaces,
    hosts: Option<&'a dyn HostTable<M>>,
    /// Words to check, each with the object whose field held it and, where
    /// that object or the payload of one is immortal, the immortal object.
    work: Vec<(Word, Option<Address>, Option<Address>)>,
    /// The objects reached: each start, with its granules.
    seen: HashMap<usize, u32>,
    /// The immortal objects reached, by start: walked, and kept out of
    /// `seen`, since no major marks or counts them (5c.1, #1055).
    immortal: HashSet<usize>,
    /// The payloads traced, by slot.
    traced: HashSet<u32>,
    /// The granules of the reached objects, by block.
    granules: HashMap<u32, u32>,
    report: VerifyReport,
    /// The object whose fields are being reported, `None` for roots and
    /// payloads.
    from: Option<Address>,
    /// The immortal object whose fields, or payload's words, are being
    /// reported (5c.1, #1055).
    immortal_from: Option<Address>,
    walks: M::Walks,
}

impl<M: ObjectModel> Walk<'_, M> {
    fn push(&mut self, word: Word) {
        self.report.words += 1;
        self.work.push((word, self.from, self.immortal_from));
    }

    /// Check every word queued, and the objects they reach.
    fn drain(&mut self) {
        let regions = self.spaces.regions();
        while let Some((word, from, held_by_immortal)) = self.work.pop() {
            if word == GC_POISON || word == DEAD_SLOT {
                self.report
                    .violations
                    .push(Violation::Poison { from, word });
                continue;
            }
            // M1: what an immortal object holds is an immediate or
            // immortal.
            if let Some(holder) = held_by_immortal
                && M::is_reference(word)
                && !regions.is_immortal(word)
            {
                self.report
                    .violations
                    .push(Violation::ImmortalToMortal { from: holder, word });
                continue;
            }
            if !M::LAYOUT.names_block_object(word) {
                continue;
            }
            let Some(span) = regions.object_at(M::LAYOUT, word) else {
                match regions.immortal_at(M::LAYOUT, word) {
                    Some(span) => {
                        if self.immortal.insert(span.start.get()) {
                            self.report.objects += 1;
                            self.immortal_from = Some(span.start);
                            self.fields(span.start, span.kind, u32::from(span.granules));
                            self.immortal_from = None;
                        }
                    }
                    None => self
                        .report
                        .violations
                        .push(Violation::NotAnObject { from, word }),
                }
                continue;
            };
            // A stale reference to granules the poisoning sweep filled is
            // walked, and its poison reported, as the marker leaves it to
            // the poison's detectors: the stamp speaks for the granules in
            // use.
            if let Some(granule) = regions
                .stale_stamp(word)
                .filter(|_| regions.slot(span.start).load() != GC_POISON)
            {
                self.report.violations.push(Violation::Stale {
                    from,
                    word,
                    granule,
                });
                continue;
            }
            let granules = regions.granules_of(M::LAYOUT, &span);
            if self.seen.insert(span.start.get(), granules).is_some() {
                continue;
            }
            self.report.objects += 1;
            *self.granules.entry(span.block.get()).or_default() += granules;
            let state = regions.meta(span.start).load() & STATE;
            if state == STATE_FORWARDED {
                self.report
                    .violations
                    .push(Violation::Forwarded { object: span.start });
            }
            self.fields(span.start, span.kind, granules);
        }
    }

    /// Queue the values of the object at `start`, check its fixnum fields,
    /// and follow its host field.
    fn fields(&mut self, start: Address, kind: crate::layout::KindId, granules: u32) {
        let regions = self.spaces.regions();
        let layout = M::LAYOUT.kind(kind);
        let load = |offset: usize| regions.slot(Address::new(start.get() + offset)).load();
        self.from = Some(start);
        for field in layout.fields {
            let offset = field.offset as usize;
            match field.role {
                FieldRole::Value | FieldRole::EphemeronKey | FieldRole::EphemeronDatum => {
                    self.push(load(offset));
                }
                FieldRole::Fixnum | FieldRole::Entry | FieldRole::Link => {
                    let word = load(offset);
                    self.report.words += 1;
                    if word.raw() & 0b111 != 0 {
                        self.report.violations.push(Violation::NotAFixnum {
                            at: Address::new(start.get() + offset),
                            word,
                        });
                    }
                }
                FieldRole::Host => {
                    let word = load(offset);
                    self.report.words += 1;
                    let id = self.hosts.and_then(|table| table.id_of(word));
                    if let Some(id) = id {
                        self.payload(id);
                    }
                }
                FieldRole::Header | FieldRole::Raw => {}
            }
        }
        if let Some(tail) = layout.tail
            && tail.role == TailRole::Values
        {
            // The tail's words, up to the extent's end; a moved hash's
            // trailing granule is no value.
            let size = granules as usize * GRANULE;
            let extra = if regions.meta(start).load() & crate::meta::HASH_MOVED != 0 {
                GRANULE
            } else {
                0
            };
            let mut offset = tail.offset as usize;
            while offset + 8 <= size - extra {
                self.push(load(offset));
                offset += 8;
            }
        }
        self.from = None;
    }

    /// Report the values payload `id` holds, once.
    fn payload(&mut self, id: HostId) {
        if let Some(table) = self.hosts
            && self.traced.insert(id.index())
        {
            let from = self.from.take();
            table.trace(id, self);
            self.from = from;
        }
    }

    /// After a major: marks, `END` bits and live counts.
    fn counts(&mut self) {
        let regions = self.spaces.regions();
        let epoch = self.spaces.epoch().get();
        let mut reached: Vec<(usize, u32)> = self.seen.iter().map(|(&s, &g)| (s, g)).collect();
        reached.sort_unstable();
        for (start, granules) in reached {
            let start = Address::new(start);
            if regions.meta(start).load() & STATE != epoch {
                self.report
                    .violations
                    .push(Violation::Unmarked { object: start });
                continue;
            }
            let last = Address::new(start.get() + (granules as usize - 1) * GRANULE);
            if regions.meta(last).load() & END == 0 {
                self.report
                    .violations
                    .push(Violation::MissingEnd { object: start });
            }
        }
        let (seen, violations) = (&self.seen, &mut self.report.violations);
        self.spaces.each_large(|object| {
            if !seen.contains_key(&object.get()) {
                violations.push(Violation::UnreachedLarge { object });
            }
        });
        let major = self.spaces.major();
        for b in 0..self.spaces.pool().committed_blocks() {
            let entry = regions.entry(crate::space::blocks::BlockIndex::new(b));
            if !space_id::is_swept(entry.space()) {
                continue;
            }
            let counted = if entry.counted_epoch() == major {
                u32::from(entry.live_granules())
            } else {
                0
            };
            let reached = self.granules.get(&b).copied().unwrap_or(0);
            if counted != reached {
                self.report.violations.push(Violation::LiveCount {
                    block: b,
                    counted,
                    reached,
                });
            }
        }
    }
}

// SAFETY: it reads each slot's word and writes none (clause 1), answers
// its own default walk state (2), and lends no heap (3).
unsafe impl<M: ObjectModel> SlotVisitor<M> for Walk<'_, M> {
    fn slot(&mut self, slot: &HeapSlot) {
        self.push(slot.load());
    }

    fn pinned(&mut self, word: Word) {
        self.push(word);
    }

    fn host(&mut self, id: HostId) {
        self.payload(id);
    }

    fn ephemeron(&mut self, _: Address, key: &HeapSlot, datum: &HeapSlot) {
        // Not a collector: both are visited.
        self.push(key.load());
        self.push(datum.load());
    }

    fn walks(&mut self) -> &mut M::Walks {
        &mut self.walks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collector::MutatorSet;
    use crate::collector::WeakRegistry;
    use crate::layout::KindLayout;
    use crate::mark_region::MarkRegion;
    use crate::mutator::TestCarrier;
    use crate::reservation::Reservation;
    use crate::roots::RootSet;
    use crate::test_model::{
        CodeDesc, Ephemeron, HostHandle, Pair, Proc, TestModel, Vector, init_headered, init_pair,
        init_proc, proc_meta,
    };
    use crate::visit::RootProvider;
    use crate::vm::VecBacked;
    use crate::weak::test_table::TestHosts;

    fn fixnum(n: u64) -> Word {
        Word::from_raw(n << 3)
    }

    /// A provider that reports the words it holds, pinned.
    struct Words(Vec<Word>);

    // SAFETY: test-only. It reports every word it holds, pinned, and keeps
    // nothing of the visitor.
    unsafe impl<M: ObjectModel> RootProvider<M> for Words {
        fn trace_roots(&self, _: RootPass, visitor: &mut dyn SlotVisitor<M>) {
            for &word in &self.0 {
                visitor.pinned(word);
            }
        }
    }

    /// `TestModel`'s kinds with tag `011` naming its pair too
    /// (`LayoutTable::with_tag_map`, 5b.5).
    enum MappedPairs {}

    const MAPPED: crate::layout::LayoutTable =
        crate::layout::LayoutTable::new("MappedPairs", crate::test_model::TABLE.kinds())
            .with_tag_map(&[(0b011, 0b0100), (0b0111, 0b1111)]);

    // SAFETY: test-only; `TestModel`'s kinds in a checked table, no walk
    // state.
    unsafe impl ObjectModel for MappedPairs {
        const LAYOUT: &'static crate::layout::LayoutTable = &MAPPED;
        type Walks = ();
        type Heap = ();
        type Hosts = ();
    }

    // SAFETY: test-only; `TestModel`'s kinds, whose promise holds.
    unsafe impl crate::LayoutPromise for MappedPairs {}

    /// The verifier follows a mapped word as its kind's object: clean
    /// where it names a pair, and a stale one, or one into free space,
    /// reported as the kind's own tag would be.
    #[test]
    fn the_verifier_checks_a_mapped_word_as_its_kind() {
        let mut heap = Heap::new();
        let alias = |w: Word| Word::from_raw((w.raw() & !0xF) | 0b011);
        let live = heap.alloc(&Pair::LAYOUT, 0);
        let held = heap.alloc(&Pair::LAYOUT, 0);
        heap.set(live, 1, alias(held));
        heap.major(&[live, held]);
        let verify = |roots: &[Word]| {
            let provider = Words(roots.to_vec());
            let lent: [&dyn RootProvider<MappedPairs>; 1] = [&provider];
            let set = RootSet::default();
            verify_with_hosts::<MappedPairs>(
                heap.gc.spaces(),
                &Roots::new(&lent, &set),
                VerifyPhase::BeforeMajor,
                None,
            )
            .violations
        };
        assert_eq!(verify(&[alias(live)]), []);
        // A word past the pair, poisoned by a check build's sweep: the
        // verdicts the pair's own tag gets, from the same object.
        let past = Heap::start(held).get() as u64 + 32;
        let verdicts = verify(&[Word::from_raw(past | 0b011)]);
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        assert!(!verdicts.is_empty());
        assert_eq!(
            verdicts,
            heap.verify(&[Word::from_raw(past | 0b0100)], VerifyPhase::BeforeMajor)
                .violations
        );
    }

    /// A collector over 2 MiB, one carrier bound to it and registered
    /// with the set a major is lent (declared first, so it goes first),
    /// and a payload table.
    struct Heap {
        gc: MarkRegion<TestModel>,
        mutators: MutatorSet,
        mutator: TestCarrier,
        hosts: TestHosts,
    }

    impl Drop for Heap {
        fn drop(&mut self) {
            self.mutators = MutatorSet::new();
            // SAFETY: the set is cleared above.
            self.gc.unbind_mutator(unsafe { self.mutator.get_mut() });
        }
    }

    impl Heap {
        fn new() -> Self {
            let size = 2 << 20;
            let reservation = Reservation::new_in(Box::new(VecBacked), size, size).unwrap();
            let mut heap = Self {
                gc: MarkRegion::with_reservation(reservation).unwrap(),
                mutators: MutatorSet::new(),
                mutator: TestCarrier::new(),
                hosts: TestHosts::default(),
            };
            // SAFETY: not registered yet.
            heap.gc.bind_mutator(unsafe { heap.mutator.get_mut() });
            // SAFETY: a `TestCarrier` stays at its address for the heap's
            // life, and the set is cleared before it is unbound or dropped;
            // nothing takes `&mut` to it meanwhile.
            unsafe { heap.mutators.register(heap.mutator.ptr()) };
            heap
        }

        fn alloc(&self, kind: &KindLayout, len: usize) -> Word {
            let bytes = kind.size_for(len).unwrap();
            self.init(self.gc.alloc(self.mutator.get(), bytes), kind, len)
        }

        /// [`Self::alloc`] in the non-moving space.
        fn old(&self, kind: &KindLayout, len: usize) -> Word {
            let bytes = kind.size_for(len).unwrap();
            self.init(self.gc.alloc_old(self.mutator.get(), bytes), kind, len)
        }

        /// [`Self::alloc`] in the immortal space.
        fn immortal(&self, kind: &KindLayout, len: usize) -> Word {
            let bytes = kind.size_for(len).unwrap();
            self.init(self.gc.alloc_immortal(bytes), kind, len)
        }

        /// The new object of `kind` with a tail of `len` at `p`, its words
        /// fixnum 0 but its header, as a word.
        fn init(&self, p: std::ptr::NonNull<u8>, kind: &KindLayout, len: usize) -> Word {
            if kind.id == Pair::LAYOUT.id {
                // SAFETY: 16 new bytes of the spaces' data, unread.
                unsafe { init_pair(p, fixnum(0), fixnum(0)) };
            } else {
                // SAFETY: the object's new bytes of the spaces' data, unread.
                unsafe { init_headered(p, kind.id, len) };
            }
            let word = Word::from_raw(p.addr().get() as u64 | u64::from(kind.tag.bits()));
            self.gc.spaces().regions().stamped(word)
        }

        /// A procedure of the descriptor `code`, which counts `free.len()`,
        /// whose free variables are `free`.
        fn procedure(&self, code: Word, free: &[Word]) -> Word {
            let bytes = Proc::LAYOUT.size_for(free.len()).unwrap();
            let p = self.gc.alloc(self.mutator.get(), bytes);
            // SAFETY: the object's new bytes of the spaces' data, unread.
            unsafe { init_proc(p, code, free.len()) };
            let word = Word::from_raw(p.addr().get() as u64 | u64::from(Proc::LAYOUT.tag.bits()));
            let f = self.gc.spaces().regions().stamped(word);
            for (k, &w) in free.iter().enumerate() {
                self.set(f, 1 + k, w);
            }
            f
        }

        fn start(word: Word) -> Address {
            Address::new(Address::of_word(word).get())
        }

        fn set(&self, object: Word, k: usize, value: Word) {
            let at = Address::new(Self::start(object).get() + 8 * k);
            self.gc.spaces().regions().slot(at).store(value);
        }

        fn verify(&self, roots: &[Word], phase: VerifyPhase) -> VerifyReport {
            let provider = Words(roots.to_vec());
            let lent: [&dyn RootProvider<TestModel>; 1] = [&provider];
            let set = RootSet::default();
            let hosts: &dyn HostTable<TestModel> = &self.hosts;
            verify_with_hosts(
                self.gc.spaces(),
                &Roots::new(&lent, &set),
                phase,
                Some(hosts),
            )
        }

        fn major(&mut self, roots: &[Word]) {
            let provider = Words(roots.to_vec());
            let lent: [&dyn RootProvider<TestModel>; 1] = [&provider];
            let set = RootSet::default();
            self.gc.major(
                &mut self.mutators,
                &Roots::new(&lent, &set),
                &mut (),
                &mut WeakRegistry::with_hosts(&mut self.hosts),
            );
        }

        /// A small heap of every role: a vector holding a pair, an
        /// ephemeron, a code descriptor and a host object whose payload
        /// holds a pair. Answers the vector, the root of it all.
        fn graph(&mut self) -> Word {
            let pair = self.alloc(&Pair::LAYOUT, 0);
            let key = self.alloc(&Pair::LAYOUT, 0);
            let e = self.alloc(&Ephemeron::LAYOUT, 0);
            self.set(e, 1, key);
            self.set(e, 2, pair);
            let code = self.alloc(&CodeDesc::LAYOUT, 1);
            self.set(code, 6, pair);
            let held = self.alloc(&Pair::LAYOUT, 0);
            let h = self.alloc(&HostHandle::LAYOUT, 0);
            let (_, word) = self.hosts.add(h, vec![held]);
            self.set(h, 1, word);
            let v = self.alloc(&Vector::LAYOUT, 5);
            for (k, w) in [pair, key, e, code, h].into_iter().enumerate() {
                self.set(v, 1 + k, w);
            }
            v
        }
    }

    /// The offset of `kind`'s first field of `role`.
    fn offset_of(kind: &KindLayout, role: FieldRole) -> usize {
        kind.fields.iter().find(|f| f.role == role).unwrap().offset as usize
    }

    #[test]
    fn a_heap_of_every_role_verifies_clean_before_and_after_a_major() {
        let mut heap = Heap::new();
        let root = heap.graph();
        let before = heap.verify(&[root], VerifyPhase::BeforeMajor);
        assert!(before.is_clean(), "{:?}", before.violations);
        // The vector, two pairs, the ephemeron, the descriptor, the host
        // object and the payload's pair.
        assert_eq!(before.objects, 7);
        heap.major(&[root]);
        let after = heap.verify(&[root], VerifyPhase::AfterMajor);
        assert!(after.is_clean(), "{:?}", after.violations);
        assert_eq!(after.objects, 7);
        // Objects allocated since are unmarked, which only the phase after
        // a major reads.
        let fresh = heap.alloc(&Pair::LAYOUT, 0);
        heap.set(root, 1, fresh);
        assert!(heap.verify(&[root], VerifyPhase::BeforeMajor).is_clean());
    }

    /// A procedure (5c.4, #1055), sized by its descriptor's count: clean
    /// before and after a major, its descriptor and free variables reached
    /// and its granules counted as the marker marked them; one whose word
    /// 0 names no descriptor is no object.
    #[test]
    fn a_procedure_verifies_by_its_descriptor_s_count() {
        let mut heap = Heap::new();
        let code = heap.old(&CodeDesc::LAYOUT, 0);
        heap.set(code, std::mem::offset_of!(CodeDesc, meta) / 8, proc_meta(3));
        let free: Vec<Word> = (0..3).map(|_| heap.alloc(&Pair::LAYOUT, 0)).collect();
        let f = heap.procedure(code, &free);
        let before = heap.verify(&[f], VerifyPhase::BeforeMajor);
        assert!(before.is_clean(), "{:?}", before.violations);
        assert_eq!(before.objects, 5);
        heap.major(&[f]);
        let after = heap.verify(&[f], VerifyPhase::AfterMajor);
        assert!(after.is_clean(), "{:?}", after.violations);
        assert_eq!(after.objects, 5);
        let bad = heap.procedure(free[0], &[free[1]]);
        let report = heap.verify(&[bad], VerifyPhase::BeforeMajor);
        assert!(
            matches!(
                report.violations[..],
                [Violation::NotAnObject { from: None, word }] if word == bad
            ),
            "{:?}",
            report.violations
        );
    }

    #[test]
    fn a_word_naming_no_object_is_found_in_a_root_a_field_and_a_payload() {
        let mut heap = Heap::new();
        let root = heap.graph();
        let pair = heap.alloc(&Pair::LAYOUT, 0);
        // A headered tag on a pair: word 0 is no header.
        let bad = Word::from_raw(Heap::start(pair).get() as u64 | 0b1111);
        heap.set(root, 1, bad);
        let (_, word) = heap.hosts.add(root, vec![bad]);
        let h = heap.alloc(&HostHandle::LAYOUT, 0);
        heap.set(h, 1, word);
        heap.set(root, 2, h);
        let report = heap.verify(&[root, bad], VerifyPhase::BeforeMajor);
        let found: Vec<Option<Address>> = report
            .violations
            .iter()
            .map(|v| match *v {
                Violation::NotAnObject { from, word } if word == bad => from,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found.contains(&Some(Heap::start(root))));
        assert_eq!(found.iter().filter(|f| f.is_none()).count(), 2);
    }

    /// 5b.1 (#1054): a poison word or a dead register's fill, in a field or
    /// a root, is reported where it is met.
    #[test]
    fn a_poison_or_dead_slot_word_is_reported() {
        let heap = Heap::new();
        let root = heap.alloc(&Vector::LAYOUT, 2);
        heap.set(root, 1, GC_POISON);
        heap.set(root, 2, DEAD_SLOT);
        let report = heap.verify(&[root, GC_POISON], VerifyPhase::BeforeMajor);
        let mut found = report.violations.clone();
        found.sort_by_key(|v| format!("{v:?}"));
        let from = Some(Heap::start(root));
        let mut expected = vec![
            Violation::Poison {
                from,
                word: GC_POISON,
            },
            Violation::Poison {
                from,
                word: DEAD_SLOT,
            },
            Violation::Poison {
                from: None,
                word: GC_POISON,
            },
        ];
        expected.sort_by_key(|v| format!("{v:?}"));
        assert_eq!(found, expected);
    }

    /// 5b.1's verifier control (#1054): once a major's poisoning sweep has
    /// run, a stale reference to a dead pair reaches its poisoned fields,
    /// and one to a dead vector names a poisoned header, which validation
    /// refuses. In CI's controls step.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poisoning sweep runs in check builds only"
    )]
    fn a_stale_reference_after_the_poisoning_sweep_is_reported() {
        let mut heap = Heap::new();
        let live = heap.alloc(&Pair::LAYOUT, 0);
        let pair = heap.alloc(&Pair::LAYOUT, 0);
        let vector = heap.alloc(&Vector::LAYOUT, 2);
        heap.major(&[live]);
        let report = heap.verify(&[live, pair, vector], VerifyPhase::BeforeMajor);
        let from = Some(Heap::start(pair));
        assert_eq!(
            report.violations,
            [
                Violation::NotAnObject {
                    from: None,
                    word: vector
                },
                Violation::Poison {
                    from,
                    word: GC_POISON
                },
                Violation::Poison {
                    from,
                    word: GC_POISON
                },
            ]
        );
    }

    /// In a check build, a reference to a granule freed and then allocated
    /// over is reported stale, and the object there is not walked from it
    /// (5b.1 PR 3, #1054).
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the stamp is a check build's"
    )]
    fn a_stale_reference_to_a_reused_granule_is_reported() {
        let mut heap = Heap::new();
        let live = heap.alloc(&Pair::LAYOUT, 0);
        let stale = heap.alloc(&Pair::LAYOUT, 0);
        for _ in 0..3 {
            heap.major(&[live]);
        }
        let fresh = (0..64)
            .map(|_| heap.alloc(&Pair::LAYOUT, 0))
            .find(|&w| Heap::start(w) == Heap::start(stale))
            .expect("the granule reused");
        let report = heap.verify(&[live, fresh, stale], VerifyPhase::BeforeMajor);
        assert_eq!(
            report.violations,
            [Violation::Stale {
                from: None,
                word: stale,
                granule: 2
            }]
        );
        assert_eq!(report.objects, 2);
    }

    #[test]
    fn a_fixnum_field_or_a_link_holding_a_reference_breaks_invariant_w() {
        let mut heap = Heap::new();
        let root = heap.graph();
        let pair = heap.alloc(&Pair::LAYOUT, 0);
        let code = heap.alloc(&CodeDesc::LAYOUT, 0);
        let e = heap.alloc(&Ephemeron::LAYOUT, 0);
        heap.set(root, 1, code);
        heap.set(root, 2, e);
        let meta = offset_of(&CodeDesc::LAYOUT, FieldRole::Fixnum);
        let link = offset_of(&Ephemeron::LAYOUT, FieldRole::Link);
        heap.set(code, meta / 8, pair);
        heap.set(e, link / 8, pair);
        let report = heap.verify(&[root], VerifyPhase::BeforeMajor);
        assert_eq!(
            report.violations,
            [
                Violation::NotAFixnum {
                    at: Address::new(Heap::start(e).get() + link),
                    word: pair,
                },
                Violation::NotAFixnum {
                    at: Address::new(Heap::start(code).get() + meta),
                    word: pair,
                },
            ]
        );
    }

    #[test]
    fn a_reached_object_marked_forwarded_is_found() {
        let mut heap = Heap::new();
        let root = heap.graph();
        let pair = heap.alloc(&Pair::LAYOUT, 0);
        heap.set(root, 1, pair);
        let regions = heap.gc.spaces().regions();
        regions.meta(Heap::start(pair)).set_state(STATE_FORWARDED);
        let report = heap.verify(&[root], VerifyPhase::BeforeMajor);
        assert_eq!(
            report.violations,
            [Violation::Forwarded {
                object: Heap::start(pair)
            }]
        );
    }

    #[test]
    fn after_a_major_an_object_it_did_not_reach_is_unmarked() {
        let mut heap = Heap::new();
        let root = heap.graph();
        let lost = heap.alloc(&Pair::LAYOUT, 0);
        heap.major(&[root]);
        // Only the phase after a major reads marks. `lost` died at the
        // major, so in a check build its two words are the poisoning
        // sweep's (5b.1), which is all the phase before a major reports.
        let before = heap.verify(&[lost], VerifyPhase::BeforeMajor);
        let poisoned = Violation::Poison {
            from: Some(Heap::start(lost)),
            word: GC_POISON,
        };
        let expected = if cfg!(any(debug_assertions, feature = "gc-check")) {
            vec![poisoned, poisoned]
        } else {
            Vec::new()
        };
        assert_eq!(before.violations, expected);
        let report = heap.verify(&[root, lost], VerifyPhase::AfterMajor);
        assert!(
            report.violations.contains(&Violation::Unmarked {
                object: Heap::start(lost)
            }),
            "{:?}",
            report.violations
        );
    }

    #[test]
    fn after_a_major_a_missing_end_bit_is_found() {
        let mut heap = Heap::new();
        let root = heap.graph();
        heap.major(&[root]);
        // The vector's last granule: 8 + 8 * 5 bytes, three granules.
        let last = Address::new(Heap::start(root).get() + 2 * GRANULE);
        heap.gc.spaces().regions().meta(last).fetch_and(!END);
        let report = heap.verify(&[root], VerifyPhase::AfterMajor);
        assert_eq!(
            report.violations,
            [Violation::MissingEnd {
                object: Heap::start(root)
            }]
        );
    }

    #[test]
    fn after_a_major_a_live_count_off_by_one_is_found() {
        let mut heap = Heap::new();
        let root = heap.graph();
        heap.major(&[root]);
        let regions = heap.gc.spaces().regions();
        let block = regions.block_of(Heap::start(root)).unwrap();
        let entry = regions.entry(block);
        let counted = entry.live_granules();
        entry.set_live_granules(counted + 1);
        let report = heap.verify(&[root], VerifyPhase::AfterMajor);
        assert_eq!(
            report.violations,
            [Violation::LiveCount {
                block: block.get(),
                counted: u32::from(counted) + 1,
                reached: u32::from(counted),
            }]
        );
    }

    #[test]
    fn without_a_table_host_fields_are_not_followed() {
        let mut heap = Heap::new();
        let root = heap.graph();
        let provider = Words(vec![root]);
        let lent: [&dyn RootProvider<TestModel>; 1] = [&provider];
        let set = RootSet::default();
        let report = verify(
            heap.gc.spaces(),
            &Roots::new(&lent, &set),
            VerifyPhase::BeforeMajor,
        );
        assert!(report.is_clean());
        // All but the payload's pair.
        assert_eq!(report.objects, 6);
    }

    /// 5c.1 (#1055): the verifier walks an immortal object, counts no mark
    /// of it, and reports a reference it holds to anything mortal, a
    /// small or an old object's, directly or through its payload (M1); an
    /// old object is checked after a major as a small one is.
    #[test]
    fn an_immortal_object_holding_a_mortal_reference_is_reported() {
        let mut heap = Heap::new();
        let inner = heap.immortal(&Pair::LAYOUT, 0);
        let clean = heap.immortal(&Vector::LAYOUT, 2);
        heap.set(clean, 1, inner);
        heap.set(clean, 2, fixnum(7));
        let small = heap.alloc(&Pair::LAYOUT, 0);
        let old = heap.old(&Pair::LAYOUT, 0);
        heap.set(old, 0, clean);
        heap.set(small, 1, old);
        heap.major(&[small]);
        let report = heap.verify(&[small], VerifyPhase::AfterMajor);
        assert_eq!(report.violations, []);
        assert_eq!(
            report.objects, 4,
            "the old pair, the small one and both immortals"
        );
        // An immortal holding the small pair, and one whose payload holds
        // the old pair.
        let dirty = heap.immortal(&Vector::LAYOUT, 1);
        heap.set(dirty, 1, small);
        let h = heap.immortal(&HostHandle::LAYOUT, 0);
        let (_, word) = heap.hosts.add(h, vec![old]);
        heap.set(h, 1, word);
        let report = heap.verify(&[dirty, h], VerifyPhase::BeforeMajor);
        assert_eq!(
            report.violations,
            [
                Violation::ImmortalToMortal {
                    from: Heap::start(h),
                    word: old
                },
                Violation::ImmortalToMortal {
                    from: Heap::start(dirty),
                    word: small
                },
            ]
        );
    }

    /// Large objects (5d.1, #1056): walked and checked as the small ones
    /// are, before a major and after it, and one the major kept that the
    /// roots no longer reach found by the runs it kept, as a block's count
    /// finds a small one.
    #[test]
    fn a_large_object_verifies_and_one_unreached_is_reported() {
        let mut heap = Heap::new();
        let pair = heap.alloc(&Pair::LAYOUT, 0);
        let v = heap.alloc(&Vector::LAYOUT, 1100);
        heap.set(v, 1100, pair);
        let before = heap.verify(&[v], VerifyPhase::BeforeMajor);
        assert!(before.is_clean(), "{:?}", before.violations);
        assert_eq!(before.objects, 2);
        heap.major(&[v]);
        let after = heap.verify(&[v], VerifyPhase::AfterMajor);
        assert!(after.is_clean(), "{:?}", after.violations);
        assert_eq!(after.objects, 2);
        let object = Heap::start(v);
        let unreached = heap.verify(&[pair], VerifyPhase::AfterMajor);
        assert_eq!(unreached.violations, [Violation::UnreachedLarge { object }]);
        let last = Address::new(object.get() + 550 * GRANULE);
        heap.gc.spaces().regions().meta(last).fetch_and(!END);
        let endless = heap.verify(&[v], VerifyPhase::AfterMajor);
        assert_eq!(endless.violations, [Violation::MissingEnd { object }]);
    }

    /// A reference to a large object a major freed is reported, as one to a
    /// small object is (5d.1, #1056).
    #[test]
    fn a_stale_reference_to_a_freed_run_is_reported() {
        let mut heap = Heap::new();
        let stale = heap.alloc(&Vector::LAYOUT, 1100);
        let holder = heap.alloc(&Pair::LAYOUT, 0);
        heap.major(&[holder]);
        heap.set(holder, 0, stale);
        let report = heap.verify(&[holder], VerifyPhase::BeforeMajor);
        assert!(
            matches!(
                report.violations[..],
                [Violation::NotAnObject { word, .. }] if word == stale
            ),
            "{:?}",
            report.violations
        );
    }
}
