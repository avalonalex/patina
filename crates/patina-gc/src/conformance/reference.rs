//! The suite's reference collector (`PRD/GC_PRD.md` §14, row 24's ruling of
//! 2026-11-28 on #782; 5a.8 on #1053): complete, test-only, and naive on
//! purpose, so that the completeness obligations are checked against two
//! implementations.
//!
//! It shares no tracing code with the marker (`space::marker`): it reads
//! an object's kind, size and fields from the layout table itself, keeps
//! its own work list, and resolves ephemerons and host payloads by looking
//! at every one still waiting, in rounds, until a round adds nothing, the
//! fixpoint #130 broke and #609 asks to be linear. What it shares with
//! `MarkRegion` is the space: the retire, catch-up sweep and flip before
//! marking ([`Spaces::begin_major`]), the mark bits an object's extent
//! takes ([`Spaces::mark_object`]), and the classification after
//! ([`Spaces::classify_rest`], [`Spaces::sweep_large`]), so its marks free what `MarkRegion`'s would.

use super::{Outcome, UnderTest, marked, start_of};
use crate::collector::MutatorSet;
use crate::collector::WeakRegistry;
use crate::host::HostId;
use crate::layout::{
    FieldRole, GRANULE, HeaderRule, KindLayout, Tag, TagDispatch, TailLength, TailRole,
};
use crate::mark_region::{EpilogueStep, STEPS};
use crate::reservation::Reservation;
use crate::roots::Roots;
use crate::slot::HeapSlot;
use crate::space::sos::Spaces;
use crate::test_model::{Name, TABLE, TestModel};
use crate::visit::{RootPass, SlotVisitor};
use crate::weak::HostTable;
use crate::word::{Address, BWP, Word};

/// The reference collector.
pub(crate) struct Reference {
    spaces: Spaces,
}

/// An object as the reference reads it.
struct Object {
    start: Address,
    granules: u32,
    kind: &'static KindLayout,
    len: usize,
}

/// The object `word` names, read from the table: `None` for an immediate.
/// The suite shows it no stale word, so it validates no more than that.
fn object(spaces: &Spaces, word: Word) -> Option<Object> {
    if word.raw() & 0b100 == 0 || word == BWP {
        return None;
    }
    let start = start_of(word);
    let tag = Tag::new((word.raw() & 0xF) as u8);
    let (kind, len) = match TABLE.dispatch(tag) {
        TagDispatch::Unused => return None,
        TagDispatch::Kind(id) => {
            let kind = TABLE.kind(id);
            // A headerless kind with a tail takes its length from the
            // object its word 0 names (5c.4, #1055), read here as any other
            // object is.
            let len = match kind.tail {
                Some(tail) => {
                    let TailLength::Referent(rule) = tail.length else {
                        return None;
                    };
                    let referent = object(spaces, spaces.regions().slot(start).load())?;
                    if referent.kind.id != rule.of {
                        return None;
                    }
                    let at = Address::new(referent.start.get() + rule.offset as usize);
                    rule.length_in(spaces.regions().slot(at).load()) as usize
                }
                None => 0,
            };
            (kind, len)
        }
        TagDispatch::ByHeaderType => {
            let header = spaces.regions().slot(start).load().raw();
            let kind = TABLE.kind(TABLE.kind_by_type_code((header >> 8) as u8)?);
            let len = if kind.tail.is_some() {
                (header >> 16) as usize
            } else {
                0
            };
            (kind, len)
        }
    };
    debug_assert!(
        matches!(kind.header, HeaderRule::Typed { .. }) || kind.tail.is_some() || len == 0
    );
    let granules = (kind.size_for(len)? / GRANULE) as u32;
    Some(Object {
        start,
        granules,
        kind,
        len,
    })
}

/// A visitor that collects what is reported to it, all of it strong.
#[derive(Default)]
struct Gather {
    words: Vec<Word>,
    hosts: Vec<HostId>,
    walks: (),
}

// SAFETY: test-only. It reads each slot's word and writes none (clause 1),
// answers its own walk state (2), and lends no heap (3).
unsafe impl SlotVisitor<TestModel> for Gather {
    fn slot(&mut self, slot: &HeapSlot) {
        self.words.push(slot.load());
    }

    fn pinned(&mut self, word: Word) {
        self.words.push(word);
    }

    fn host(&mut self, id: HostId) {
        self.hosts.push(id);
    }

    fn ephemeron(&mut self, _: Address, key: &HeapSlot, datum: &HeapSlot) {
        // Reported by no root or payload of the suite's; strong if it were.
        self.words.push(key.load());
        self.words.push(datum.load());
    }

    fn walks(&mut self) -> &mut () {
        &mut self.walks
    }
}

impl Reference {
    fn slot(&self, start: Address, offset: usize) -> &HeapSlot {
        self.spaces
            .regions()
            .slot(Address::new(start.get() + offset))
    }

    /// Mark what `work` names and everything it reaches by strong edges;
    /// record each ephemeron and host field met.
    fn search(&self, work: &mut Vec<Word>, ephemerons: &mut Vec<Address>, hosts: &mut Vec<Word>) {
        while let Some(word) = work.pop() {
            // An immortal object is never marked nor traced (5c.1, #1055).
            if self.spaces.regions().is_immortal(word) {
                continue;
            }
            let Some(obj) = object(&self.spaces, word) else {
                continue;
            };
            if self.spaces.mark_object(obj.start, obj.granules).is_none() {
                continue;
            }
            for field in obj.kind.fields {
                let at = field.offset as usize;
                match field.role {
                    FieldRole::Value => work.push(self.slot(obj.start, at).load()),
                    FieldRole::EphemeronKey => ephemerons.push(obj.start),
                    FieldRole::Host => hosts.push(self.slot(obj.start, at).load()),
                    FieldRole::Header
                    | FieldRole::Fixnum
                    | FieldRole::Entry
                    | FieldRole::EphemeronDatum
                    | FieldRole::Link
                    | FieldRole::Raw => {}
                }
            }
            if let Some(tail) = obj.kind.tail
                && tail.role == TailRole::Values
            {
                for k in 0..obj.len {
                    work.push(self.slot(obj.start, tail.offset as usize + 8 * k).load());
                }
            }
        }
    }

    /// Whether an ephemeron holds the key `word` though nothing else does: a
    /// name, which can be made again (§9.5). Asked of the kind the table
    /// gives, not of the model's `holds_key`, which the marker asks.
    fn held(&self, word: Word) -> bool {
        object(&self.spaces, word).is_some_and(|key| key.kind.id == Name::KIND)
    }

    /// Whether `word` is an immediate, or names an object marked this
    /// epoch.
    fn reached(&self, word: Word) -> bool {
        object(&self.spaces, word).is_none_or(|_| marked(&self.spaces, word))
    }
}

impl UnderTest for Reference {
    const COMPLETES: bool = true;
    const LINEAR: bool = false;
    const MARKS: bool = true;

    fn with_reservation(reservation: Reservation) -> Self {
        Self {
            spaces: Spaces::new(reservation).expect("a block"),
        }
    }

    fn spaces(&self) -> &Spaces {
        &self.spaces
    }

    fn collect(
        &mut self,
        mutators: &mut MutatorSet,
        roots: &Roots<'_, TestModel>,
        weak: &mut WeakRegistry<'_, TestModel>,
    ) -> Outcome {
        let WeakRegistry { finals, hosts } = weak;
        let hosts = hosts.as_deref_mut().expect("the suite lends a table");
        assert!(roots.ready());
        let buffers: Vec<_> = mutators.mutators().map(|m| self.spaces.local(m)).collect();
        self.spaces.begin_major(&buffers);
        let mut gather = Gather::default();
        roots.for_each(|provider| provider.trace_roots(RootPass::Major, &mut gather));
        assert!(gather.hosts.is_empty(), "a root reported a payload");
        let mut work = gather.words;
        let mut ephemerons = Vec::new();
        let mut host_words = Vec::new();
        let mut steps = Vec::new();
        let mut looks = 0u64;
        let (key_at, datum_at, link_at) = crate::test_model::Ephemeron::LAYOUT
            .ephemeron_offsets()
            .expect("the model's ephemeron");
        for step in STEPS {
            match step {
                EpilogueStep::Trace => self.search(&mut work, &mut ephemerons, &mut host_words),
                EpilogueStep::Fixpoint => {
                    // Rounds over every ephemeron and payload still
                    // waiting, until one adds nothing.
                    let mut traced: Vec<HostId> = Vec::new();
                    let mut waiting: Vec<Address> = Vec::new();
                    loop {
                        waiting.append(&mut ephemerons);
                        looks += waiting.len() as u64;
                        waiting.retain(|&e| {
                            let key = self.slot(e, key_at as usize).load();
                            let live = self.reached(key) || self.held(key);
                            if live {
                                work.push(key);
                                work.push(self.slot(e, datum_at as usize).load());
                            }
                            !live
                        });
                        for &word in &host_words {
                            let edges: &dyn HostTable<TestModel> = hosts;
                            if let Some(id) = edges.id_of(word)
                                && !traced.contains(&id)
                            {
                                traced.push(id);
                                let mut g = Gather::default();
                                edges.trace(id, &mut g);
                                assert!(g.hosts.is_empty(), "a payload reported a payload");
                                work.extend(g.words);
                            }
                        }
                        if work.is_empty() {
                            break;
                        }
                        self.search(&mut work, &mut ephemerons, &mut host_words);
                    }
                    ephemerons = waiting;
                }
                EpilogueStep::BreakEphemerons => {
                    for &e in &ephemerons {
                        self.slot(e, key_at as usize).store(BWP);
                        self.slot(e, datum_at as usize).store(BWP);
                        self.slot(e, link_at as usize).store(Word::from_raw(0));
                    }
                }
                EpilogueStep::PruneTables => {
                    let dead =
                        HostTable::<TestModel>::prune(hosts, &mut |owner| self.reached(owner));
                    finals.queue_found(&dead);
                }
                EpilogueStep::Finalization => {
                    finals.classify_major(|word, _, _| self.reached(word));
                }
                EpilogueStep::PostPause => {
                    self.spaces.classify_rest();
                    self.spaces.sweep_large();
                }
                _ => {}
            }
            steps.push(step);
        }
        Outcome {
            complete: true,
            steps,
            ephemeron_work: Some(looks),
        }
    }

    fn kept(&self, object: Word) -> bool {
        marked(&self.spaces, object)
    }
}
