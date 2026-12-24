//! The marker of a major collection (GC stage 5a.6, #1053; `PRD/GC_PRD.md`
//! §9.1, §9.3): it marks every object of the small-object space reachable
//! from the words it is shown, through the layout table, with a bounded
//! stack.
//!
//! **Order.** An object is marked before it is pushed, so a scan pushes it
//! at most once, and a child that is an immediate, outside the space or
//! marked already is never pushed; a rescan (below) visits every object of
//! its block the epoch marked again. Scanning an object continues with its first
//! child marked by the scan and pushes the others: a pair's first child is
//! its car, so a pair pushes its cdr and continues with its car, and the
//! stack is bounded by how deep cars nest, not by how long a list is. A
//! tail of values longer than [`CHUNK`] words is scanned [`CHUNK`] words at
//! a time, the rest of it one range entry on the stack.
//!
//! **Overflow** (decision 6 of 5a.6's plan on #1053). The stack holds at
//! most its cap (decision 7: `max(1 MiB, committed block bytes / 32)` of
//! entries, grown on demand, so that 300 heaps alive at once reserve
//! nothing). An object that would pass the cap is already marked, so it is
//! set aside instead: its block's `RESCAN` flag is set, and the block joins
//! the rescan list only where the flag went from 0 to 1. Once the stack is
//! empty the marker takes a flagged block, clears its flag before it scans
//! it, and traces every object of it the epoch marked, by its start bytes,
//! each to the first `END` at or after its start; an object marked during
//! the rescan that overflows again sets the flag again, and the block is
//! rescanned again. When the stack and the rescan list are both empty, the
//! walk state is drained ([`ObjectModel::drain_walks`]); the marking ends
//! when all three are.
//!
//! A large object (5d.1, #1056) that would pass the cap is not rescanned:
//! its entry, with what is left of its tail, goes on a list beside the
//! stack, unbounded, since an object has one entry at a time and each is
//! over 8 KiB: at most 24 B for each, under 0.3% of the bytes it stands
//! for.
//!
//! **A rescan has no reference, so no tag** (decision 5). A start granule
//! whose word 0 is a header with a type code the table knows is that kind's
//! object, its extent validated as `object_at` validates one (its size for
//! the header, inside the block, `Regions::span_of`); any other is a
//! headerless one, each of whose words to the `END` is traced as a value,
//! which `LayoutTable::new` makes exact until 5c: a headerless kind holds
//! only value and fixnum words. A stale word (decision 3) may have marked a
//! granule whose word 0 only looks like a header, or planted an `END`
//! inside a live object; the rescan still reads nothing outside the block,
//! and it traces a live headered object to its header's extent.
//!
//! **What each role does:** a value is marked; a host id a trace reports,
//! and a host field's word, are recorded, and step 2's fixpoint
//! ([`Marker::fixpoint`]) has the embedder's table decode each word and
//! trace each payload once (5a.7's PR 3); a header, a fixnum, a link, a raw
//! word and a pointer-free kind's tail are never read as references.
//!
//! **Ephemerons, by key** (5a.7, #1053; §9.5). An ephemeron whose key is
//! live has its datum traced. One whose key is not live yet waits on it:
//! it is chained through its link word to the key's other waiters, a map
//! holds the chain's first ephemeron by the key's start, and the key's
//! start byte gets `KEYHINT`. Marking a key whose byte holds `KEYHINT`
//! clears the bit and queues its chain ([`Marker::fixpoint`] traces the
//! datums), so a key is looked up once however many ephemerons wait on it,
//! and the work on a chain of ephemerons is linear in either order. What
//! still waits when nothing is left to mark has a dead key, and
//! [`Marker::break_ephemerons`] writes `BWP` into its key and datum. A link
//! holds the next ephemeron's address, 16-aligned and so of a fixnum's
//! tag, or [`END_OF_CHAIN`], and is fixnum 0 again once the ephemeron is
//! resolved or broken; a key validation refuses is live, and one the model
//! says every reference holds ([`ObjectModel::holds_key`]) is marked with the
//! datum. An ephemeron a
//! provider reports is weak only where its address is one the table
//! validates as an ephemeron and the slots lent are its own; any other
//! report is marked strongly and counted.
//!
//! **A foreign space** (5a.12c's groundwork, `crate::foreign`). Where one
//! is lent, a reference the blocks refuse is the foreign space's to mark: a
//! word it marks is queued, unbounded, and traced through it with the
//! marker as its visitor once the stack and the rescans are done. While
//! the space traces it is lent out, so the foreign words its trace reports
//! are kept and marked when it returns. A foreign ephemeron is resolved by
//! the marker, not traced. Any wait with a foreign side (a foreign key, or
//! a foreign ephemeron on a block key) is parked by the key's word in a
//! [`PendingKeys`], a block key by its start, which also gets `KEYHINT`;
//! a block ephemeron parked so holds [`FOREIGN_WAIT`] in its link, so a
//! rescan does not park it twice. Step 2 resolves what a mark woke, step 3
//! breaks the rest, the foreign ones through the space.

use crate::foreign::{ForeignSpace, ForeignVisitor, NoForeign};
use crate::host::HostId;
use crate::layout::{
    FieldRole, GRANULE, HeaderRule, KindId, ObjectModel, TagDispatch, TailLength, TailRole,
};
use crate::meta::{END, HASH_MOVED, KEYHINT, STATE};
use crate::pending::PendingKeys;
use crate::slot::HeapSlot;
use crate::space::blocks::{BlockIndex, GRANULES_PER_BLOCK, block_flags, space_id};
use crate::space::mark::{HEADER_LOW, ObjSpan, Refusal, checked_value};
use crate::space::sos::Spaces;
use crate::visit::SlotVisitor;
use crate::weak::HostTable;
use crate::word::{Address, BWP, Word};
use rustc_hash::FxHashMap;

/// The link word of the last ephemeron of a chain: fixnum 1. A link at rest
/// is fixnum 0, and one inside a chain names an ephemeron's 16-aligned
/// start, so the three never meet.
pub(crate) const END_OF_CHAIN: Word = Word::from_raw(1 << 3);

/// A link word at rest: fixnum 0.
const AT_REST: Word = Word::from_raw(0);

/// The link word of a block ephemeron parked on a foreign key, in the
/// marker's [`PendingKeys`] rather than in a chain: fixnum 2.
pub(crate) const FOREIGN_WAIT: Word = Word::from_raw(2 << 3);

/// The words of a tail of values a scan takes at a time: a longer tail is
/// scanned in chunks, its rest one range entry (§9.3).
pub(crate) const CHUNK: u32 = 256;

/// The kinds a table may hold, a `u8`'s values: the marker's counts by
/// kind (5c.4, #1055).
pub(crate) const KINDS: usize = 256;

/// The least the stack's cap is, in bytes: 1 MiB (decision 7).
const CAP_FLOOR_BYTES: usize = 1 << 20;

/// What the marker counted in one marking.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkCounts {
    /// Objects it marked: the sum of its counts by kind
    /// ([`MarkRegion::last_marked_of`](crate::MarkRegion::last_marked_of)).
    pub marked_objects: u64,
    /// The granules of those objects, summed by kind as they are.
    pub marked_granules: u64,
    /// The large objects among them (5d.1, #1056).
    pub large_objects: u64,
    /// The most entries the stack held at once.
    pub stack_peak: usize,
    /// Objects set aside because the stack was at its cap.
    pub overflows: u64,
    /// Blocks rescanned.
    pub rescanned_blocks: u64,
    /// The granules the rescans walked: 2048 a block.
    pub rescanned_granules: u64,
    /// Words of a reference's tag that validation refused
    /// ([`Regions::object_at`](crate::space::Regions)): outside the space,
    /// on a free block, or with a header the table does not know.
    pub refused_words: u64,
    /// Ephemerons met, by a scan or a report, each time met.
    pub ephemerons_scanned: u64,
    /// Ephemerons chained to wait on their key.
    pub ephemerons_pended: u64,
    /// Chains queued because their key was marked: one per key, however
    /// many ephemerons wait on it.
    pub chains_woken: u64,
    /// Ephemerons whose datum a woken chain traced.
    pub ephemerons_woken: u64,
    /// Ephemerons broken: their key and datum `BWP`.
    pub ephemerons_broken: u64,
    /// Reports of an ephemeron validation refused, marked strongly.
    pub strong_ephemerons: u64,
    /// Ephemerons' keys validation refused, taken as live.
    pub foreign_keys: u64,
    /// Host payloads traced, each once per marking.
    pub hosts_traced: u64,
    /// What went untraced for want of a table: each payload a trace
    /// reported, once, and each host field's word as often as a scan met
    /// it.
    pub hosts_untraced: u64,
    /// Host fields' words the table decoded to no payload.
    pub stale_host_words: u64,
    /// Objects of the foreign space it marked.
    pub foreign_marked: u64,
    /// References to immortal objects it met, each time met: live, and
    /// neither marked nor traced (5c.1, #1055).
    pub immortal_refs: u64,
}

/// What one marking marked of one kind (5c.4, #1055): the marker counts
/// by kind, and its totals are the sums.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KindMarks {
    /// Objects of the kind it marked.
    pub objects: u64,
    /// Their granules.
    pub granules: u64,
}

/// One entry of the mark stack.
#[derive(Clone, Copy, Debug)]
enum Entry {
    /// An object marked and not yet scanned.
    Object(ObjSpan),
    /// The rest of an object's tail of values, from word `next` of it.
    Range { span: ObjSpan, next: u32 },
}

/// The ephemerons waiting in one marking.
#[derive(Debug, Default)]
struct Pending {
    /// Each key not yet marked, by its start, with the first ephemeron of
    /// the chain waiting on it. Hashed as [`PendingKeys`] hashes: a key is an
    /// address, and one is inserted and removed for each chain of a marking.
    heads: FxHashMap<usize, Address>,
    /// Chains whose key was marked since, by their first ephemeron, for
    /// [`Marker::fixpoint`].
    woken: Vec<Address>,
}

/// Where an ephemeron's key is.
enum Key {
    /// Marked this epoch, immediate, or a word validation refuses.
    Live,
    /// An object of the space not marked yet, at this start.
    Waiting(Address),
    /// An object of the space not marked yet, which every reference holds
    /// ([`ObjectModel::holds_key`]): to be marked with the datum.
    Held(Word),
    /// An object of the foreign space not marked yet, by its word.
    Foreign(Word),
}

/// The stack's cap in entries for spaces that have committed `blocks`
/// blocks: `max(1 MiB, their bytes / 32)` of entries (decision 7).
pub(crate) fn default_cap(blocks: u32) -> usize {
    let bytes = (blocks as usize * crate::space::blocks::BLOCK / 32).max(CAP_FLOOR_BYTES);
    bytes / size_of::<Entry>()
}

/// What [`Marker::met`] finds at a word's granule.
enum Met {
    /// Marked already, or immortal: nothing left to do.
    Done,
    /// An unmarked object of a plain kind, or a run, validated.
    Plain(ObjSpan),
    /// Neither: the general path's to validate.
    Other,
}

/// The slots of [`Marker`]'s cache of block references marked.
const RECENT: usize = 16;

/// `word`'s slot in [`Marker`]'s cache: the address's granule number,
/// modulo [`RECENT`].
#[inline(always)]
fn recent_slot(word: Word) -> usize {
    (word.raw() >> 4) as usize & (RECENT - 1)
}

/// The size of the counted objects ([`crate::layout::Plain`]) of one referent:
/// what validating the first of them this marking met found (5d.5, #1056).
#[derive(Clone, Copy)]
struct Counted {
    /// Their word 0, which names the referent.
    first: Word,
    /// Their granules, without a moved hash's.
    granules: u16,
    /// Their kind's index; [`Counted::NONE`]'s is no kind's, a table holding
    /// at most 255.
    kind: u8,
}

impl Counted {
    const NONE: Self = Self {
        first: Word::from_raw(0),
        granules: 0,
        kind: u8::MAX,
    };
}

/// The marker of one major collection over `spaces`, at the epoch
/// [`Spaces::begin_major`] set. It is shown words as a [`SlotVisitor`],
/// marks what they reach as it goes, and [`Self::drain`] finishes the
/// marking.
pub(crate) struct Marker<'a, M: ObjectModel, F: ForeignSpace<M> = NoForeign> {
    spaces: &'a Spaces,
    walks: &'a mut M::Walks,
    stack: Vec<Entry>,
    cap: usize,
    rescan: Vec<BlockIndex>,
    /// Large objects set aside because the stack was at its cap, each with
    /// what is left of it (5d.1, #1056).
    large_aside: Vec<Entry>,
    counts: MarkCounts,
    /// Host payloads to trace, each queued once.
    host_queue: Vec<HostId>,
    /// One bit per host payload slot: queued this marking.
    host_seen: Vec<u64>,
    /// Host fields' words to decode.
    host_words: Vec<Word>,
    /// Whether a payload's trace is running, in which no id may be
    /// reported (`HostTable`' contract): check and test builds.
    #[cfg(any(test, debug_assertions, feature = "gc-check"))]
    in_payload: bool,
    pending: Pending,
    /// The foreign space, where one is lent; `None` while its own trace
    /// runs ([`Self::foreign_lent`]).
    foreign: Option<&'a mut F>,
    /// Whether the foreign space is lent out to its own trace.
    foreign_lent: bool,
    /// Foreign words marked and not yet traced.
    foreign_queue: Vec<Word>,
    /// Foreign words the foreign space's trace reported, to mark when it
    /// returns.
    foreign_reported: Vec<Word>,
    /// Ephemerons in the blocks met by a drain inside a foreign trace
    /// ([`Self::push_from_foreign`]), whose keys may be the lent space's,
    /// which cannot answer then: scanned once the trace returns.
    after_trace: Vec<Entry>,
    /// Every wait with a foreign side, by its key's word or, for a block
    /// key, its start.
    foreign_waits: PendingKeys,
    /// The last reference [`Self::root`] marked, whose repeats need
    /// nothing: a walk of frames reports one word again and again, a
    /// deep recursion's closure in each frame. Marking is monotonic, so a
    /// word marked once this marking stays marked; 0, a fixnum's word,
    /// until the first.
    last_root: Word,
    /// What it marked, by its kind's index: what [`Self::counts`] sums
    /// into `marked_objects` and `marked_granules`, counted in their stead
    /// with as many writes, so that an embedder reads what each kind kept
    /// (core's pairs apart from its closures; 5c.4, #1055). A table holds
    /// at most 255 kinds, so a kind's `u8` index needs no bounds check.
    by_kind: [KindMarks; KINDS],
    /// Block references this marking has located and marked, by a hash of
    /// the word ([`recent_slot`]): a repeat needs no lookup, since marking
    /// is monotonic and what marking it did is done, as for
    /// [`Self::last_root`]. Pairs take their own fast path and are not
    /// kept. Core's code descriptors made it worth having (5c.3, #1055):
    /// a retained continuation copies a descriptor's word into every frame,
    /// and validating each by its header cost `ctakdeep` a tenth of its
    /// instructions where an arena slot's bit test had cost next to
    /// nothing. 0, a fixnum's word, in every slot until it is filled.
    recent: [Word; RECENT],
    /// The sizes this marking has found of objects their referents count, by
    /// a hash of the referent's word ([`recent_slot`]). A program has many
    /// records of a type and closures of a procedure, and each was sized
    /// afresh, its referent validated as an object of its own: a record cost
    /// 1.7 times what a vector of its shape did to mark (5d.5, #1056). A
    /// marking frees nothing, and nothing writes a count while it runs, so
    /// what the first one's validation found holds for the rest.
    counted: [Counted; RECENT],
}

impl<'a, M: ObjectModel> Marker<'a, M> {
    /// A marker over `spaces`, draining `walks`, with the default cap.
    #[cfg(test)]
    pub(crate) fn new(spaces: &'a Spaces, walks: &'a mut M::Walks) -> Self {
        Self::lent(spaces, walks, None, None)
    }

    /// A marker with a cap of `cap` entries, at least 1: the tests' small
    /// caps, which make it overflow.
    #[cfg(test)]
    pub(crate) fn with_cap(spaces: &'a Spaces, walks: &'a mut M::Walks, cap: usize) -> Self {
        Self::lent(spaces, walks, Some(cap), None)
    }
}

impl<'a, M: ObjectModel, F: ForeignSpace<M>> Marker<'a, M, F> {
    /// A marker that marks the references the blocks refuse in `space`,
    /// with the default cap: one of the space's type, so that the space's
    /// trace and the marker's mark of each child it reports inline into one
    /// loop (the study on #1053, 2026-12-15).
    #[cfg(test)]
    pub(crate) fn with_foreign(
        spaces: &'a Spaces,
        walks: &'a mut M::Walks,
        space: &'a mut F,
    ) -> Self {
        Self::lent(spaces, walks, None, Some(space))
    }

    /// A marker with a cap of `cap` entries, at least 1, or the default
    /// where `None`, lent `foreign` where `Some`.
    pub(crate) fn lent(
        spaces: &'a Spaces,
        walks: &'a mut M::Walks,
        cap: Option<usize>,
        foreign: Option<&'a mut F>,
    ) -> Self {
        let cap = cap.unwrap_or_else(|| default_cap(spaces.pool().committed_blocks()));
        assert!(cap >= 1, "a mark stack of no entries");
        const { assert!(M::FOREIGN_TAGS & 1 == 0, "a foreign tag of 0, a fixnum's") };
        for tag in (0..16).filter(|tag| tag & Self::REFERENCE_BITS == 0) {
            assert!(
                !M::is_reference(Word::from_raw(tag)),
                "tag {tag:#06b} names an object, which `scan_run` passes over"
            );
        }
        Self {
            spaces,
            walks,
            stack: Vec::new(),
            cap,
            rescan: Vec::new(),
            large_aside: Vec::new(),
            counts: MarkCounts::default(),
            host_queue: Vec::new(),
            host_seen: Vec::new(),
            host_words: Vec::new(),
            #[cfg(any(test, debug_assertions, feature = "gc-check"))]
            in_payload: false,
            pending: Pending::default(),
            foreign,
            foreign_lent: false,
            foreign_queue: Vec::new(),
            foreign_reported: Vec::new(),
            after_trace: Vec::new(),
            foreign_waits: PendingKeys::default(),
            last_root: Word::from_raw(0),
            by_kind: [KindMarks::default(); KINDS],
            recent: [Word::from_raw(0); RECENT],
            counted: [Counted::NONE; RECENT],
        }
    }

    /// The foreign space it was lent, for the steps after marking.
    pub(crate) fn foreign_mut(&mut self) -> Option<&mut F> {
        debug_assert!(!self.foreign_lent);
        self.foreign.as_deref_mut()
    }

    /// What it has counted so far.
    pub(crate) fn counts(&self) -> MarkCounts {
        let (objects, granules) = self
            .by_kind
            .iter()
            .fold((0, 0), |(o, g), k| (o + k.objects, g + k.granules));
        MarkCounts {
            marked_objects: objects,
            marked_granules: granules,
            ..self.counts
        }
    }

    /// What it has marked so far, by kind's index.
    pub(crate) fn kind_counts(&self) -> &[KindMarks; KINDS] {
        &self.by_kind
    }

    /// Queue the host payload `id` names for the fixpoint, once per
    /// marking however often it is shown: a rescan meets an owner again,
    /// and a payload may be reached through several.
    fn queue_host(&mut self, id: HostId) {
        let (word, bit) = (id.index() as usize / 64, id.index() % 64);
        if word >= self.host_seen.len() {
            self.host_seen.resize(word + 1, 0);
        }
        if self.host_seen[word] & (1 << bit) == 0 {
            self.host_seen[word] |= 1 << bit;
            self.host_queue.push(id);
        }
    }

    /// Finish the marking: scan the stack until it is empty, then rescan a
    /// flagged block, then drain the walk state, until none of the three
    /// has work.
    pub(crate) fn drain(&mut self) {
        loop {
            self.drain_stack();
            if let Some(block) = self.rescan.pop() {
                self.rescan_block(block);
                continue;
            }
            if let Some(entry) = self.large_aside.pop() {
                self.push(entry);
                continue;
            }
            if let Some(word) = self.foreign_queue.pop() {
                self.scan_foreign(word);
                continue;
            }
            if M::drain_walks(self) {
                continue;
            }
            break;
        }
    }

    /// A foreign object marked: an ephemeron resolved, anything else traced
    /// through the space, which is lent out meanwhile.
    fn scan_foreign(&mut self, word: Word) {
        let space = self
            .foreign
            .take()
            .expect("a foreign word with no foreign space");
        match space.ephemeron(word) {
            Some(pair) => {
                self.foreign = Some(space);
                if let Some((key, datum)) = pair {
                    self.meet_foreign_ephemeron(word, key, datum);
                }
            }
            None => {
                self.foreign_lent = true;
                space.trace(word, self);
                self.foreign_lent = false;
                self.foreign = Some(space);
                if !self.after_trace.is_empty() {
                    self.requeue_after_trace();
                }
                // Each was a reference the blocks refused when it was
                // reported, so it goes to the space without validating it
                // again; and the buffer keeps its capacity for the next.
                while let Some(reported) = self.foreign_reported.pop() {
                    self.mark_foreign(reported);
                }
            }
        }
    }

    /// A foreign ephemeron with its key and datum: the datum traced where
    /// the key is live, or else parked on the key.
    fn meet_foreign_ephemeron(&mut self, e: Word, key: Word, datum: Word) {
        self.counts.ephemerons_scanned += 1;
        match self.key(key) {
            Key::Live => self.root(datum),
            Key::Held(key) => {
                self.root(key);
                self.root(datum);
            }
            Key::Waiting(start) => {
                self.spaces.regions().meta(start).fetch_or(KEYHINT);
                self.foreign_waits
                    .park(Word::from_raw(start.get() as u64), e);
                self.counts.ephemerons_pended += 1;
            }
            Key::Foreign(key) => {
                self.foreign_waits.park(key, e);
                self.counts.ephemerons_pended += 1;
            }
        }
    }

    /// A waiter a mark woke: a foreign ephemeron's datum traced through
    /// what the space answers, or a block ephemeron's, its link put back at
    /// rest.
    fn resolve_foreign_wait(&mut self, waiter: Word) {
        self.counts.ephemerons_woken += 1;
        if M::is_reference(waiter) {
            let pair = self
                .foreign
                .as_deref()
                .expect("a foreign wait with no foreign space")
                .ephemeron(waiter);
            if let Some(Some((_, datum))) = pair {
                self.root(datum);
            }
        } else {
            let e = Address::new(waiter.raw() as usize);
            let (_, datum, link) = self.slots_of(e).expect("a parked ephemeron was validated");
            let regions = self.spaces.regions();
            regions.slot(link).store(AT_REST);
            self.root(regions.slot(datum).load());
        }
    }

    /// §9.9's step 2, the one fixpoint of ephemerons and host payloads:
    /// until nothing is left to do, trace the datums of a chain of
    /// ephemerons whose key was marked since they were chained, decode a
    /// host field's word through `hosts`, or trace a payload through it,
    /// draining after each chain and each payload, so that a key a payload
    /// reaches wakes its
    /// chain and a payload a datum reaches is traced, in either order:
    /// sequencing the weak kinds separately was a use-after-free (PRD §9.5's
    /// table, commit `1d18c49`). Each ephemeron's link goes back to
    /// fixnum 0. With no table, what the marking recorded of host payloads
    /// is counted untraced. Runs after [`Self::drain`].
    pub(crate) fn fixpoint(&mut self, hosts: Option<&dyn HostTable<M>>) {
        loop {
            if let Some(e) = self.pending.woken.pop() {
                self.resolve_chain(e);
                self.drain();
                continue;
            }
            if let Some(waiter) = self.foreign_waits.next_woken() {
                self.resolve_foreign_wait(waiter);
                self.drain();
                continue;
            }
            let Some(table) = hosts else { break };
            if let Some(word) = self.host_words.pop() {
                match table.id_of(word) {
                    Some(id) => self.queue_host(id),
                    None => self.counts.stale_host_words += 1,
                }
                continue;
            }
            let Some(id) = self.host_queue.pop() else {
                break;
            };
            self.counts.hosts_traced += 1;
            #[cfg(any(test, debug_assertions, feature = "gc-check"))]
            {
                self.in_payload = true;
            }
            table.trace(id, self);
            #[cfg(any(test, debug_assertions, feature = "gc-check"))]
            {
                self.in_payload = false;
            }
            self.drain();
        }
        if hosts.is_none() {
            let untraced = self.host_queue.len() + self.host_words.len();
            self.counts.hosts_untraced += untraced as u64;
            self.host_queue.clear();
            self.host_words.clear();
        }
    }

    /// Trace the datums of the chain of ephemerons from `e`, whose key was
    /// marked, each link back to fixnum 0.
    fn resolve_chain(&mut self, mut e: Address) {
        let regions = self.spaces.regions();
        loop {
            let (_, datum, link) = self.slots_of(e).expect("a chained ephemeron was validated");
            let next = regions.slot(link).load();
            regions.slot(link).store(AT_REST);
            self.counts.ephemerons_woken += 1;
            self.root(regions.slot(datum).load());
            if next == END_OF_CHAIN {
                return;
            }
            e = Address::new(next.raw() as usize);
        }
    }

    /// Break every ephemeron still waiting, whose key nothing marked: its
    /// key and datum become `BWP`, its link fixnum 0, and the key's
    /// `KEYHINT` is cleared (§9.9's step 3). Runs after [`Self::fixpoint`].
    pub(crate) fn break_ephemerons(&mut self) {
        debug_assert!(
            self.pending.woken.is_empty()
                && self.stack.is_empty()
                && self.rescan.is_empty()
                && self.large_aside.is_empty()
                && self.host_queue.is_empty()
                && self.host_words.is_empty()
                && self.foreign_queue.is_empty(),
            "ephemerons broken before the fixpoint ended"
        );
        let regions = self.spaces.regions();
        for (key, waiter) in self.foreign_waits.take_unwoken() {
            if !M::is_reference(key) {
                regions
                    .meta(Address::new(key.raw() as usize))
                    .fetch_and(!KEYHINT);
            }
            self.counts.ephemerons_broken += 1;
            if M::is_reference(waiter) {
                self.foreign
                    .as_deref_mut()
                    .expect("a foreign wait with no foreign space")
                    .break_ephemeron(waiter);
            } else {
                let e = Address::new(waiter.raw() as usize);
                let (key, datum, link) =
                    self.slots_of(e).expect("a parked ephemeron was validated");
                regions.slot(key).store(BWP);
                regions.slot(datum).store(BWP);
                regions.slot(link).store(AT_REST);
            }
        }
        for (key, mut e) in std::mem::take(&mut self.pending.heads) {
            regions.meta(Address::new(key)).fetch_and(!KEYHINT);
            loop {
                let (key, datum, link) =
                    self.slots_of(e).expect("a chained ephemeron was validated");
                let next = regions.slot(link).load();
                regions.slot(key).store(BWP);
                regions.slot(datum).store(BWP);
                regions.slot(link).store(AT_REST);
                self.counts.ephemerons_broken += 1;
                if next == END_OF_CHAIN {
                    break;
                }
                e = Address::new(next.raw() as usize);
            }
        }
    }

    /// Whether `word` names an object this marking marked: `Some(true)`
    /// for an immediate too, which is never dead, and `None` for a word of
    /// a reference's tag that validation refuses. Read by §9.9's step 7,
    /// once marking and the ephemerons' break are done.
    pub(crate) fn liveness(&self, word: Word) -> Option<bool> {
        if !M::is_reference(word) {
            return Some(true);
        }
        let regions = self.spaces.regions();
        match regions.locate(M::LAYOUT, word) {
            Ok(span) => Some(regions.meta(span.start).load() & STATE == self.spaces.epoch().get()),
            Err(Refusal::Immortal) => Some(true),
            Err(Refusal::Other) => self.foreign.as_deref()?.is_marked(word),
        }
    }

    /// Mark what `word` names, and answer it where it has words to scan:
    /// `None` for an immediate, a word validation refuses, an object marked
    /// already, or one with nothing to visit.
    #[inline(always)]
    fn mark(&mut self, word: Word) -> Option<ObjSpan> {
        // A pair's tag, which is a reference's, first: validated with no
        // dispatch through the table (5b.7, #1054). A word the fast path
        // does not admit takes the general one below, which refuses it or
        // hands it on as before.
        if M::LAYOUT.names_pair(word)
            && let Some(span) = self.pair_at(word)
        {
            // A pair's tag is a layout tag or a mapped one, both of which
            // `names_block_object`, and so `is_reference`, admits.
            debug_assert!(M::is_reference(word));
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            self.spaces.regions().refuse_stale_stamp(word, span.start);
            return self.mark_span(span);
        }
        if !M::is_reference(word) {
            return None;
        }
        // A foreign tag's word, bit 2 clear and unmapped: `object_at`'s
        // first refusal, without the call, as in `child`.
        if !M::LAYOUT.names_block_object(word) {
            self.mark_foreign(word);
            return None;
        }
        let slot = recent_slot(word);
        if self.recent[slot] == word {
            return None;
        }
        let span = match self.met(word) {
            Met::Done => {
                self.recent[slot] = word;
                return None;
            }
            Met::Plain(span) => span,
            Met::Other => match self.spaces.regions().locate(M::LAYOUT, word) {
                Ok(span) if span.is_large() => return self.mark_large(word, span),
                Ok(span) => {
                    self.note_counted(&span);
                    span
                }
                Err(refusal) => {
                    self.refused(word, refusal);
                    return None;
                }
            },
        };
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        self.spaces.regions().refuse_stale_stamp(word, span.start);
        self.recent[slot] = word;
        self.mark_span(span)
    }

    /// What one look at the granule `word` names finds, for a word of a
    /// block object's tag: nothing left to do, an unmarked object of a
    /// plain kind, or neither, which the general path validates.
    ///
    /// **Done**, from the start byte alone: a block object's word that
    /// repeats, as one does in every frame of a retained continuation's
    /// copy, skips the validation, which for a kind sized by its referent
    /// reads the referent too (a VM closure's descriptor, 5c.4 on #1055:
    /// without this `ctakdeep`'s collections marked 74% slower). The start
    /// granule's `STATE` is this marking's epoch only where the marking
    /// marked an object there, since the catch-up sweep clears every older
    /// one before the flip; that object is traced already or queued, so the
    /// word has nothing left to do whatever kind its tag says. A check build
    /// refuses a stale word here, as validation does: its stamp is not its
    /// granule's.
    ///
    /// An immortal object's word has nothing left to do either (5c.1), and
    /// is answered here, counted: core's primitives are immortal (5c.5),
    /// and a namespace's cells hold hundreds of them.
    ///
    /// **Plain** ([`crate::layout::Plain`]): a headered object of a fixed
    /// size, validated by `Regions::object_at`'s steps from the block, the
    /// byte and the header this has read. Through `locate`, which reads
    /// them again and computes the size from the kind's layout, a binding
    /// record or cell cost about 220 more instructions to mark and scan
    /// than the pair it had been (5c.8, #1055). So a vector in the
    /// small-object space, whose size its header gives (5d.2, #1056): a
    /// large one's block is not of a swept space, and goes to `locate`. And
    /// so an object its referent counts, where this marking has sized
    /// another of that referent ([`Self::met_counted`]).
    #[inline(always)]
    fn met(&mut self, word: Word) -> Met {
        let regions = self.spaces.regions();
        let start = Address::of_word(word);
        let Some(block) = regions.block_of(start) else {
            return Met::Other;
        };
        // SAFETY: `block_of` answered the block, below the carve's count.
        let space = unsafe { regions.entry_of(block) }.space();
        if !space_id::is_swept(space) {
            if space == space_id::IMMORTAL {
                self.counts.immortal_refs += 1;
                return Met::Done;
            }
            return Met::Other;
        }
        // SAFETY: `start` is in `block`, a block of the data, and on a
        // granule, as every address `of_word` answers.
        let (meta, header) = unsafe {
            (
                regions.meta_in_data(start).load(),
                regions.slot_in_data(start).load().raw(),
            )
        };
        if meta & STATE == self.spaces.epoch().get() {
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            regions.refuse_stale_stamp(word, start);
            return Met::Done;
        }
        if meta & HASH_MOVED != 0 {
            return Met::Other;
        }
        let sized = if header & 0xFF == HEADER_LOW {
            M::LAYOUT.plain_of(word.raw() as u8, header)
        } else {
            self.met_counted(word, Word::from_raw(header))
        };
        let Some((kind, granules)) = sized else {
            return Met::Other;
        };
        if granules * GRANULE > regions.room_from(start) {
            return Met::Other;
        }
        Met::Plain(ObjSpan {
            start,
            granules: granules as u16,
            kind,
            block,
            meta,
        })
    }

    /// The kind and granules of the headerless object `word` names, whose
    /// word 0 is `first`, where its kind is counted and this marking has
    /// sized one of the same kind and word 0 ([`Self::counted`]). Its caller
    /// holds them to the block, as it does a run's.
    #[inline(always)]
    fn met_counted(&self, word: Word, first: Word) -> Option<(KindId, usize)> {
        let TagDispatch::Kind(kind) = M::LAYOUT.dispatch_word(word) else {
            return None;
        };
        let known = self.counted[recent_slot(first)];
        (known.first == first && known.kind as usize == kind.index())
            .then_some((kind, known.granules as usize))
    }

    /// Keep the size of the object validation found at `span`, a small one,
    /// for the others its referent counts ([`Self::counted`]). One with a
    /// moved hash is a granule longer than they are, and not kept.
    #[inline(always)]
    fn note_counted(&mut self, span: &ObjSpan) {
        if !M::LAYOUT.plain(span.kind).counted || span.meta & HASH_MOVED != 0 {
            return;
        }
        // SAFETY: the span's first word, which validation put in its block.
        let first = unsafe { self.spaces.regions().slot_in_data(span.start) }.load();
        self.counted[recent_slot(first)] = Counted {
            first,
            granules: span.granules,
            kind: span.kind.index() as u8,
        };
    }

    /// The pair `word` names, a word whose tag names a kind of a pair's
    /// shape (`LayoutTable::names_pair`): `Regions::object_at`'s checks
    /// for that one shape, a block of the data whose entry says the
    /// small-object space, and a granule's extent, which a granule's address
    /// always has inside its block. `None` sends the word down the general
    /// path, which refuses it, hands it to the foreign space, or validates
    /// the rare pair whose `HASH_MOVED` gives it a second granule. Through
    /// `object_at`, a scattered pair cost 159 instructions to mark and
    /// scan, against the arena's 94 (5b.7, #1054).
    #[inline(always)]
    fn pair_at(&self, word: Word) -> Option<ObjSpan> {
        let TagDispatch::Kind(kind) = M::LAYOUT.dispatch_word(word) else {
            return None;
        };
        let regions = self.spaces.regions();
        let start = Address::of_word(word);
        let block = regions.block_of(start)?;
        // SAFETY: `block_of` answered the block, below the carve's count.
        if unsafe { regions.entry_of(block) }.space() != space_id::SOS {
            return None;
        }
        // SAFETY: `start` is in `block`, a block of the data, and on a
        // granule, as every address `of_word` answers.
        let meta = unsafe { regions.meta_in_data(start) }.load();
        if meta & HASH_MOVED != 0 {
            return None;
        }
        Some(ObjSpan {
            start,
            granules: 1,
            kind,
            block,
            meta,
        })
    }

    /// A word of a block object's tag that validation refused: an immortal
    /// object's, live and nothing to do (5c.1, #1055), else the foreign
    /// space's ([`Self::mark_foreign`]).
    #[inline(never)]
    fn refused(&mut self, word: Word, refusal: Refusal) {
        if refusal == Refusal::Immortal {
            self.counts.immortal_refs += 1;
            return;
        }
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        self.spaces.regions().refuse_poisoned_target(word);
        self.mark_foreign(word);
    }

    /// A reference the blocks refused: the foreign space's to mark, and to
    /// queue where this marked it, its waiters woken. Kept for later while
    /// the space traces; refused and counted where there is none, or it
    /// names none of its objects.
    #[inline(never)]
    fn mark_foreign(&mut self, word: Word) {
        if self.foreign_lent {
            self.foreign_reported.push(word);
            return;
        }
        match self
            .foreign
            .as_deref_mut()
            .and_then(|space| space.mark(word))
        {
            None => self.counts.refused_words += 1,
            Some(false) => {}
            Some(true) => self.queue_foreign(word),
        }
    }

    /// A foreign object marked just now: queued to be traced, and the
    /// ephemerons waiting on it woken.
    #[inline]
    fn queue_foreign(&mut self, word: Word) {
        self.counts.foreign_marked += 1;
        self.foreign_queue.push(word);
        if !self.foreign_waits.is_empty() {
            self.foreign_waits.wake(word);
        }
    }

    /// [`Self::mark`] for an object validation found at `span`. A key an
    /// ephemeron waits on, which may be pointer-free, wakes its chain.
    #[inline(always)]
    fn mark_span(&mut self, span: ObjSpan) -> Option<ObjSpan> {
        let old = self.spaces.mark_span(&span)?;
        let marks = &mut self.by_kind[span.kind.index()];
        marks.objects += 1;
        marks.granules += span.granules as u64;
        if old & KEYHINT != 0 {
            self.wake(span.start);
        }
        M::LAYOUT.is_traced(span.kind).then_some(span)
    }

    /// [`Self::mark`] for the large object `word` names, which validation
    /// found at `span` (5d.1, #1056).
    #[cold]
    #[inline(never)]
    fn mark_large(&mut self, word: Word, span: ObjSpan) -> Option<ObjSpan> {
        let regions = self.spaces.regions();
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        regions.refuse_stale_stamp(word, span.start);
        self.recent[recent_slot(word)] = word;
        let granules = regions.granules_of(M::LAYOUT, &span);
        let old = self.spaces.mark_large(span.start, granules, span.meta)?;
        let marks = &mut self.by_kind[span.kind.index()];
        marks.objects += 1;
        marks.granules += u64::from(granules);
        self.counts.large_objects += 1;
        if old & KEYHINT != 0 {
            self.wake(span.start);
        }
        M::LAYOUT.is_traced(span.kind).then_some(span)
    }

    /// The key at `start` was marked: its `KEYHINT` cleared and the chain
    /// waiting on it queued.
    fn wake(&mut self, start: Address) {
        self.spaces.regions().meta(start).fetch_and(!KEYHINT);
        if let Some(head) = self.pending.heads.remove(&start.get()) {
            self.pending.woken.push(head);
            self.counts.chains_woken += 1;
        }
        if !self.foreign_waits.is_empty() {
            self.foreign_waits.wake(Word::from_raw(start.get() as u64));
        }
    }

    /// Where the key of the ephemeron `key` names is.
    fn key(&mut self, key: Word) -> Key {
        if !M::is_reference(key) {
            return Key::Live;
        }
        let regions = self.spaces.regions();
        let span = match regions.locate(M::LAYOUT, key) {
            Ok(span) => span,
            Err(Refusal::Immortal) => return Key::Live,
            Err(Refusal::Other) => {
                debug_assert!(
                    !self.foreign_lent,
                    "a key resolved while the foreign space traces"
                );
                return match self
                    .foreign
                    .as_deref()
                    .and_then(|space| space.is_marked(key))
                {
                    Some(true) => Key::Live,
                    Some(false) => Key::Foreign(key),
                    None => {
                        self.counts.foreign_keys += 1;
                        Key::Live
                    }
                };
            }
        };
        // A key whose object an earlier major freed was broken to `BWP`
        // there, so a key the marker meets is current, as a strong edge is.
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        regions.refuse_stale_stamp(key, span.start);
        if regions.meta(span.start).load() & STATE == self.spaces.epoch().get() {
            Key::Live
        } else if matches!(M::LAYOUT.kind(span.kind).header, HeaderRule::Typed { .. })
            && M::holds_key(regions.slot(span.start).load())
        {
            Key::Held(key)
        } else {
            Key::Waiting(span.start)
        }
    }

    /// The ephemeron at `e`, its key, datum and link at those addresses:
    /// its datum traced where its key is live, kept in `first` or pushed as
    /// [`Self::child`] keeps one, or else chained to wait on its key. One
    /// chained already this marking, which a rescan meets again, is left.
    fn meet_ephemeron(
        &mut self,
        e: Address,
        (key, datum, link): (Address, Address, Address),
        first: &mut Option<ObjSpan>,
    ) {
        self.counts.ephemerons_scanned += 1;
        let regions = self.spaces.regions();
        match self.key(checked_value(regions.slot(key).load(), key, e)) {
            Key::Live => self.child(checked_value(regions.slot(datum).load(), datum, e), first),
            Key::Held(key) => {
                self.child(key, first);
                self.child(checked_value(regions.slot(datum).load(), datum, e), first);
            }
            Key::Waiting(start) => {
                let link = regions.slot(link);
                if link.load() != AT_REST {
                    return;
                }
                let next = self.pending.heads.insert(start.get(), e);
                link.store(next.map_or(END_OF_CHAIN, |n| Word::from_raw(n.get() as u64)));
                if next.is_none() {
                    regions.meta(start).fetch_or(KEYHINT);
                }
                self.counts.ephemerons_pended += 1;
            }
            Key::Foreign(key) => {
                let link = regions.slot(link);
                if link.load() != AT_REST {
                    return;
                }
                link.store(FOREIGN_WAIT);
                self.foreign_waits.park(key, Word::from_raw(e.get() as u64));
                self.counts.ephemerons_pended += 1;
            }
        }
    }

    /// The addresses of the key, datum and link of the ephemeron at `e`,
    /// whose header names its kind; `None` where it names no ephemeron.
    fn slots_of(&self, e: Address) -> Option<(Address, Address, Address)> {
        let header = self.spaces.regions().slot(e).load().raw();
        if header & 0xFF != HEADER_LOW {
            return None;
        }
        let kind = M::LAYOUT.kind_by_type_code((header >> 8) as u8)?;
        let (key, datum, link) = M::LAYOUT.ephemeron_offsets(kind)?;
        let at = |offset: u16| Address::new(e.get() + offset as usize);
        Some((at(key), at(datum), at(link)))
    }

    /// The ephemeron a provider reports at `at` with slots `key` and
    /// `datum`, where `at` is the start of an object of the space the table
    /// validates as an ephemeron and the slots are its own.
    fn reported(&self, at: Address, key: &HeapSlot, datum: &HeapSlot) -> Option<ObjSpan> {
        let regions = self.spaces.regions();
        if !at.is_aligned(GRANULE) {
            return None;
        }
        let block = regions.block_of(at)?;
        if regions.entry(block).space() != space_id::SOS {
            return None;
        }
        let slots = self.slots_of(at)?;
        let header = regions.slot(at).load().raw();
        let kind = M::LAYOUT.kind_by_type_code((header >> 8) as u8)?;
        let span = regions.span_of(M::LAYOUT, kind, header >> 16, at, block)?;
        let own =
            std::ptr::eq(key, regions.slot(slots.0)) && std::ptr::eq(datum, regions.slot(slots.1));
        own.then_some(span)
    }

    /// Mark `word`, a value a visitor was shown, and push it to be scanned.
    #[inline(always)]
    fn root(&mut self, word: Word) {
        // An immediate, which marks nothing and leaves the last reference
        // in place: a frame's live registers between two frames' closures.
        if !M::is_reference(word) {
            return;
        }
        // A repeat of the reference just marked: what marking it did (the
        // push, the foreign space's queue, a refusal's count) is done.
        if word == self.last_root {
            return;
        }
        self.root_marked(word);
    }

    /// [`Self::root`] past its two checks, out of line: the checks are
    /// inlined into every report a walk of frames makes, and this is
    /// reached only for a reference that is not the last one's repeat.
    #[inline(never)]
    fn root_marked(&mut self, word: Word) {
        if let Some(span) = self.mark(word) {
            self.push(Entry::Object(span));
        }
        self.last_root = word;
    }

    /// Push `entry`, or set its object aside where the stack is at its cap.
    /// The common case inline, with room below both the cap and the
    /// capacity: out of line, the call cost marking a pair whose car is an
    /// object a tenth of its instructions (5b.5, #1054).
    #[inline(always)]
    fn push(&mut self, entry: Entry) {
        let len = self.stack.len();
        if len < self.cap && len < self.stack.capacity() {
            self.stack.push(entry);
            self.counts.stack_peak = self.counts.stack_peak.max(len + 1);
            return;
        }
        self.push_slow(entry);
    }

    /// Push a block object a foreign object's trace reported, and drain the
    /// stack where it has reached half its cap. A foreign object reports
    /// every child at once, where a block object's tail is pushed in
    /// chunks of [`CHUNK`] words (`PRD/GC_PRD.md` §9.3): a hash table's
    /// arena vector of 100 k buckets passed the cap, and `hashtable0`'s
    /// longest mark rescanned 179 blocks after 21,273 overflows (5b.7,
    /// #1054). Draining inside the trace is sound: the space is lent, so a
    /// foreign word the drain meets is kept in `foreign_reported` for after
    /// it, and the order of marking is no part of its meaning. Vectors are
    /// in the blocks since 5d.2 (#1056); a continuation object, which has as
    /// many children, is foreign until 5d.6.
    #[inline(always)]
    fn push_from_foreign(&mut self, span: ObjSpan) {
        self.push(Entry::Object(span));
        if self.stack.len() >= self.cap / 2 {
            self.drain_foreign_children();
        }
    }

    /// [`Self::push_from_foreign`]'s drain, out of line: [`Self::drain_stack`]
    /// but that an ephemeron, whose key may be the lent space's, which
    /// cannot answer while it traces, waits in `after_trace` for the trace
    /// to return. Kept out of [`Self::scan`]: a test there for every object
    /// doubled `queue3`'s longest mark, which is all foreign.
    #[cold]
    #[inline(never)]
    fn drain_foreign_children(&mut self) {
        debug_assert!(
            self.foreign_lent,
            "children of a foreign object are drained only inside its trace"
        );
        while let Some(entry) = self.stack.pop() {
            let mut next = self.scan_in_trace(entry);
            while let Some(span) = next {
                next = self.scan_in_trace(Entry::Object(span));
            }
        }
    }

    /// [`Self::scan`] inside a foreign trace, an ephemeron set aside.
    fn scan_in_trace(&mut self, entry: Entry) -> Option<ObjSpan> {
        let span = match entry {
            Entry::Object(span) | Entry::Range { span, .. } => span,
        };
        if M::LAYOUT.ephemeron_offsets(span.kind).is_some() {
            self.after_trace.push(entry);
            return None;
        }
        self.scan(entry)
    }

    /// The ephemerons a drain inside the trace that just returned set
    /// aside, pushed to be scanned now that their keys can be asked.
    #[cold]
    #[inline(never)]
    fn requeue_after_trace(&mut self) {
        while let Some(entry) = self.after_trace.pop() {
            self.push(entry);
        }
    }

    /// [`Self::push`] where the stack must grow or is at its cap.
    #[cold]
    #[inline(never)]
    fn push_slow(&mut self, entry: Entry) {
        if self.stack.len() < self.cap {
            if self.stack.len() == self.stack.capacity() {
                // Doubled, but never past the cap.
                let more = self.stack.len().max(64).min(self.cap - self.stack.len());
                self.stack.reserve_exact(more);
            }
            self.stack.push(entry);
            self.counts.stack_peak = self.counts.stack_peak.max(self.stack.len());
            return;
        }
        let span = match entry {
            Entry::Object(span) | Entry::Range { span, .. } => span,
        };
        self.counts.overflows += 1;
        if span.is_large() {
            self.large_aside.push(entry);
            return;
        }
        let block = span.block;
        let entry = self.spaces.regions().entry(block);
        let flags = entry.flags();
        if flags & block_flags::RESCAN == 0 {
            entry.set_flags(flags | block_flags::RESCAN);
            self.rescan.push(block);
        }
    }

    /// A child word of an object being scanned: marked, and kept in `first`
    /// where it is the first the scan marked, to be continued with, or
    /// pushed.
    #[inline(always)]
    fn child(&mut self, word: Word, first: &mut Option<ObjSpan>) {
        if let Some(span) = self.mark(word) {
            if first.is_none() {
                *first = Some(span);
            } else {
                self.push(Entry::Object(span));
            }
        }
    }

    /// [`Self::child`] for a value of a tail, a fixnum first: no tag of
    /// three zeros names an object, in the blocks (`LayoutTable::with_tag_map`)
    /// or a foreign space (asserted by [`Self::lent`]). Through `mark`'s
    /// tests a vector of a million fixnums cost 44% more cycles to scan than
    /// it had in the arena (5d.2, #1056).
    #[inline(always)]
    fn tail_child(&mut self, word: Word, first: &mut Option<ObjSpan>) {
        if word.raw() & 0b111 != 0 {
            self.child(word, first);
        }
    }

    /// Scan entries off the stack, each with its continuations, until it is
    /// empty.
    fn drain_stack(&mut self) {
        while let Some(entry) = self.stack.pop() {
            let mut next = self.scan(entry);
            while let Some(span) = next {
                next = self.scan(Entry::Object(span));
            }
        }
    }

    /// Scan `entry`'s words by its kind's roles, and answer the first child
    /// it marked, which the caller continues with.
    #[inline(always)]
    fn scan(&mut self, entry: Entry) -> Option<ObjSpan> {
        let regions = self.spaces.regions();
        // A pair's two words, in field order, with no walk of its kind's
        // roles (5b.7, #1054).
        if let Entry::Object(span) = entry
            && M::LAYOUT.is_pair(span.kind)
        {
            let mut first = None;
            let cdr_at = Address::new(span.start.get() + 8);
            // SAFETY: a pair's two words, inside its span, which validation
            // put in its block.
            let (car, cdr) = unsafe {
                (
                    regions.slot_in_data(span.start).load(),
                    regions.slot_in_data(cdr_at).load(),
                )
            };
            self.child(checked_value(car, span.start, span.start), &mut first);
            self.child(checked_value(cdr, cdr_at, span.start), &mut first);
            return first;
        }
        let (span, from) = match entry {
            Entry::Object(span) => (span, None),
            Entry::Range { span, next } => (span, Some(next)),
        };
        // A plain kind's value words, in field order, from its bits (5c.8,
        // #1055). It has no tail, so it is never a `Range`.
        let plain = M::LAYOUT.plain(span.kind);
        if plain.granules != 0 {
            let mut first = None;
            let mut values = plain.values;
            while values != 0 {
                let at = Address::new(span.start.get() + 8 * values.trailing_zeros() as usize);
                values &= values - 1;
                // SAFETY: a fixed word of the span's kind, inside the span,
                // which validation put in its block.
                let word = unsafe { regions.slot_in_data(at) }.load();
                self.child(checked_value(word, at, span.start), &mut first);
            }
            return first;
        }
        // A run's values (5d.2, #1056), its first [`CHUNK`], or a counted
        // object's (5d.5), whose word 0 is one too; a large one's, and the
        // rest of a longer one's, go the general way below.
        if (plain.run || plain.counted) && from.is_none() && !span.is_large() {
            let after = 2 * u32::from(span.granules) - 1;
            let (start, length) = if plain.run {
                // SAFETY: the span's first word, which validation put in its
                // block.
                let header = unsafe { regions.slot_in_data(span.start) }.load().raw();
                // Held to the extent, as below: a word past the object is
                // never read.
                (1, (header >> 16).min(u64::from(after)) as u32)
            } else {
                // To the extent's end, but a moved hash's granule, as below.
                let hash = if span.meta & HASH_MOVED != 0 { 2 } else { 0 };
                (0, after.saturating_sub(hash))
            };
            let end = length.min(CHUNK);
            if end < length {
                self.push(Entry::Range { span, next: end });
            }
            let mut first = None;
            for k in start..=end {
                let at = Address::new(span.start.get() + 8 * k as usize);
                // SAFETY: word 0, or value `k - 1`, below the length held to
                // the span's extent above, so inside the span.
                let word = unsafe { regions.slot_in_data(at) }.load();
                self.tail_child(checked_value(word, at, span.start), &mut first);
            }
            return first;
        }
        let kind = M::LAYOUT.kind(span.kind);
        let mut first = None;
        if from.is_none() {
            for field in kind.fields {
                debug_assert!(
                    span.is_large()
                        || field.offset as usize + 8 <= span.granules as usize * GRANULE,
                    "{field:?} of {span:?}: every span is validated against its kind"
                );
                let at = Address::new(span.start.get() + field.offset as usize);
                match field.role {
                    FieldRole::Value => self.child(
                        checked_value(
                            // SAFETY: a field of the span, inside it, which
                            // validation put in its block (asserted above).
                            unsafe { regions.slot_in_data(at) }.load(),
                            at,
                            span.start,
                        ),
                        &mut first,
                    ),
                    // The key, datum and link together, at the key's word.
                    FieldRole::EphemeronKey => {
                        let (key, datum, link) = M::LAYOUT
                            .ephemeron_offsets(span.kind)
                            .expect("a kind with a key has a datum and a link");
                        let at = |offset: u16| Address::new(span.start.get() + offset as usize);
                        self.meet_ephemeron(span.start, (at(key), at(datum), at(link)), &mut first);
                    }
                    FieldRole::Host => self.host_words.push(regions.slot(at).load()),
                    FieldRole::Entry => M::note_entries(
                        self.walks,
                        regions.slot(span.start).load(),
                        regions.slot(at).load(),
                    ),
                    FieldRole::Header
                    | FieldRole::Fixnum
                    | FieldRole::Link
                    | FieldRole::Raw
                    | FieldRole::EphemeronDatum => {}
                }
            }
        }
        if let Some(tail) = kind.tail
            && tail.role == TailRole::Values
        {
            let granules = regions.granules_of(M::LAYOUT, &span) as usize;
            let room = (granules * GRANULE).saturating_sub(tail.offset as usize) / 8;
            let length = match tail.length {
                // The header's length, held to the extent: a word past the
                // object is never read.
                TailLength::Header => {
                    (regions.slot(span.start).load().raw() >> 16).min(room as u64) as u32
                }
                // Every word to the extent's end, which validation sized by
                // the referent's length (5c.4, #1055), but a moved hash's
                // trailing granule: a padding word is fixnum 0 (Invariant
                // W), and the referent is not read again.
                TailLength::Referent(_) => {
                    let hash = if span.meta & HASH_MOVED != 0 { 2 } else { 0 };
                    room.saturating_sub(hash) as u32
                }
            };
            let start = from.unwrap_or(0);
            let end = length.min(start.saturating_add(CHUNK));
            if end < length {
                self.push(Entry::Range { span, next: end });
            }
            let at = span.start.get() + tail.offset as usize + 8 * start as usize;
            let run = regions.word_slots(Address::new(at), end.saturating_sub(start) as usize);
            self.scan_run(span.start, run, &mut first);
        }
        first
    }

    /// The values of `run`, part of the tail of the object at `start`, each
    /// marked as [`Self::child`] marks one. Two words are passed over with
    /// one test where neither can be a reference ([`Self::REFERENCE_BITS`]):
    /// five of a captured frame's six words are fixnums and registers
    /// nothing was written to yet, and word by word, inside
    /// [`Self::scan`], a continuation took twice the cycles to mark that it
    /// had in the arena (5d.6, #1056). A function of its own, so that the
    /// loop has the registers `scan` holds its other ways in.
    #[inline(never)]
    fn scan_run(&mut self, start: Address, run: &[HeapSlot], first: &mut Option<ObjSpan>) {
        let value = |slot: &HeapSlot| {
            let at = Address::new(std::ptr::from_ref(slot).addr());
            checked_value(slot.load(), at, start)
        };
        let (pairs, rest) = run.as_chunks::<2>();
        for [a, b] in pairs {
            let (a, b) = (value(a), value(b));
            if (a.raw() | b.raw()) & Self::REFERENCE_BITS != 0 {
                self.child(a, first);
                self.child(b, first);
            }
        }
        for slot in rest {
            self.child(value(slot), first);
        }
    }

    /// A word with neither of these bits is no reference, whatever the
    /// model: asserted of its four tags by [`Self::lent`].
    const REFERENCE_BITS: u64 = 0b110;

    /// Rescan `block`: its flag cleared first, then every object of it the
    /// epoch marked traced, by its start bytes, the stack drained after
    /// each.
    fn rescan_block(&mut self, block: BlockIndex) {
        let spaces = self.spaces;
        let regions = spaces.regions();
        let entry = regions.entry(block);
        entry.set_flags(entry.flags() & !block_flags::RESCAN);
        self.counts.rescanned_blocks += 1;
        self.counts.rescanned_granules += GRANULES_PER_BLOCK as u64;
        let epoch = spaces.epoch().get();
        let base = regions.block_addr(block).get();
        let meta = regions.block_meta(block);
        let mut g = 0;
        while g < GRANULES_PER_BLOCK {
            if meta[g].load() & STATE != epoch {
                g += 1;
                continue;
            }
            // `mark_span` set the `END`; with none, nothing past here is
            // an object the marker made.
            let Some(k) = meta[g..].iter().position(|m| m.load() & END != 0) else {
                break;
            };
            let start = Address::new(base + g * GRANULE);
            let header = regions.slot(start).load().raw();
            // A header names a kind, whose extent is validated as
            // `object_at` validates one: its size for the header, inside the
            // block. Nothing else about the start is trusted: a stale word
            // may have marked a granule whose word 0 only looks like a
            // header, or planted an `END` inside a live object.
            let headered = (header & 0xFF == HEADER_LOW)
                .then(|| M::LAYOUT.kind_by_type_code((header >> 8) as u8))
                .flatten()
                .and_then(|kind| regions.span_of(M::LAYOUT, kind, header >> 16, start, block));
            match headered {
                Some(span) => self.push(Entry::Object(span)),
                None => {
                    // Every word to the `END` but a moved hash's trailing
                    // granule, raw.
                    let mut words = (k + 1) * 2;
                    if meta[g].load() & HASH_MOVED != 0 {
                        words -= 2;
                    }
                    let mut first = None;
                    for w in 0..words {
                        let word = regions.slot(Address::new(start.get() + 8 * w)).load();
                        self.child(word, &mut first);
                    }
                    if let Some(span) = first {
                        self.push(Entry::Object(span));
                    }
                }
            }
            self.drain_stack();
            // Past the `END`, never past a header's extent: a start a
            // stale word marked inside it is still traced.
            g += k + 1;
        }
    }
}

impl<M: ObjectModel, F: ForeignSpace<M>> Drop for Marker<'_, M, F> {
    /// Undo what a marking that ends early (a panic, or a marker dropped
    /// before [`Marker::break_ephemerons`]) leaves behind: links back to
    /// fixnum 0, keys' `KEYHINT` and blocks' `RESCAN` cleared, so the next
    /// marking finds every link at rest and flags a block it overflows
    /// into afresh. It never panics: a chain it cannot follow is left.
    fn drop(&mut self) {
        let regions = self.spaces.regions();
        for block in std::mem::take(&mut self.rescan) {
            let entry = regions.entry(block);
            entry.set_flags(entry.flags() & !block_flags::RESCAN);
        }
        let heads = std::mem::take(&mut self.pending.heads);
        for &key in heads.keys() {
            regions.meta(Address::new(key)).fetch_and(!KEYHINT);
        }
        let (keys, waiters) = self.foreign_waits.abandon();
        for key in keys {
            if !M::is_reference(key) {
                regions
                    .meta(Address::new(key.raw() as usize))
                    .fetch_and(!KEYHINT);
            }
        }
        for waiter in waiters {
            if M::is_reference(waiter) {
                continue;
            }
            if let Some((_, _, link)) = self.slots_of(Address::new(waiter.raw() as usize))
                && regions.slot(link).load() == FOREIGN_WAIT
            {
                regions.slot(link).store(AT_REST);
            }
        }
        let woken = std::mem::take(&mut self.pending.woken);
        for mut e in heads.into_values().chain(woken) {
            while let Some((_, _, link)) = self.slots_of(e) {
                let next = regions.slot(link).load();
                regions.slot(link).store(AT_REST);
                if next == END_OF_CHAIN || next == AT_REST || next.raw() & 15 != 0 {
                    break;
                }
                e = Address::new(next.raw() as usize);
            }
        }
    }
}

// SAFETY: (1) it stores into no slot a report lends during the visit, so
// each holds the word it held, but under clause 1's exception: the words it
// writes are an ephemeron's, of an object the table validated as one, its
// link, which no report lends, while it waits, and once the marking ends a
// dead-key ephemeron's key and datum, `BWP`, which the clause lets a
// collector store and the embedder reads as broken;
// (2) `walks` answers the state it was made with, which `MarkRegion::major`
// is lent; (3) `heap` answers what the lent space answers, which
// `ForeignSpace`'s clause 5 holds to the heap being marked, or `None` where
// none is lent, or the space is lent out to its own trace, whose edges
// answer for themselves.
unsafe impl<M: ObjectModel, F: ForeignSpace<M>> SlotVisitor<M> for Marker<'_, M, F> {
    fn slot(&mut self, slot: &HeapSlot) {
        self.root(slot.load());
    }

    fn pinned(&mut self, word: Word) {
        self.root(word);
    }

    fn host(&mut self, id: HostId) {
        #[cfg(any(test, debug_assertions, feature = "gc-check"))]
        assert!(
            !self.in_payload,
            "a payload's trace reported a payload: only an owner reports one"
        );
        self.queue_host(id);
    }

    /// Weak where `at` validates as an ephemeron whose slots these are: the
    /// ephemeron is marked, and its datum traced or chained as a scan
    /// would, its other fields as a scan traces them. Any other report is
    /// marked strongly and counted.
    fn ephemeron(&mut self, at: Address, key: &HeapSlot, datum: &HeapSlot) {
        let Some(span) = self.reported(at, key, datum) else {
            self.counts.strong_ephemerons += 1;
            self.root(key.load());
            self.root(datum.load());
            return;
        };
        // Scanned as any object is, which meets its key, datum and link
        // and traces any other field it has; one marked already has been
        // pushed, or its block flagged, since.
        if let Some(span) = self.mark_span(span) {
            self.push(Entry::Object(span));
        }
    }

    fn walks(&mut self) -> &mut M::Walks {
        self.walks
    }

    #[inline]
    fn heap(&self) -> Option<&M::Heap> {
        self.foreign.as_deref().and_then(ForeignSpace::heap)
    }
}

// SAFETY: (1) `child` answers `false` only where `object_at` refused a
// reference (a word with bit 2 clear is refused before it, as `object_at`
// refuses it first), and otherwise marks it as `root` does, pushing what it
// marked; (2) `foreign_marked` queues the word, and `drain` traces every
// queued foreign word before it ends.
unsafe impl<M: ObjectModel, F: ForeignSpace<M>> ForeignVisitor<M> for Marker<'_, M, F> {
    /// Inlined into the foreign space's trace: most edges of core's arena
    /// objects are to pairs, which since 5b.5 are the blocks' (#1054), and
    /// out of line the call was a tenth of `eqtable`'s marking, whose
    /// vectors were in the arena then.
    #[inline(always)]
    fn child(&mut self, word: Word) -> bool {
        if !M::is_reference(word) {
            return true;
        }
        // A foreign tag's word, bit 2 clear and unmapped
        // (`LayoutTable::with_tag_map`): `object_at`'s first refusal, without
        // the call.
        if !M::LAYOUT.names_block_object(word) {
            return false;
        }
        let slot = recent_slot(word);
        if self.recent[slot] == word {
            return true;
        }
        let span = match self.met(word) {
            Met::Done => {
                self.recent[slot] = word;
                return true;
            }
            Met::Plain(span) => span,
            Met::Other => match self.spaces.regions().locate(M::LAYOUT, word) {
                Ok(span) if span.is_large() => {
                    if let Some(span) = self.mark_large(word, span) {
                        self.push_from_foreign(span);
                    }
                    return true;
                }
                Ok(span) => span,
                // An immortal object: live, and the blocks' to answer for.
                Err(Refusal::Immortal) => {
                    self.counts.immortal_refs += 1;
                    return true;
                }
                Err(Refusal::Other) => {
                    #[cfg(any(debug_assertions, feature = "gc-check"))]
                    self.spaces.regions().refuse_poisoned_target(word);
                    return false;
                }
            },
        };
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        self.spaces.regions().refuse_stale_stamp(word, span.start);
        self.recent[slot] = word;
        if let Some(span) = self.mark_span(span) {
            self.push_from_foreign(span);
        }
        true
    }

    #[inline]
    fn foreign_marked(&mut self, word: Word) {
        self.queue_foreign(word);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ObjectModel;
    use crate::foreign::test_space::{Object as Foreign, TestForeign};
    use crate::layout::KindLayout;
    use crate::reservation::Reservation;
    use crate::space::blocks::MEDIUM_MAX;
    use crate::space::sos::{BumpBuffer, LocalAllocator};
    use crate::test_model::{
        Bytes, Cell, CodeDesc, Cont, Ephemeron, Flonum, HostHandle, Pair, Proc, Str, TestModel,
        Vector, init_headered, init_pair, init_proc, proc_meta,
    };
    use crate::vm::VecBacked;
    use crate::weak::test_table::TestHosts;

    const PAIR: u8 = 0b0100;
    const PROC: u8 = 0b0101;
    const VECTOR: u8 = 0b0110;
    const STR: u8 = 0b1100;
    const BYTES: u8 = 0b1110;
    const OTHER: u8 = 0b1111;

    /// A fixnum, which no marker follows.
    fn fixnum(n: u64) -> Word {
        Word::from_raw(n << 3)
    }

    /// The tests' heap: spaces of 2 MiB and one allocator, and what the
    /// last marking marked of each kind.
    struct Heap {
        spaces: Spaces,
        buf: BumpBuffer,
        l: LocalAllocator,
        kinds: [KindMarks; KINDS],
    }

    impl Heap {
        fn new() -> Self {
            Self::of(2 << 20)
        }

        fn of(size: usize) -> Self {
            let reservation = Reservation::new_in(Box::new(VecBacked), size, size).unwrap();
            Self {
                spaces: Spaces::new(reservation).unwrap(),
                buf: BumpBuffer::default(),
                l: LocalAllocator::default(),
                kinds: [KindMarks::default(); KINDS],
            }
        }

        fn pair(&self, car: Word, cdr: Word) -> Word {
            let p = self.spaces.alloc_small(&self.buf, &self.l, 16);
            // SAFETY: 16 new bytes of the spaces' data, unread.
            unsafe { init_pair(p, car, cdr) };
            self.spaces
                .regions()
                .stamped(Word::from_raw(p.addr().get() as u64 | PAIR as u64))
        }

        /// A new headered object of `kind` with a tail of `len`, every word
        /// past its header fixnum 0.
        fn headered(&self, kind: KindLayout, tag: u8, len: usize) -> Word {
            let bytes = kind.size_for(len).unwrap();
            let p = if bytes > MEDIUM_MAX {
                self.spaces.alloc_slow(&self.buf, &self.l, bytes)
            } else {
                self.spaces.alloc_small(&self.buf, &self.l, bytes)
            };
            // SAFETY: `bytes` new bytes of the spaces' data, unread.
            unsafe { init_headered(p, kind.id, len) };
            self.spaces
                .regions()
                .stamped(Word::from_raw(p.addr().get() as u64 | tag as u64))
        }

        /// An ephemeron of `key` and `datum`, its link at rest.
        fn ephemeron(&self, key: Word, datum: Word) -> Word {
            let e = self.headered(Ephemeron::LAYOUT, OTHER, 0);
            self.set(e, 1, key);
            self.set(e, 2, datum);
            self.set(e, 3, fixnum(0));
            e
        }

        /// A descriptor of no constants whose procedures have `nfree` free
        /// variables (its `meta`).
        fn descriptor(&self, nfree: u16) -> Word {
            let d = self.headered(CodeDesc::LAYOUT, OTHER, 0);
            self.set(
                d,
                std::mem::offset_of!(CodeDesc, meta) / 8,
                proc_meta(nfree),
            );
            d
        }

        /// A procedure of `code`, a descriptor counting `free.len()`, whose
        /// free variables are `free`.
        fn procedure(&self, code: Word, free: &[Word]) -> Word {
            let bytes = Proc::LAYOUT.size_for(free.len()).unwrap();
            let p = if bytes > MEDIUM_MAX {
                self.spaces.alloc_slow(&self.buf, &self.l, bytes)
            } else {
                self.spaces.alloc_small(&self.buf, &self.l, bytes)
            };
            // SAFETY: `bytes` new bytes of the spaces' data, unread.
            unsafe { init_proc(p, code, free.len()) };
            let w = self
                .spaces
                .regions()
                .stamped(Word::from_raw(p.addr().get() as u64 | PROC as u64));
            for (k, &f) in free.iter().enumerate() {
                self.set(w, 1 + k, f);
            }
            w
        }

        fn vector(&self, elements: &[Word]) -> Word {
            let v = self.headered(Vector::LAYOUT, VECTOR, elements.len());
            for (k, &e) in elements.iter().enumerate() {
                self.set(v, 1 + k, e);
            }
            v
        }

        /// Store `value` in word `k` of the object `object` names.
        fn set(&self, object: Word, k: usize, value: Word) {
            let at = Address::new(Address::of_word(object).get() + 8 * k);
            self.spaces.regions().slot(at).store(value);
        }

        fn get(&self, object: Word, k: usize) -> Word {
            let at = Address::new(Address::of_word(object).get() + 8 * k);
            self.spaces.regions().slot(at).load()
        }

        fn start(&mut self) {
            let (buf, l) = (&self.buf, &self.l);
            self.spaces.begin_major(&[(buf, l)]);
        }

        /// Begin a major and mark from `roots` with a stack of `cap`
        /// entries (the default where `None`).
        fn mark(&mut self, roots: &[Word], cap: Option<usize>) -> MarkCounts {
            self.mark_hosts(roots, cap, None)
        }

        /// [`Self::mark`], with `hosts` lent to the fixpoint.
        fn mark_hosts(
            &mut self,
            roots: &[Word],
            cap: Option<usize>,
            hosts: Option<&dyn HostTable<TestModel>>,
        ) -> MarkCounts {
            self.mark_lent(roots, cap, hosts, None)
        }

        /// [`Self::mark_hosts`], with `foreign` lent too.
        fn mark_lent<M: ObjectModel<Walks = ()>>(
            &mut self,
            roots: &[Word],
            cap: Option<usize>,
            hosts: Option<&dyn HostTable<M>>,
            foreign: Option<&mut TestForeign>,
        ) -> MarkCounts {
            self.start();
            let mut walks = ();
            let mut marker = Marker::<M, TestForeign>::lent(&self.spaces, &mut walks, cap, foreign);
            for &root in roots {
                marker.pinned(root);
            }
            marker.drain();
            marker.fixpoint(hosts);
            marker.break_ephemerons();
            assert!(
                marker.stack.capacity() <= marker.cap,
                "the stack grew past its cap"
            );
            let counts = marker.counts();
            self.kinds = *marker.kind_counts();
            let sum = |f: fn(&KindMarks) -> u64| self.kinds.iter().map(f).sum::<u64>();
            assert_eq!(
                (sum(|k| k.objects), sum(|k| k.granules)),
                (counts.marked_objects, counts.marked_granules),
                "the counts by kind sum to what was marked"
            );
            let regions = self.spaces.regions();
            for b in 0..self.spaces.pool().committed_blocks() {
                let flags = regions.entry(BlockIndex::new(b)).flags();
                assert_eq!(flags & block_flags::RESCAN, 0, "block {b} left flagged");
                let meta = regions.block_meta(BlockIndex::new(b));
                assert!(
                    meta.iter().all(|m| m.load() & KEYHINT == 0),
                    "block {b} left a KEYHINT"
                );
            }
            counts
        }

        /// The granules the spaces have committed.
        fn committed_granules(&self) -> u64 {
            self.spaces.pool().committed_blocks() as u64 * GRANULES_PER_BLOCK as u64
        }

        fn marked(&self, object: Word) -> bool {
            let at = Address::new(Address::of_word(object).get());
            self.spaces.regions().meta(at).load() & STATE == self.spaces.epoch().get()
        }
    }

    #[test]
    fn a_long_list_is_marked_with_one_entry_on_the_stack() {
        let mut heap = Heap::new();
        let n = if cfg!(miri) { 300 } else { 10_000 };
        let mut list = Word::from_raw(0);
        let mut cells = Vec::new();
        for k in 0..n {
            list = heap.pair(fixnum(k), list);
            cells.push(list);
        }
        let counts = heap.mark(&[list], None);
        assert!(cells.iter().all(|&c| heap.marked(c)));
        assert_eq!(counts.marked_objects, n);
        assert_eq!(counts.marked_granules, n);
        assert!(counts.stack_peak <= 1, "{counts:?}");
        assert_eq!((counts.overflows, counts.refused_words), (0, 0));
    }

    #[test]
    fn a_list_nested_through_its_cars_is_marked_with_one_entry_too() {
        let mut heap = Heap::new();
        let n = if cfg!(miri) { 300 } else { 10_000 };
        let mut nest = fixnum(0);
        for _ in 0..n {
            nest = heap.pair(nest, Word::from_raw(0));
        }
        let counts = heap.mark(&[nest], None);
        assert_eq!(counts.marked_objects, n);
        assert!(counts.stack_peak <= 1, "{counts:?}");
    }

    #[test]
    fn what_no_root_reaches_stays_unmarked() {
        let mut heap = Heap::new();
        let kept = heap.pair(fixnum(1), fixnum(2));
        let lost = heap.pair(kept, fixnum(3));
        let root = heap.vector(&[kept, fixnum(4)]);
        let counts = heap.mark(&[root], None);
        assert!(heap.marked(root) && heap.marked(kept));
        assert!(!heap.marked(lost));
        assert_eq!(counts.marked_objects, 2);
    }

    #[test]
    fn a_tail_longer_than_a_chunk_is_scanned_in_chunks() {
        let mut heap = Heap::new();
        let n = CHUNK as usize * 3 + 7;
        let elements: Vec<Word> = (0..n)
            .map(|k| heap.pair(fixnum(k as u64), fixnum(0)))
            .collect();
        let v = heap.vector(&elements);
        let counts = heap.mark(&[v], None);
        assert!(elements.iter().all(|&e| heap.marked(e)));
        assert_eq!(counts.marked_objects, n as u64 + 1);
        // Each chunk pushes its rest, beside the pairs it pushes.
        assert!(counts.stack_peak <= CHUNK as usize + 1, "{counts:?}");
    }

    #[test]
    fn a_stack_of_one_entry_overflows_rescans_and_marks_all_the_same() {
        // A full binary tree of pairs: each pair pushes one child, so a
        // stack of one overflows at every second level.
        let mut heap = Heap::new();
        let depth = if cfg!(miri) { 6 } else { 11 };
        let mut level = vec![fixnum(0); 1 << depth];
        let mut all = Vec::new();
        while level.len() > 1 {
            level = level
                .chunks(2)
                .map(|two| heap.pair(two[0], two[1]))
                .collect();
            all.extend(&level);
        }
        let root = level[0];
        let wide: Vec<Word> = (0..CHUNK as usize + 9)
            .map(|_| heap.pair(root, fixnum(0)))
            .collect();
        let v = heap.vector(&wide);
        all.extend(&wide);
        all.push(v);
        let counts = heap.mark(&[v], Some(1));
        assert!(all.iter().all(|&o| heap.marked(o)));
        assert_eq!(counts.marked_objects, all.len() as u64);
        assert!(
            counts.overflows > 0 && counts.rescanned_blocks > 0,
            "{counts:?}"
        );
        assert_eq!(counts.stack_peak, 1);
        assert_eq!(
            counts.rescanned_granules,
            counts.rescanned_blocks * GRANULES_PER_BLOCK as u64
        );
        // A block whose own rescan overflowed is flagged and rescanned
        // again: more rescans than blocks.
        let blocks = u64::from(heap.spaces.pool().committed_blocks());
        assert!(
            counts.rescanned_blocks > blocks,
            "{counts:?}, {blocks} blocks"
        );
    }

    #[test]
    fn words_no_kind_reads_as_a_reference_are_not_followed() {
        let mut heap = Heap::new();
        let targets: Vec<Word> = (0..6).map(|k| heap.pair(fixnum(k), fixnum(0))).collect();
        // A string's and a bytevector's units, a flonum's bits, a code
        // descriptor's raw words and fixnums, an ephemeron's link.
        let string = heap.headered(Str::LAYOUT, STR, 2);
        heap.set(string, 1, targets[0]);
        let bytes = heap.headered(Bytes::LAYOUT, BYTES, 8);
        heap.set(bytes, 1, targets[1]);
        let flonum = heap.headered(Flonum::LAYOUT, OTHER, 0);
        heap.set(flonum, 1, targets[2]);
        let code = heap.headered(CodeDesc::LAYOUT, OTHER, 1);
        for k in 1..=5 {
            heap.set(code, k, targets[3]);
        }
        heap.set(code, 6, targets[4]);
        let ephemeron = heap.headered(Ephemeron::LAYOUT, OTHER, 0);
        heap.set(ephemeron, 3, targets[5]);
        let roots = [string, bytes, flonum, code, ephemeron];
        let counts = heap.mark(&roots, None);
        assert!(roots.iter().all(|&r| heap.marked(r)));
        let marked: Vec<bool> = targets.iter().map(|&t| heap.marked(t)).collect();
        // Only the code descriptor's constant, in its tail of values.
        assert_eq!(marked, [false, false, false, false, true, false]);
        assert_eq!(counts.marked_objects, roots.len() as u64 + 1);
    }

    /// A host object of the test model, its field `word`.
    fn host_naming(heap: &Heap, word: Word) -> Word {
        let host = heap.headered(HostHandle::LAYOUT, OTHER, 0);
        heap.set(host, 1, word);
        host
    }

    #[test]
    fn with_no_table_a_host_is_counted_untraced_and_not_followed() {
        let mut heap = Heap::new();
        let decoy = heap.pair(fixnum(3), fixnum(0));
        let host = host_naming(&heap, decoy);
        let cell = heap.headered(Cell::LAYOUT, OTHER, 0);
        heap.set(cell, 1, host);
        let counts = heap.mark_hosts(&[cell], None, None);
        assert!(heap.marked(host) && heap.marked(cell));
        // The host field's word is not a value: it is not followed.
        assert!(!heap.marked(decoy));
        assert_eq!((counts.hosts_untraced, counts.hosts_traced), (1, 0));
        // An id a trace reports twice is queued once, and counted once.
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        let id = HostId::from_parts(70, crate::host::Generation::default());
        marker.host(id);
        marker.host(id);
        marker.fixpoint(None);
        assert_eq!(marker.counts().hosts_untraced, 1);
        assert!(marker.host_queue.is_empty() && marker.host_words.is_empty());
    }

    /// Each payload the marking meets is traced once, however many fields
    /// name it and whether a field or its owner's trace reports it; a word
    /// that names no payload, or a queued one, is counted stale and traces
    /// nothing.
    #[test]
    fn a_payload_s_edges_are_traced_once_inside_the_fixpoint() {
        let mut heap = Heap::new();
        let mut hosts = TestHosts::default();
        let (a, b, c) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
            heap.pair(fixnum(3), fixnum(0)),
        );
        let (_, first) = hosts.add(fixnum(0), vec![a]);
        let (reported, reported_word) = hosts.add(fixnum(0), vec![b]);
        let (_, gone) = hosts.add(fixnum(0), vec![c]);
        hosts.get_mut(2).queue_for_test();
        let stamp = crate::host::Generation::default();
        // Slot 1's index under the first registration's generation: stale.
        let stale = HostId::from_parts(1, stamp).to_word();
        let roots = [
            host_naming(&heap, first),
            host_naming(&heap, first),
            host_naming(&heap, reported_word),
            host_naming(&heap, HostId::from_parts(9, stamp).to_word()),
            host_naming(&heap, stale),
            host_naming(&heap, gone),
        ];
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::with_cap(&heap.spaces, &mut walks, 1);
        // Slot 1 reported by its owner's trace, before and after its field.
        marker.host(reported);
        for &root in &roots {
            marker.pinned(root);
        }
        marker.drain();
        marker.host(reported);
        marker.fixpoint(Some(&hosts));
        marker.break_ephemerons();
        let counts = marker.counts();
        drop(marker);
        assert!(heap.marked(a) && heap.marked(b));
        assert!(!heap.marked(c), "a queued payload was traced");
        assert_eq!(
            (hosts.traces(0), hosts.traces(1), hosts.traces(2)),
            (1, 1, 0)
        );
        assert_eq!(
            (
                counts.hosts_traced,
                counts.stale_host_words,
                counts.hosts_untraced
            ),
            // The stale word is slot 1's own in a release build.
            (2, if crate::GC_CHECK { 3 } else { 2 }, 0)
        );
    }

    /// A payload's trace that reports a payload breaks the seam's contract
    /// (step 6 would queue what step 2 traced), and the marker refuses it.
    #[test]
    #[should_panic(expected = "only an owner reports one")]
    fn a_payload_that_reports_a_payload_is_refused() {
        struct Nested;
        // SAFETY: test-only; the marker refuses the shape before any sweep.
        unsafe impl HostTable<TestModel> for Nested {
            fn id_of(&self, word: Word) -> Option<HostId> {
                Some(HostId::from_parts(
                    (word.raw() >> 3) as u32,
                    crate::host::Generation::default(),
                ))
            }
            fn trace(&self, id: HostId, visitor: &mut dyn SlotVisitor<TestModel>) {
                visitor.host(HostId::from_parts(id.index() + 1, id.generation()));
            }
            fn prune(&mut self, _: &mut dyn FnMut(Word) -> bool) -> Vec<u32> {
                Vec::new()
            }
        }
        let mut heap = Heap::new();
        let root = host_naming(&heap, fixnum(0));
        heap.mark_hosts(&[root], None, Some(&Nested));
    }

    /// Step 2's one fixpoint, in both orders at once: a payload reaches an
    /// ephemeron's key, whose datum names a payload, which reaches another
    /// ephemeron's key. Sequencing the kinds fails either way: payloads and
    /// then ephemerons would break the second ephemeron, ephemerons and
    /// then payloads would leave the first one's woken chain unresolved.
    #[test]
    fn the_fixpoint_interleaves_payloads_and_ephemerons() {
        let mut heap = Heap::new();
        let mut hosts = TestHosts::default();
        let key = heap.pair(fixnum(1), fixnum(0));
        let other_key = heap.pair(fixnum(2), fixnum(0));
        let last = heap.pair(fixnum(3), fixnum(0));
        let (_, holds_key) = hosts.add(fixnum(0), vec![key]);
        let (_, holds_other) = hosts.add(fixnum(0), vec![other_key]);
        let datum = host_naming(&heap, holds_other);
        let first = heap.ephemeron(key, datum);
        let second = heap.ephemeron(other_key, last);
        let roots = [first, second, host_naming(&heap, holds_key)];
        let counts = heap.mark_hosts(&roots, None, Some(&hosts));
        assert!(
            [key, datum, other_key, last]
                .iter()
                .all(|&w| heap.marked(w))
        );
        assert_eq!(heap.get(second, 2), last, "the second ephemeron was broken");
        assert_eq!(
            (
                counts.ephemerons_broken,
                counts.ephemerons_woken,
                counts.hosts_traced
            ),
            (0, 2, 2)
        );
    }

    /// A report that does not validate as an ephemeron, here a vector's
    /// words, is marked strongly and counted.
    #[test]
    fn a_report_that_is_no_ephemeron_is_marked_strongly_and_counted() {
        let mut heap = Heap::new();
        let (key, datum) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
        );
        let holder = heap.vector(&[key, datum]);
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        let base = Address::of_word(holder).get();
        let regions = heap.spaces.regions();
        let (k, d) = (
            regions.slot(Address::new(base + 8)),
            regions.slot(Address::new(base + 16)),
        );
        marker.ephemeron(Address::new(base), k, d);
        marker.drain();
        let counts = marker.counts();
        assert_eq!((counts.marked_objects, counts.strong_ephemerons), (2, 1));
        assert!(heap.marked(key) && heap.marked(datum) && !heap.marked(holder));
    }

    /// Every link word of `ephemerons` is at rest.
    fn at_rest(heap: &Heap, ephemerons: &[Word]) -> bool {
        ephemerons.iter().all(|&e| heap.get(e, 3) == fixnum(0))
    }

    /// An ephemeron whose key is live keeps its words and has its datum
    /// traced.
    #[test]
    fn an_ephemeron_with_a_live_key_traces_its_datum() {
        let mut heap = Heap::new();
        let key = heap.pair(fixnum(1), fixnum(0));
        let datum = heap.pair(fixnum(2), fixnum(0));
        let e = heap.ephemeron(key, datum);
        let counts = heap.mark(&[key, e], None);
        assert!(heap.marked(datum));
        assert_eq!((heap.get(e, 1), heap.get(e, 2)), (key, datum));
        assert!(at_rest(&heap, &[e]));
        assert_eq!((counts.ephemerons_broken, counts.ephemerons_pended), (0, 0));
    }

    /// An ephemeron whose key nothing else reaches is broken, its datum not
    /// traced, even where the datum refers to the key (§9.5).
    #[test]
    fn an_ephemeron_with_a_dead_key_is_broken() {
        let mut heap = Heap::new();
        let key = heap.pair(fixnum(1), fixnum(0));
        let datum = heap.pair(key, fixnum(0));
        let e = heap.ephemeron(key, datum);
        let counts = heap.mark(&[e], None);
        assert!(heap.marked(e) && !heap.marked(key) && !heap.marked(datum));
        assert_eq!((heap.get(e, 1), heap.get(e, 2)), (BWP, BWP));
        assert!(at_rest(&heap, &[e]));
        assert_eq!((counts.ephemerons_pended, counts.ephemerons_broken), (1, 1));
    }

    /// An ephemeron chained on a key that is marked later, through another
    /// ephemeron's datum, is woken and its datum traced.
    #[test]
    fn a_key_marked_later_wakes_its_ephemerons_once() {
        let mut heap = Heap::new();
        let key = heap.pair(fixnum(1), fixnum(0));
        let (d1, d2) = (
            heap.pair(fixnum(2), fixnum(0)),
            heap.pair(fixnum(3), fixnum(0)),
        );
        let (e1, e2) = (heap.ephemeron(key, d1), heap.ephemeron(key, d2));
        // An ephemeron with an immediate key, whose datum is the key, and
        // which the stack reaches last, after the two are chained.
        let opener = heap.ephemeron(fixnum(9), key);
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        marker.pinned(e1);
        marker.pinned(e2);
        marker.drain();
        assert_eq!(marker.counts().ephemerons_pended, 2);
        marker.pinned(opener);
        marker.drain();
        marker.fixpoint(None);
        marker.break_ephemerons();
        let counts = marker.counts();
        drop(marker);
        assert!(heap.marked(d1) && heap.marked(d2));
        assert_eq!(
            (
                counts.chains_woken,
                counts.ephemerons_woken,
                counts.ephemerons_broken
            ),
            (1, 2, 0)
        );
        assert!(at_rest(&heap, &[e1, e2, opener]));
    }

    /// A key with nothing to scan (a string) still wakes what waits on it:
    /// the hint is read before the pointer-free return.
    #[test]
    fn a_pointer_free_key_wakes_its_ephemeron() {
        let mut heap = Heap::new();
        let key = heap.headered(Str::LAYOUT, STR, 3);
        let datum = heap.pair(fixnum(2), fixnum(0));
        let e = heap.ephemeron(key, datum);
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        marker.pinned(e);
        marker.drain();
        marker.pinned(key);
        marker.drain();
        marker.fixpoint(None);
        marker.break_ephemerons();
        let counts = marker.counts();
        drop(marker);
        assert!(heap.marked(datum));
        assert_eq!((heap.get(e, 1), heap.get(e, 2)), (key, datum));
        assert_eq!((counts.chains_woken, counts.ephemerons_broken), (1, 0));
    }

    /// An immediate key is live; a key validation refuses is live and
    /// counted.
    #[test]
    fn immediate_and_foreign_keys_are_live() {
        let mut heap = Heap::new();
        let (d1, d2) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
        );
        let forged = Word::from_raw(0x1234_5674);
        let (e1, e2) = (heap.ephemeron(fixnum(5), d1), heap.ephemeron(forged, d2));
        let counts = heap.mark(&[e1, e2], None);
        assert!(heap.marked(d1) && heap.marked(d2));
        assert_eq!(heap.get(e2, 1), forged);
        assert_eq!((counts.foreign_keys, counts.ephemerons_broken), (1, 0));
    }

    /// An ephemeron a rescan meets again after its scan chained it is
    /// chained once: a second chaining would link it to itself.
    #[test]
    fn an_ephemeron_met_twice_is_chained_once() {
        let mut heap = Heap::new();
        let key = heap.pair(fixnum(1), fixnum(0));
        let datum = heap.pair(fixnum(2), fixnum(0));
        let e = heap.ephemeron(key, datum);
        let other = heap.pair(fixnum(3), fixnum(0));
        heap.start();
        let mut walks = ();
        // A stack of one entry: `other` overflows it and flags the block,
        // whose rescan meets `e` a second time, after its scan chained it.
        let mut marker = Marker::<TestModel>::with_cap(&heap.spaces, &mut walks, 1);
        marker.pinned(e);
        marker.pinned(other);
        marker.drain();
        marker.fixpoint(None);
        marker.break_ephemerons();
        let counts = marker.counts();
        drop(marker);
        assert_eq!(counts.rescanned_blocks, 1);
        assert_eq!(
            (
                counts.ephemerons_scanned,
                counts.ephemerons_pended,
                counts.ephemerons_broken
            ),
            (2, 1, 1)
        );
        assert!(heap.marked(e) && !heap.marked(datum));
        assert_eq!((heap.get(e, 1), heap.get(e, 2)), (BWP, BWP));
    }

    /// A provider's report of an ephemeron's own slots is weak: a dead key
    /// breaks it, a live one traces its datum. Lending the slots the other
    /// way round is no report of the ephemeron, and is strong.
    #[test]
    fn a_reported_ephemeron_is_weak_where_it_validates() {
        let mut heap = Heap::new();
        let (k1, k2) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
        );
        // The live one's datum has a child only it reaches, which the
        // ephemeron's scan must reach.
        let child = heap.pair(fixnum(7), fixnum(0));
        let (d1, d2) = (heap.pair(fixnum(3), fixnum(0)), heap.pair(child, fixnum(0)));
        let (k3, d3) = (
            heap.pair(fixnum(5), fixnum(0)),
            heap.pair(fixnum(6), fixnum(0)),
        );
        let (dead, live, swapped) = (
            heap.ephemeron(k1, d1),
            heap.ephemeron(k2, d2),
            heap.ephemeron(k3, d3),
        );
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        let regions = heap.spaces.regions();
        let slots = |e: Word| {
            let at = Address::new(Address::of_word(e).get());
            (
                at,
                regions.slot(Address::new(at.get() + 8)),
                regions.slot(Address::new(at.get() + 16)),
            )
        };
        marker.pinned(k2);
        for e in [dead, live] {
            let (at, k, d) = slots(e);
            marker.ephemeron(at, k, d);
        }
        let (at, k, d) = slots(swapped);
        marker.ephemeron(at, d, k);
        marker.drain();
        marker.fixpoint(None);
        marker.break_ephemerons();
        let counts = marker.counts();
        drop(marker);
        assert_eq!((heap.get(dead, 1), heap.get(dead, 2)), (BWP, BWP));
        assert!(heap.marked(dead) && !heap.marked(k1) && !heap.marked(d1));
        assert!(heap.marked(live) && heap.marked(d2) && heap.marked(child));
        assert!(heap.marked(k3) && heap.marked(d3) && !heap.marked(swapped));
        assert_eq!((counts.strong_ephemerons, counts.ephemerons_broken), (1, 1));
    }

    /// A report lending one of the ephemeron's own slots and one of
    /// another object's, either way round, is no report of it: both words
    /// are marked strongly and counted, and the ephemeron is left alone.
    #[test]
    fn a_report_with_one_foreign_slot_is_strong() {
        let mut heap = Heap::new();
        let (x, y) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
        );
        let holder = heap.vector(&[x, y]);
        let (k4, d4) = (
            heap.pair(fixnum(3), fixnum(0)),
            heap.pair(fixnum(4), fixnum(0)),
        );
        let (k5, d5) = (
            heap.pair(fixnum(5), fixnum(0)),
            heap.pair(fixnum(6), fixnum(0)),
        );
        let (e4, e5) = (heap.ephemeron(k4, d4), heap.ephemeron(k5, d5));
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        let regions = heap.spaces.regions();
        let word =
            |o: Word, k: usize| regions.slot(Address::new(Address::of_word(o).get() + 8 * k));
        let at = |o: Word| Address::new(Address::of_word(o).get());
        marker.ephemeron(at(e4), word(e4, 1), word(holder, 1));
        marker.ephemeron(at(e5), word(holder, 2), word(e5, 2));
        marker.drain();
        marker.fixpoint(None);
        marker.break_ephemerons();
        let counts = marker.counts();
        drop(marker);
        assert!([k4, x, y, d5].iter().all(|&o| heap.marked(o)));
        assert!(![e4, e5, d4, k5, holder].iter().any(|&o| heap.marked(o)));
        assert_eq!(
            (counts.strong_ephemerons, counts.ephemerons_scanned),
            (2, 0)
        );
        assert_eq!((heap.get(e4, 1), heap.get(e5, 2)), (k4, d5));
    }

    /// A report whose address is no object start of the space is strong:
    /// one off the granule, over words that read as an ephemeron there, and
    /// one outside the reservation.
    #[test]
    fn a_report_off_the_granule_or_outside_the_space_is_strong() {
        let mut heap = Heap::new();
        let (k, d) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
        );
        let (k2, d2) = (
            heap.pair(fixnum(3), fixnum(0)),
            heap.pair(fixnum(4), fixnum(0)),
        );
        let real = heap.ephemeron(fixnum(0), fixnum(0));
        // A vector whose element 0, at 8 past a granule, is an ephemeron's
        // header, followed by a key, a datum and a link at rest.
        let header = heap.get(real, 0);
        let fake = heap.vector(&[header, k, d, fixnum(0)]);
        let mut outside = [header, k2, d2, fixnum(0)];
        let [h, ok, od, _] = &mut outside;
        let out_at = Address::new(std::ptr::from_mut(h).addr());
        let (ok, od) = (HeapSlot::from_mut(ok), HeapSlot::from_mut(od));
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        let regions = heap.spaces.regions();
        let base = Address::of_word(fake).get();
        marker.ephemeron(
            Address::new(base + 8),
            regions.slot(Address::new(base + 16)),
            regions.slot(Address::new(base + 24)),
        );
        marker.ephemeron(out_at, ok, od);
        marker.drain();
        marker.fixpoint(None);
        marker.break_ephemerons();
        let counts = marker.counts();
        drop(marker);
        assert!([k, d, k2, d2].iter().all(|&o| heap.marked(o)) && !heap.marked(fake));
        assert_eq!(counts.strong_ephemerons, 2);
        assert_eq!((counts.ephemerons_pended, counts.ephemerons_broken), (0, 0));
        assert_eq!((heap.get(fake, 2), heap.get(fake, 3)), (k, d));
    }

    /// Marking a key queues its chain at once, at the mark, not in a later
    /// pass over what waits: the hint is gone and the chain counted before
    /// the fixpoint runs.
    #[test]
    fn a_key_wakes_its_chain_when_it_is_marked() {
        let mut heap = Heap::new();
        let key = heap.pair(fixnum(1), fixnum(0));
        let datum = heap.pair(fixnum(2), fixnum(0));
        let e = heap.ephemeron(key, datum);
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        let hint = || {
            let at = Address::new(Address::of_word(key).get());
            heap.spaces.regions().meta(at).load() & KEYHINT
        };
        marker.pinned(e);
        marker.drain();
        assert_ne!(hint(), 0);
        marker.pinned(key);
        assert_eq!(marker.counts().chains_woken, 1);
        assert_eq!(hint(), 0);
        assert!(!heap.marked(datum));
        marker.drain();
        marker.fixpoint(None);
        assert!(heap.marked(datum));
    }

    /// The fixpoint traces a woken datum past itself: the datum's child
    /// reaches another waiting ephemeron's key, whose chain it wakes in
    /// turn.
    #[test]
    fn a_woken_datum_is_traced_past_itself() {
        let mut heap = Heap::new();
        let (k1, k2) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
        );
        let d2 = heap.pair(fixnum(3), fixnum(0));
        let child = heap.pair(k2, fixnum(0));
        let d1 = heap.pair(child, fixnum(0));
        let (e1, e2) = (heap.ephemeron(k1, d1), heap.ephemeron(k2, d2));
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        marker.pinned(e1);
        marker.pinned(e2);
        marker.drain();
        marker.pinned(k1);
        marker.drain();
        marker.fixpoint(None);
        marker.break_ephemerons();
        let counts = marker.counts();
        drop(marker);
        assert!([d1, child, k2, d2].iter().all(|&o| heap.marked(o)));
        assert_eq!((counts.chains_woken, counts.ephemerons_broken), (2, 0));
        assert!(at_rest(&heap, &[e1, e2]));
    }

    /// A large object the full stack has no room for is set aside, not
    /// rescanned, and scanned from where it was left (5d.1, #1056): a long
    /// tail of structure is marked whole through a stack of one entry, as
    /// through the default one, whatever tag or path reached the object.
    #[test]
    fn a_large_object_is_marked_through_a_full_stack() {
        for cap in [None, Some(1)] {
            let mut heap = Heap::of(4 << 20);
            let len = if cfg!(miri) { 1100 } else { 9000 };
            let mut inner = Vec::new();
            let mut elements = vec![fixnum(3); len];
            for k in (0..len).step_by(if cfg!(miri) { 97 } else { 7 }) {
                let a = heap.pair(fixnum(k as u64), fixnum(0));
                let b = heap.pair(a, fixnum(0));
                elements[k] = heap.pair(b, a);
                inner.extend([a, b, elements[k]]);
            }
            let deep = heap.vector(&elements);
            let mut outer = vec![deep; 1100];
            outer[1099] = heap.pair(deep, fixnum(1));
            let root = heap.vector(&outer);
            // A traced object of the other large kinds: a procedure, whose
            // descriptor counts its free variables.
            let code = heap.descriptor(1200);
            let mut free = vec![fixnum(0); 1200];
            free[1199] = heap.pair(root, fixnum(2));
            let f = heap.procedure(code, &free);
            let counts = heap.mark(&[deep, f], cap);
            assert!(inner.iter().all(|&o| heap.marked(o)), "{cap:?}");
            assert!(
                [deep, root, f, code, outer[1099], free[1199]]
                    .iter()
                    .all(|&o| heap.marked(o))
            );
            assert_eq!(counts.large_objects, 3);
            assert_eq!(counts.marked_objects as usize, inner.len() + 6);
            assert_eq!(cap.is_some(), counts.overflows > 0, "{counts:?}");
            assert_eq!(counts.refused_words, 0);
            for (object, granules) in [(deep, len / 2 + 1), (f, 601)] {
                let last = Address::of_word(object).get() + (granules - 1) * GRANULE;
                let meta = heap.spaces.regions().meta(Address::new(last)).load();
                assert_ne!(meta & END, 0, "no END on its last granule");
            }
        }
    }

    /// A large object that holds no reference is marked and not scanned; and
    /// a large key wakes the ephemerons that wait on it.
    #[test]
    fn a_large_leaf_is_not_scanned_and_a_large_key_wakes_its_chain() {
        let mut heap = Heap::new();
        let leaf = heap.headered(Str::LAYOUT, Str::LAYOUT.tag.bits(), 4096);
        let key = heap.vector(&vec![fixnum(0); 1100]);
        let datum = heap.pair(leaf, fixnum(0));
        let e = heap.ephemeron(key, datum);
        // The last root is scanned first: the ephemeron, before its key is
        // marked.
        let holder = heap.pair(key, fixnum(0));
        let counts = heap.mark(&[holder, e], None);
        assert!([leaf, key, datum, e].iter().all(|&o| heap.marked(o)));
        assert_eq!((counts.chains_woken, counts.ephemerons_broken), (1, 0));
        assert_eq!(counts.large_objects, 2);
        assert!(at_rest(&heap, &[e]));
    }

    /// A large object a foreign object holds is marked and scanned, by the
    /// path of a foreign child and by a report handed back after the trace.
    #[test]
    fn a_foreign_object_s_large_child_is_marked_and_scanned() {
        let mut heap = Heap::new();
        let held: Vec<Word> = (0..2).map(|k| heap.pair(fixnum(k), fixnum(0))).collect();
        let large: Vec<Word> = held
            .iter()
            .map(|&h| {
                let mut elements = vec![fixnum(0); 1100];
                elements[1099] = h;
                heap.vector(&elements)
            })
            .collect();
        let mut foreign = TestForeign::default();
        let roots: Vec<Word> = large
            .iter()
            .map(|&v| foreign.add(Foreign::Node(vec![v]), OTHER as u64))
            .collect();
        let counts = heap.mark_lent::<TestModel>(&roots, None, None, Some(&mut foreign));
        assert!(large.iter().chain(&held).all(|&o| heap.marked(o)));
        assert_eq!(counts.large_objects, 2);
    }

    /// A marker dropped with blocks still to rescan clears their flags: the
    /// next marking, overflowing into the same blocks, rescans them.
    #[test]
    fn a_dropped_marker_clears_its_rescan_flags() {
        let mut heap = Heap::new();
        let leaves: Vec<Word> = (0..64).map(|i| heap.pair(fixnum(i), fixnum(0))).collect();
        let holder = heap.vector(&leaves);
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::with_cap(&heap.spaces, &mut walks, 1);
        for &leaf in &leaves[..8] {
            marker.pinned(leaf);
        }
        assert!(!marker.rescan.is_empty());
        drop(marker);
        let counts = heap.mark(&[holder], Some(1));
        assert!(leaves.iter().all(|&o| heap.marked(o)));
        assert_eq!(counts.marked_objects, 65);
    }

    /// A marker dropped with ephemerons still chained, as a panic drops
    /// one, puts their links at rest and clears their keys' hints.
    #[test]
    fn a_dropped_marker_unchains_what_waits() {
        let mut heap = Heap::new();
        let key = heap.pair(fixnum(1), fixnum(0));
        let other = heap.pair(fixnum(2), fixnum(0));
        let es: Vec<Word> = (0..3)
            .map(|i| heap.ephemeron(if i == 2 { other } else { key }, fixnum(0)))
            .collect();
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        for &e in &es {
            marker.pinned(e);
        }
        marker.drain();
        // One chain woken and not yet followed, one still waiting.
        marker.pinned(other);
        assert!(!at_rest(&heap, &es));
        drop(marker);
        assert!(at_rest(&heap, &es));
        let regions = heap.spaces.regions();
        for w in [key, other] {
            let m = regions.meta(Address::new(Address::of_word(w).get())).load();
            assert_eq!(m & KEYHINT, 0);
        }
    }

    /// A chain of ephemerons each keyed on the last one's datum (§9.5's
    /// case for resolving by key): in either order, every key is reached,
    /// each ephemeron is met once and woken at most once, and the work is
    /// linear; in the reverse order a marker that rescans the pending
    /// ephemerons in rounds visits at least n²/8 of them.
    #[test]
    fn a_chain_of_ephemerons_is_linear_in_either_order() {
        let n = if cfg!(miri) { 200 } else { 16 * 1024 };
        for reverse in [false, true] {
            let mut heap = Heap::of(8 << 20);
            let keys: Vec<Word> = (0..=n)
                .map(|i| heap.pair(fixnum(i as u64), fixnum(0)))
                .collect();
            let es: Vec<Word> = (0..n)
                .map(|i| heap.ephemeron(keys[i], keys[i + 1]))
                .collect();
            // A list of the ephemerons, the order a scan meets them in.
            let mut list = fixnum(0);
            let order: Vec<usize> = if reverse {
                (0..n).collect()
            } else {
                (0..n).rev().collect()
            };
            for &i in &order {
                list = heap.pair(es[i], list);
            }
            let counts = heap.mark(&[keys[0], list], None);
            assert!(keys.iter().all(|&k| heap.marked(k)), "reverse {reverse}");
            assert!(at_rest(&heap, &es));
            let n = n as u64;
            assert_eq!(counts.ephemerons_scanned, n);
            assert!(
                counts.ephemerons_pended <= n
                    && counts.ephemerons_woken == counts.ephemerons_pended
            );
            assert_eq!(counts.chains_woken, counts.ephemerons_pended);
            assert_eq!(counts.ephemerons_broken, 0);
            if reverse {
                assert!(counts.ephemerons_pended >= n - 1, "{counts:?}");
                // The round-based reference: each round revisits every
                // ephemeron still pending, in the list's order.
                let mut reached = vec![false; n as usize + 1];
                reached[0] = true;
                let mut pending: Vec<usize> = order.iter().rev().copied().collect();
                let mut visits = 0u64;
                loop {
                    visits += pending.len() as u64;
                    let before = pending.len();
                    pending.retain(|&i| {
                        let live = reached[i];
                        if live {
                            reached[i + 1] = true;
                        }
                        !live
                    });
                    if pending.len() == before {
                        break;
                    }
                }
                assert!(pending.is_empty());
                assert!(visits >= n * n / 8, "{visits} visits");
            } else {
                assert_eq!(counts.ephemerons_pended, 0, "{counts:?}");
            }
        }
    }

    #[test]
    fn forged_and_immediate_roots_mark_nothing_and_forged_ones_are_counted() {
        let mut heap = Heap::new();
        let pair = heap.pair(fixnum(0), fixnum(0));
        let inside = Word::from_raw(pair.raw() + 8);
        let counts = heap.mark(
            &[
                fixnum(7),
                Word::from_raw(0),
                Word::from_raw(0x1234_5674),
                inside,
            ],
            None,
        );
        assert!(!heap.marked(pair));
        assert_eq!(counts.marked_objects, 0);
        assert_eq!(counts.refused_words, 2);
    }

    /// A rescan reads a headerless object by its granules, and a moved
    /// hash's trailing granule is not a value.
    #[test]
    fn a_rescan_skips_a_moved_hash_s_granule() {
        let mut heap = Heap::new();
        let decoy = heap.pair(fixnum(0), fixnum(0));
        let child = heap.pair(fixnum(1), fixnum(0));
        let first = heap.pair(child, fixnum(0));
        let only = heap.pair(fixnum(2), fixnum(0));
        let p = heap.spaces.alloc_small(&heap.buf, &heap.l, 32);
        // SAFETY: 32 new bytes of the spaces' data, unread.
        unsafe { init_pair(p, only, fixnum(0)) };
        let moved = heap
            .spaces
            .regions()
            .stamped(Word::from_raw(p.addr().get() as u64 | PAIR as u64));
        heap.set(moved, 2, decoy);
        heap.set(moved, 3, decoy);
        let at = Address::new(p.addr().get());
        heap.spaces.regions().meta(at).fetch_or(HASH_MOVED);
        // The second root passes a cap of one, so its block is rescanned.
        let counts = heap.mark(&[first, moved], Some(1));
        assert!(counts.rescanned_blocks > 0, "{counts:?}");
        // Its car, which only the rescan reads, is marked; the hash's
        // granule is not followed.
        assert!(heap.marked(moved) && heap.marked(child) && heap.marked(only));
        assert!(!heap.marked(decoy));
    }

    /// A procedure (5c.4, #1055): marked with its descriptor, which word 0
    /// references, and its free variables, as many as the descriptor
    /// counts, its extent sized by them; each counted under its kind.
    #[test]
    fn a_procedure_is_marked_with_its_descriptor_and_free_variables() {
        let mut heap = Heap::new();
        let free: Vec<Word> = (0..5).map(|k| heap.pair(fixnum(k), fixnum(0))).collect();
        let code = heap.descriptor(5);
        let lost = heap.pair(fixnum(9), fixnum(0));
        let f = heap.procedure(code, &free);
        let counts = heap.mark(&[f], None);
        assert!(heap.marked(f) && heap.marked(code));
        assert!(free.iter().all(|&p| heap.marked(p)));
        assert!(!heap.marked(lost));
        // The procedure's 8 + 40 bytes, the descriptor's 48, five pairs.
        assert_eq!(counts.marked_objects, 7);
        assert_eq!(counts.marked_granules, 3 + 3 + 5);
        assert_eq!(
            heap.kinds[Proc::KIND.index()],
            KindMarks {
                objects: 1,
                granules: 3
            }
        );
        assert_eq!(
            heap.kinds[CodeDesc::KIND.index()],
            KindMarks {
                objects: 1,
                granules: 3
            }
        );
        assert_eq!(
            heap.kinds[Pair::KIND.index()],
            KindMarks {
                objects: 5,
                granules: 5
            }
        );
        assert_eq!(counts.refused_words, 0, "{counts:?}");
    }

    /// Procedures of each count up to a few granules: the descriptor's
    /// count, never the object's padding, which is fixnum 0, is its length.
    #[test]
    fn a_procedure_s_length_is_its_descriptor_s_count() {
        for n in 0..6u16 {
            let mut heap = Heap::new();
            let free: Vec<Word> = (0..n)
                .map(|k| heap.pair(fixnum(k.into()), fixnum(0)))
                .collect();
            let code = heap.descriptor(n);
            let f = heap.procedure(code, &free);
            let counts = heap.mark(&[f], None);
            assert!(free.iter().all(|&p| heap.marked(p)), "{n}");
            let granules = Proc::LAYOUT.size_for(n.into()).unwrap() / GRANULE;
            assert_eq!(
                counts.marked_granules,
                granules as u64 + 3 + u64::from(n),
                "{n}"
            );
        }
    }

    /// A procedure of more free variables than a chunk is scanned in
    /// chunks, each rest sized by its extent, as the first was.
    #[test]
    fn a_procedure_longer_than_a_chunk_is_scanned_in_chunks() {
        let mut heap = Heap::new();
        let n = CHUNK as usize * 2 + 5;
        let free: Vec<Word> = (0..n)
            .map(|k| heap.pair(fixnum(k as u64), fixnum(0)))
            .collect();
        let code = heap.descriptor(n as u16);
        let f = heap.procedure(code, &free);
        let counts = heap.mark(&[f], None);
        assert!(free.iter().all(|&p| heap.marked(p)));
        assert_eq!(counts.marked_objects, n as u64 + 2);
    }

    /// An object its referent counts is sized once a referent and marking
    /// (5d.5, #1056): the short path, which knows none of them at first,
    /// answers validation's span for every later one of the same word 0,
    /// and leaves to validation one of another descriptor, though it has
    /// the same slot, one with a moved hash, whose extra granule it does not
    /// count, and one whose extent would leave its block, which validation
    /// refuses.
    #[test]
    fn the_short_path_knows_a_referents_count_once_one_is_marked() {
        use crate::space::blocks::GRANULES_PER_BLOCK;
        let mut heap = Heap::new();
        let free = [fixnum(1), fixnum(2), fixnum(3)];
        let code = heap.descriptor(3);
        // The same slot of the cache, and another count.
        let other = std::iter::repeat_with(|| heap.descriptor(5))
            .find(|&other| recent_slot(other) == recent_slot(code))
            .expect("a descriptor in every slot");
        let [f, g] = [(); 2].map(|()| heap.procedure(code, &free));
        // Two granules, as they are, and a moved hash's.
        let moved = heap.procedure(code, &[fixnum(0); 5]);
        let h = heap.procedure(other, &[fixnum(0); 5]);
        // One in the last granule of its block, two granules long.
        let blobs: Vec<Word> = (0..4)
            .map(|_| heap.headered(Bytes::LAYOUT, BYTES, 8192 - 16))
            .collect();
        heap.start();
        let regions = heap.spaces.regions();
        let last =
            Address::new(Address::of_word(blobs[0]).get() + (GRANULES_PER_BLOCK - 1) * GRANULE);
        assert_eq!(regions.room_from(last), GRANULE);
        regions.slot(last).store(code);
        let tag = f.raw() & 0xF;
        let at_the_end = regions.stamped(Word::from_raw(last.get() as u64 | tag));
        let start = Address::of_word(moved);
        regions.meta(start).fetch_or(HASH_MOVED);

        let mut walks = ();
        let mut marker = Marker::<TestModel>::new(&heap.spaces, &mut walks);
        let locate = |word| regions.locate(TestModel::LAYOUT, word).ok();
        for word in [f, g, h, moved, at_the_end] {
            assert!(matches!(marker.met(word), Met::Other), "{word:?} at first");
        }
        let expected = locate(f);
        assert_eq!(marker.mark(f), expected);
        let Met::Plain(span) = marker.met(g) else {
            panic!("a second procedure of the descriptor")
        };
        assert_eq!(Some(span), locate(g));
        assert_eq!(span.granules, 2);
        for word in [h, moved, at_the_end] {
            assert!(matches!(marker.met(word), Met::Other), "{word:?}");
        }
        assert_eq!(locate(moved).map(|span| span.granules), Some(3));
        assert_eq!(locate(at_the_end), None);
        // One with a moved hash is not what the others are measured by; and
        // the other descriptor takes the slot.
        assert!(marker.mark(moved).is_some());
        assert!(matches!(marker.met(g), Met::Plain(again) if again == span));
        assert!(marker.mark(h).is_some());
        assert!(matches!(marker.met(g), Met::Other));
    }

    /// Word 0 names no descriptor (a cell, a fixnum, a pair): no length,
    /// so the procedure is refused, and nothing it holds is followed.
    #[test]
    fn a_procedure_whose_word_0_names_no_descriptor_is_refused() {
        let mut heap = Heap::new();
        let child = heap.pair(fixnum(1), fixnum(0));
        let cell = heap.headered(Cell::LAYOUT, OTHER, 0);
        let pair = heap.pair(fixnum(2), fixnum(0));
        let codes = [cell, fixnum(3), pair];
        let procs: Vec<Word> = codes
            .iter()
            .map(|&code| heap.procedure(code, &[child]))
            .collect();
        let counts = heap.mark(&procs, None);
        assert!(procs.iter().all(|&f| !heap.marked(f)));
        assert!(!heap.marked(child) && !heap.marked(cell) && !heap.marked(pair));
        assert_eq!(counts.refused_words, 3, "{counts:?}");
        assert_eq!(counts.marked_objects, 0);
    }

    /// A descriptor whose count would take its procedure past the block is
    /// refused, as a header's length past the block is: validation holds
    /// the extent to the block whatever the referent says.
    #[test]
    fn a_count_past_the_block_is_refused() {
        let mut heap = Heap::new();
        let child = heap.pair(fixnum(1), fixnum(0));
        let code = heap.descriptor(1);
        let f = heap.procedure(code, &[child]);
        heap.set(
            code,
            std::mem::offset_of!(CodeDesc, meta) / 8,
            proc_meta(u16::MAX),
        );
        let counts = heap.mark(&[f], None);
        assert!(!heap.marked(f) && !heap.marked(child) && !heap.marked(code));
        assert_eq!(counts.refused_words, 1, "{counts:?}");
    }

    /// A procedure's moved hash's trailing granule is no free variable: the
    /// scan stops at the extent less the granule.
    #[test]
    fn a_procedure_s_scan_skips_a_moved_hash_s_granule() {
        let mut heap = Heap::new();
        let decoy = heap.pair(fixnum(0), fixnum(0));
        let child = heap.pair(fixnum(1), fixnum(0));
        let code = heap.descriptor(1);
        let p = heap.spaces.alloc_small(&heap.buf, &heap.l, 32);
        // SAFETY: 32 new bytes of the spaces' data, unread: a procedure of
        // one free variable and a hash's granule.
        unsafe { init_proc(p, code, 3) };
        let moved = heap
            .spaces
            .regions()
            .stamped(Word::from_raw(p.addr().get() as u64 | PROC as u64));
        heap.set(moved, 1, child);
        heap.set(moved, 2, decoy);
        heap.set(moved, 3, decoy);
        let at = Address::new(p.addr().get());
        heap.spaces.regions().meta(at).fetch_or(HASH_MOVED);
        let counts = heap.mark(&[moved], None);
        assert!(heap.marked(moved) && heap.marked(child) && heap.marked(code));
        assert!(!heap.marked(decoy));
        assert_eq!(counts.marked_granules, 2 + 3 + 1);
    }

    /// Procedures past a cap of one are rescanned, word by word to their
    /// `END`, with no descriptor read, and mark all the same.
    #[test]
    fn procedures_past_the_cap_are_rescanned_by_their_words() {
        let mut heap = Heap::new();
        let code = heap.descriptor(2);
        let n = CHUNK as usize + 9;
        let mut all = vec![code];
        let procs: Vec<Word> = (0..n)
            .map(|k| {
                let a = heap.pair(fixnum(k as u64), fixnum(0));
                let b = heap.pair(a, fixnum(0));
                all.extend([a, b]);
                heap.procedure(code, &[a, b])
            })
            .collect();
        all.extend(&procs);
        let v = heap.vector(&procs);
        all.push(v);
        let counts = heap.mark(&[v], Some(1));
        assert!(
            counts.overflows > 0 && counts.rescanned_blocks > 0,
            "{counts:?}"
        );
        assert!(all.iter().all(|&o| heap.marked(o)));
        assert_eq!(counts.marked_objects, all.len() as u64);
        assert_eq!(
            heap.kinds[Proc::KIND.index()],
            KindMarks {
                objects: n as u64,
                granules: 2 * n as u64
            }
        );
    }

    /// A stale word that marks a granule inside a live vector plants an
    /// `END` there; the rescan still traces the vector to its header's
    /// extent.
    #[test]
    fn a_rescan_takes_a_header_s_extent_past_a_stale_end() {
        let mut heap = Heap::new();
        let child = heap.pair(fixnum(1), fixnum(0));
        let first = heap.pair(child, fixnum(0));
        let elements: Vec<Word> = (0..7).map(|k| heap.pair(fixnum(k), fixnum(0))).collect();
        let v = heap.vector(&elements);
        // Stamped as its granule is, in a check build, so that the stamp
        // (5b.1 PR 3) passes it to the rescan this test is of.
        let stale = Word::from_raw((Address::of_word(v).get() as u64 + 16) | PAIR as u64);
        let stale = heap.spaces.regions().stamped(stale);
        // `v` passes a cap of one, so only the rescan scans it.
        let counts = heap.mark(&[first, v, stale], Some(1));
        assert!(counts.rescanned_blocks > 0, "{counts:?}");
        assert!(elements.iter().all(|&e| heap.marked(e)));
    }

    /// A model whose walk state holds words, each reported pinned when the
    /// marker drains it, as core's walks report what an `Rc` they took
    /// holds. Its pair is `TestModel`'s, on the same tag.
    mod walk_model {
        use crate::visit::{SlotVisitor, WalkState};
        use crate::word::Word;

        #[derive(Default)]
        pub(super) struct Queue {
            pub(super) words: Vec<Word>,
            pub(super) drains: usize,
        }

        impl WalkState<WalkModel> for Queue {
            fn drain<V: SlotVisitor<WalkModel> + ?Sized>(visitor: &mut V) -> bool {
                let Some(word) = visitor.walks().words.pop() else {
                    return false;
                };
                visitor.walks().drains += 1;
                visitor.pinned(word);
                true
            }
        }

        crate::declare_layouts! {
            pub(super) model WalkModel;
            pub(super) table WALK_TABLE;
            walks: Queue;
            kind WalkPair = 0 {
                tag: 0b0100,
                fields { car: value, cdr: value }
            }
        }
        // SAFETY: no field declared fixnum, host or link holds a reference, no kind
        // is written after its initialization unless it has a barrier, and no
        // tag names a foreign object but those `foreign_tags:` names.
        unsafe impl crate::LayoutPromise for WalkModel {}
    }

    mod plain_model {
        crate::declare_layouts! {
            pub(super) model PlainModel;
            pub(super) table PLAIN_TABLE;
            tag_map: 0b0111 => 0b1111;
            kind Two = 0 {
                tag: 0b1111,
                header: 50,
                fields { n: fixnum, a: value, b: value }
            }
            kind Leaf = 1 {
                tag: 0b1101,
                header: 51,
                fields { bits: raw(u64) }
            }
            kind Tailed = 2 {
                tag: 0b1111,
                header: 52,
                fields {},
                tail: values
            }
            kind Held = 3 {
                tag: 0b1111,
                header: 53,
                fields { id: host }
            }
        }
        // SAFETY: no field declared fixnum, raw or host holds a reference, no
        // kind is written after its initialization unless it has a barrier,
        // and no tag names a foreign object.
        unsafe impl crate::LayoutPromise for PlainModel {}
    }

    /// The marker's short path takes exactly the unmarked objects of a
    /// plain kind, or a run, that validation admits, and answers the span it
    /// answers: asked of every tag at every granule of a block of headers,
    /// headers of no kind, fixnums and references, some of the starts marked,
    /// some with a moved hash, and one whose two granules would leave the
    /// block (5c.8, #1055). The run's lengths are short ones, one of half a
    /// block, a block's own and its neighbours, which end in the block or
    /// leave it by where they start, and one no object has (5d.2, #1056).
    #[test]
    fn the_short_path_answers_as_validation_does_for_every_tag() {
        use crate::space::blocks::{BLOCK, GRANULES_PER_BLOCK};
        use plain_model::PlainModel;
        let table = PlainModel::LAYOUT;
        let mut heap = Heap::new();
        // Four bytevectors fill a block, whose every word but their headers
        // is then this test's.
        let blobs: Vec<Word> = (0..4)
            .map(|_| heap.headered(Bytes::LAYOUT, BYTES, 8192 - 16))
            .collect();
        heap.start();
        let base = Address::of_word(blobs[0]).get();
        let regions = heap.spaces.regions();
        assert_eq!(
            regions.room_from(Address::new(base)),
            BLOCK,
            "the bytevectors start their block"
        );
        let word_at =
            |g: usize, tag: u64| regions.stamped(Word::from_raw((base + g * GRANULE) as u64 | tag));
        let epoch = heap.spaces.epoch().get();
        const RUNS: [u64; 9] = [0, 1, 4_095, 2, 3, 2_048, 4_094, 4_096, (1 << 48) - 1];
        for g in 0..GRANULES_PER_BLOCK {
            let at = Address::new(base + g * GRANULE);
            let last = g + 1 == GRANULES_PER_BLOCK;
            let word = match if last { 0 } else { g % 7 } {
                2 => {
                    let length = RUNS[g / 7 % RUNS.len()];
                    Word::from_raw(length << 16 | 52 << 8 | 0x81)
                }
                k @ 0..=3 => Word::from_raw((g as u64 % 3) << 16 | (50 + k as u64) << 8 | 0x81),
                4 => Word::from_raw(99 << 8 | 0x81),
                5 => fixnum(g as u64),
                _ => word_at(g - 1, 0b1111),
            };
            regions.slot(at).store(word);
            regions.meta(at).store(match g % 5 {
                0 if !last => epoch,
                1 if !last => HASH_MOVED,
                _ => 0,
            });
        }
        let (mut plain, mut refused_at_the_end) = (0, 0);
        let mut walks = ();
        let mut marker = Marker::<PlainModel>::new(&heap.spaces, &mut walks);
        // Each pairing of a word and a start byte comes round in 35 granules,
        // which is what Miri asks of, and the last one.
        let asked = if cfg!(miri) {
            35
        } else {
            GRANULES_PER_BLOCK - 1
        };
        for g in (0..asked).chain([GRANULES_PER_BLOCK - 1]) {
            for tag in 0..16 {
                let word = word_at(g, tag);
                let located = regions.locate(table, word).ok();
                let met = marker.met(word);
                let marked = regions.meta(Address::new(base + g * GRANULE)).load() & STATE == epoch;
                let expected = located.filter(|span| {
                    let plain = table.plain(span.kind);
                    !marked && span.meta & HASH_MOVED == 0 && (plain.granules != 0 || plain.run)
                });
                match met {
                    Met::Done => assert!(marked, "{word:?} at {g} is not marked"),
                    Met::Plain(span) => {
                        assert_eq!(Some(span), expected, "tag {tag:#b} at {g}");
                        plain += 1;
                    }
                    Met::Other => {
                        assert!(!marked && expected.is_none(), "tag {tag:#b} at {g}");
                        refused_at_the_end += usize::from(g + 1 == GRANULES_PER_BLOCK);
                    }
                }
            }
        }
        assert!(plain > asked / 7, "{plain} plain objects");
        assert_eq!(
            refused_at_the_end, 16,
            "the last granule's object leaves the block"
        );
    }

    /// A vector's elements are followed, each of them and nothing past the
    /// last (5d.2, #1056): of lengths on both sides of the chunk its first
    /// scan takes, with a reference in its padding, which no allocation
    /// leaves there.
    #[test]
    fn a_vectors_elements_are_followed_and_its_padding_is_not() {
        for len in [1, 2, 4, 255, 256, 257, 300, 512, 514, 1_022] {
            let mut heap = Heap::new();
            let leaves: Vec<Word> = (0..len).map(|_| heap.pair(fixnum(1), fixnum(2))).collect();
            let vector = heap.vector(&leaves);
            let lost = heap.pair(fixnum(3), fixnum(4));
            if len % 2 == 0 {
                heap.set(vector, 1 + len, lost);
            }
            let counts = heap.mark(&[vector], None);
            assert!(leaves.iter().all(|&leaf| heap.marked(leaf)), "{len}");
            assert!(heap.marked(vector) && !heap.marked(lost), "{len}");
            assert_eq!(counts.marked_objects, 1 + len as u64);
        }
    }

    /// A plain kind's values are followed and its other words are not,
    /// whichever path reaches it (5c.8, #1055).
    #[test]
    fn a_plain_kinds_values_are_followed_and_its_fixnum_is_not() {
        use plain_model::PlainModel;
        let two = |heap: &Heap, n: Word, a: Word, b: Word| {
            // The test model's allocator, for an object as long.
            let object = heap.headered(Cont::LAYOUT, OTHER, 3);
            let header = plain_model::Two::LAYOUT.header_word(0).unwrap();
            for (k, word) in [header, n, a, b].into_iter().enumerate() {
                heap.set(object, k, word);
            }
            object
        };
        let mut heap = Heap::new();
        let [behind_n, behind_a, behind_b] =
            [1, 2, 3].map(|n| two(&heap, fixnum(n), fixnum(0), fixnum(0)));
        let root = two(&heap, behind_n, behind_a, behind_b);
        heap.start();
        let mut walks = ();
        let mut marker = Marker::<PlainModel>::new(&heap.spaces, &mut walks);
        marker.pinned(root);
        marker.drain();
        assert_eq!(marker.counts().marked_objects, 3);
        assert_eq!(marker.counts().marked_granules, 6);
        drop(marker);
        for (object, marked) in [
            (root, true),
            (behind_a, true),
            (behind_b, true),
            (behind_n, false),
        ] {
            assert_eq!(heap.marked(object), marked, "{object:?}");
        }
    }

    /// The walk state is drained once the stack and the rescans are empty,
    /// and what it reports is marked and scanned like a root's.
    #[test]
    fn what_only_the_walk_state_holds_is_marked() {
        let mut heap = Heap::new();
        let rooted = heap.pair(fixnum(0), fixnum(0));
        let deeper = heap.pair(fixnum(1), fixnum(0));
        let walked = heap.pair(deeper, fixnum(0));
        let also = heap.pair(fixnum(2), fixnum(0));
        heap.start();
        let mut walks = walk_model::Queue {
            words: vec![walked, also],
            drains: 0,
        };
        let mut marker = Marker::<walk_model::WalkModel>::with_cap(&heap.spaces, &mut walks, 1);
        marker.pinned(rooted);
        marker.drain();
        assert_eq!(marker.counts().marked_objects, 4);
        drop(marker);
        assert!(
            [rooted, walked, deeper, also]
                .iter()
                .all(|&o| heap.marked(o))
        );
        assert_eq!((walks.words.len(), walks.drains), (0, 2));
    }

    #[test]
    fn a_word_reached_twice_is_marked_once() {
        let mut heap = Heap::new();
        let shared = heap.pair(fixnum(0), fixnum(0));
        let a = heap.pair(shared, shared);
        let counts = heap.mark(&[a, shared, a], None);
        assert_eq!(counts.marked_objects, 2);
    }

    /// A small generator for the property test, with no dependency.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0
        }

        fn below(&mut self, n: u64) -> u64 {
            (self.next() >> 33) % n
        }
    }

    /// Stale words over garbage (decision 3 of 5a.6's plan on #1053): the
    /// payloads of 8 KiB bytevectors hold real headers of every code, raw
    /// words and references of every tag into the garbage, and the roots
    /// name granules inside it. Marking at small caps, which rescans, never
    /// panics (an extent the rescan trusted from word 0 read past the
    /// block, and underflowed a tail's room) and never leaves a flag set.
    #[test]
    fn stale_words_over_garbage_never_panic_at_any_cap() {
        let rounds = if cfg!(miri) { 1 } else { 30 };
        let codes = [1u64, 40, 41, 42, 43, 44, 45, 46, 47];
        for round in 0..rounds {
            for cap in [1, 2, 8] {
                let mut rng = Lcg(round * 31 + cap as u64);
                let mut heap = Heap::new();
                let blobs: Vec<Word> = (0..if cfg!(miri) { 2 } else { 12 })
                    .map(|_| heap.headered(Bytes::LAYOUT, BYTES, 8192 - 16))
                    .collect();
                // Untouched bytevectors fill out the last block, 4 a block:
                // a check build poisons a fresh block's bytes until they are
                // allocated, and the marker refuses the poison where a stale
                // extent reaches it (5b.1, #1054), which is not this test's
                // garbage.
                for _ in blobs.len()..blobs.len().next_multiple_of(4) {
                    heap.headered(Bytes::LAYOUT, BYTES, 8192 - 16);
                }
                // Half of them pairs': a headerless tag, which validation
                // takes at its word, whatever word 0 holds.
                // Stamped as the granule it names is, in a check build, so
                // that the stamp (5b.1 PR 3) passes it to the validation
                // this test is of.
                let aimed = |rng: &mut Lcg| {
                    let blob = Address::of_word(blobs[rng.below(blobs.len() as u64) as usize]);
                    let tag = if rng.below(2) == 0 {
                        PAIR as u64
                    } else {
                        rng.below(16)
                    };
                    let word =
                        Word::from_raw((blob.get() as u64 + 16 * (1 + rng.below(511))) | tag);
                    heap.spaces.regions().stamped(word)
                };
                for &blob in &blobs {
                    for k in 1..1024 {
                        let r = rng.next();
                        // Word 0 of a granule is a header half the time.
                        let pick = if k % 2 == 0 && r & 1 == 0 { 0 } else { r % 4 };
                        let word = match pick {
                            0 => {
                                let length = match (r >> 2) % 3 {
                                    0 => (r >> 8) % 8,
                                    1 => (r >> 8) % 4096,
                                    _ => r >> 16,
                                };
                                let code = codes[((r >> 40) % codes.len() as u64) as usize];
                                Word::from_raw(length << 16 | code << 8 | 0x81)
                            }
                            1 => Word::from_raw(rng.next()),
                            2 => aimed(&mut rng),
                            _ => fixnum(r >> 8),
                        };
                        heap.set(blob, k, word);
                    }
                }
                let roots: Vec<Word> = (0..256).map(|_| aimed(&mut rng)).collect();
                heap.mark(&roots, Some(cap));
            }
        }
    }

    /// The kinds of [`TestModel`] as the property test builds them: the
    /// words of each object that are values, which it links, and the words
    /// it fills with references no marker may follow.
    #[derive(Clone, Copy, Debug)]
    enum Shape {
        Pair,
        Vector(usize),
        Str(usize),
        Bytes(usize),
        Flonum,
        Cell,
        Ephemeron,
        HostHandle,
        CodeDesc(usize),
        Cont(usize),
    }

    impl Shape {
        fn random(rng: &mut Lcg) -> Self {
            let len = |rng: &mut Lcg| {
                let most = if rng.below(8) == 0 { 300 } else { 6 };
                rng.below(most) as usize
            };
            match rng.below(10) {
                0 => Shape::Pair,
                1 => Shape::Vector(len(rng)),
                2 => Shape::Str(len(rng) + 1),
                3 => Shape::Bytes(len(rng) + 1),
                4 => Shape::Flonum,
                5 => Shape::Cell,
                6 => Shape::Ephemeron,
                7 => Shape::HostHandle,
                8 => Shape::CodeDesc(len(rng)),
                _ => Shape::Cont(len(rng)),
            }
        }

        fn build(self, heap: &Heap) -> Word {
            match self {
                Shape::Pair => heap.pair(fixnum(0), fixnum(0)),
                Shape::Vector(n) => heap.headered(Vector::LAYOUT, VECTOR, n),
                Shape::Str(n) => heap.headered(Str::LAYOUT, STR, n),
                Shape::Bytes(n) => heap.headered(Bytes::LAYOUT, BYTES, n),
                Shape::Flonum => heap.headered(Flonum::LAYOUT, OTHER, 0),
                Shape::Cell => heap.headered(Cell::LAYOUT, OTHER, 0),
                Shape::Ephemeron => heap.ephemeron(fixnum(0), fixnum(0)),
                Shape::HostHandle => heap.headered(HostHandle::LAYOUT, OTHER, 0),
                Shape::CodeDesc(n) => heap.headered(CodeDesc::LAYOUT, OTHER, n),
                Shape::Cont(n) => heap.headered(Cont::LAYOUT, OTHER, n),
            }
        }

        /// (the words that are values, the words no marker follows).
        fn words(self) -> (Vec<usize>, Vec<usize>) {
            let units = |bytes: usize| (1..bytes.div_ceil(16) * 2).collect();
            match self {
                Shape::Pair => (vec![0, 1], vec![]),
                Shape::Vector(n) | Shape::Cont(n) => ((1..=n).collect(), vec![]),
                Shape::Str(n) => (vec![], units(8 + 4 * n)),
                Shape::Bytes(n) => (vec![], units(8 + n)),
                Shape::Flonum | Shape::HostHandle => (vec![], vec![1]),
                Shape::Cell => (vec![1], vec![]),
                // Its key and datum, which the test links as an
                // ephemeron's; its link stays fixnum 0, as at rest.
                Shape::Ephemeron => (vec![1, 2], vec![]),
                Shape::CodeDesc(n) => ((6..6 + n).collect(), (1..=5).collect()),
            }
        }
    }

    /// What the reference reaches from `roots` over the generator's own
    /// edges, with each ephemeron's datum an edge once its key is reached
    /// (none: an immediate key, always): a search, then a pass over every
    /// ephemeron, in rounds until a pass adds nothing. Naive on purpose; it
    /// shares no code with the marker.
    fn reference(
        edges: &[Vec<usize>],
        weak: &[(Option<usize>, Option<usize>)],
        roots: &[usize],
    ) -> Vec<bool> {
        let mut reached = vec![false; edges.len()];
        let mut work = roots.to_vec();
        loop {
            while let Some(i) = work.pop() {
                if !std::mem::replace(&mut reached[i], true) {
                    work.extend(&edges[i]);
                }
            }
            for (i, &(key, datum)) in weak.iter().enumerate() {
                if let Some(d) = datum
                    && reached[i]
                    && key.is_none_or(|k| reached[k])
                    && !reached[d]
                {
                    work.push(d);
                }
            }
            if work.is_empty() {
                return reached;
            }
        }
    }

    /// Random graphs over all ten kinds, on random roots: what the marker
    /// marks, at every cap, is what the reference reaches, and the
    /// ephemerons it breaks are those whose key it does not reach; a small
    /// cap rescans.
    #[test]
    fn the_marked_set_is_what_a_search_reaches_at_every_cap() {
        let rounds = if cfg!(miri) { 2 } else { 40 };
        let n = if cfg!(miri) { 40 } else { 2000 };
        // Rescans at each small cap, summed over the rounds.
        let mut rescanned = [0; 3];
        for round in 0..rounds {
            for cap in [Some(1), Some(2), Some(8), None] {
                let mut rng = Lcg(round);
                let mut heap = Heap::new();
                let shapes: Vec<Shape> = (0..n).map(|_| Shape::random(&mut rng)).collect();
                let objects: Vec<Word> = shapes.iter().map(|s| s.build(&heap)).collect();
                let mut edges = vec![Vec::new(); n];
                // Each ephemeron's (key, datum), where linked.
                let mut weak = vec![(None, None); n];
                for (i, shape) in shapes.iter().enumerate() {
                    let (values, decoys) = shape.words();
                    for k in values {
                        if rng.below(3) != 0 {
                            let j = rng.below(n as u64) as usize;
                            heap.set(objects[i], k, objects[j]);
                            match (shape, k) {
                                (Shape::Ephemeron, 1) => weak[i].0 = Some(j),
                                (Shape::Ephemeron, _) => weak[i].1 = Some(j),
                                _ => edges[i].push(j),
                            }
                        }
                    }
                    for k in decoys {
                        let j = rng.below(n as u64) as usize;
                        heap.set(objects[i], k, objects[j]);
                    }
                }
                let roots: Vec<usize> = (0..4).map(|_| rng.below(n as u64) as usize).collect();
                let reached = reference(&edges, &weak, &roots);
                let words: Vec<Word> = roots.iter().map(|&i| objects[i]).collect();
                let counts = heap.mark(&words, cap);
                let marked: Vec<bool> = objects.iter().map(|&o| heap.marked(o)).collect();
                assert_eq!(marked, reached, "round {round}, cap {cap:?}");
                // An ephemeron reached with a key not reached is broken; any
                // other keeps its words; every link is at rest.
                for i in 0..n {
                    if !matches!(shapes[i], Shape::Ephemeron) || !reached[i] {
                        continue;
                    }
                    let broken = weak[i].0.is_some_and(|k| !reached[k]);
                    let (key, datum) = (heap.get(objects[i], 1), heap.get(objects[i], 2));
                    if broken {
                        assert_eq!((key, datum), (BWP, BWP), "round {round}, cap {cap:?}");
                    } else {
                        assert_eq!(key, weak[i].0.map_or(fixnum(0), |k| objects[k]));
                        assert_eq!(datum, weak[i].1.map_or(fixnum(0), |d| objects[d]));
                    }
                    assert_eq!(heap.get(objects[i], 3), fixnum(0));
                }
                let expected = reached.iter().filter(|&&r| r).count() as u64;
                assert_eq!(
                    counts.marked_objects, expected,
                    "round {round}, cap {cap:?}"
                );
                assert_eq!(counts.refused_words, 0);
                if let Some(cap) = cap {
                    assert!(counts.stack_peak <= cap);
                }
                if let Some(k) = [Some(1), Some(2), Some(8)].iter().position(|&c| c == cap) {
                    rescanned[k] += counts.rescanned_blocks;
                }
            }
        }
        // Under Miri the graphs are too small to overflow a cap of 8.
        let must = if cfg!(miri) { 1 } else { 3 };
        assert!(
            rescanned[..must].iter().all(|&r| r > 0),
            "rescans at caps 1, 2, 8: {rescanned:?}"
        );
    }

    /// A list of a million pairs whose cars are pairs (§9.3's case for the
    /// order): at most two entries, and no rescan.
    #[test]
    fn a_million_pair_list_with_heap_cars_peaks_at_two_entries() {
        let n = if cfg!(miri) { 500 } else { 1 << 20 };
        let mut heap = Heap::of(if cfg!(miri) { 2 << 20 } else { 48 << 20 });
        let mut list = Word::from_raw(0);
        for k in 0..n {
            let car = heap.pair(fixnum(k), fixnum(0));
            list = heap.pair(car, list);
        }
        let counts = heap.mark(&[list], None);
        assert_eq!(counts.marked_objects, 2 * n);
        assert!(counts.stack_peak <= 2, "{counts:?}");
        assert_eq!((counts.overflows, counts.rescanned_blocks), (0, 0));
    }

    /// A chain a million deep through its cars, each cdr a pair: at a cap of
    /// 64 the stack holds 64 and the rescans walk at most four times the
    /// heap.
    #[test]
    fn a_million_deep_car_chain_at_a_cap_of_64_rescans_at_most_four_heaps() {
        let n = if cfg!(miri) { 500 } else { 1 << 20 };
        let mut heap = Heap::of(if cfg!(miri) { 2 << 20 } else { 48 << 20 });
        let mut chain = fixnum(0);
        for k in 0..n {
            let cdr = heap.pair(fixnum(k), fixnum(0));
            chain = heap.pair(chain, cdr);
        }
        let counts = heap.mark(&[chain], Some(64));
        assert_eq!(counts.marked_objects, 2 * n);
        assert!(counts.stack_peak <= 64, "{counts:?}");
        assert!(counts.rescanned_blocks > 0, "{counts:?}");
        assert!(
            counts.rescanned_granules <= 4 * heap.committed_granules(),
            "{counts:?}, {} granules",
            heap.committed_granules()
        );
    }

    #[test]
    fn the_default_cap_is_a_megabyte_of_entries_or_a_32nd_of_the_blocks() {
        let entries = |bytes: usize| bytes / size_of::<Entry>();
        assert_eq!(default_cap(0), entries(1 << 20));
        assert_eq!(default_cap(1024), entries(1 << 20));
        let blocks = 4096;
        assert_eq!(
            default_cap(blocks),
            entries(blocks as usize * crate::space::blocks::BLOCK / 32)
        );
        let _ = <TestModel as ObjectModel>::LAYOUT;
    }

    /// A block object reaches a foreign one, which reaches a block one and
    /// another foreign one: all are marked, each foreign one traced once,
    /// and a foreign word the space does not know is refused and counted.
    #[test]
    fn what_a_foreign_object_reaches_is_marked_wherever_it_lives() {
        let mut heap = Heap::new();
        let mut foreign = TestForeign::default();
        let (inner, outer) = (
            heap.pair(fixnum(1), fixnum(0)),
            heap.pair(fixnum(2), fixnum(0)),
        );
        let unreached = heap.pair(fixnum(3), fixnum(0));
        let n2 = foreign.add(Foreign::Node(vec![inner]), OTHER as u64);
        let n1 = foreign.add(Foreign::Node(vec![n2, outer, n2]), OTHER as u64);
        let n3 = foreign.add(Foreign::Node(vec![unreached]), OTHER as u64);
        let forged = Word::from_raw((0x7f00_0000_0000 + 16 * 99) | OTHER as u64);
        let root = heap.vector(&[n1, forged]);
        let counts = heap.mark_lent::<TestModel>(&[root], None, None, Some(&mut foreign));
        assert!(heap.marked(inner) && heap.marked(outer) && !heap.marked(unreached));
        assert_eq!(foreign.marks, [true, true, false]);
        let mut traced = foreign.traced.clone();
        traced.sort_unstable();
        assert_eq!(traced, [0, 1]);
        assert_eq!((counts.foreign_marked, counts.refused_words), (2, 1));
        let _ = n3;
    }

    /// A foreign object that reports more block children than the cap
    /// holds: the marker drains the stack inside the trace whenever it
    /// reaches half its cap, so nothing overflows (5b.7, #1054). Without
    /// that drain the pushes past the cap overflowed and rescanned blocks,
    /// as a hash table's arena vector made `hashtable0`'s longest mark do.
    #[test]
    fn a_foreign_objects_children_past_the_cap_never_overflow() {
        let mut heap = Heap::new();
        let mut foreign = TestForeign::default();
        let pairs: Vec<Word> = (0..200)
            .map(|k| {
                let car = heap.pair(fixnum(k), fixnum(0));
                heap.pair(car, fixnum(0))
            })
            .collect();
        // Index 0, an even node: its values go through `child`.
        let node = foreign.add(Foreign::Node(pairs.clone()), OTHER as u64);
        let root = heap.vector(&[node]);
        let counts = heap.mark_lent::<TestModel>(&[root], Some(16), None, Some(&mut foreign));
        assert!(
            pairs
                .iter()
                .all(|&p| heap.marked(p) && heap.marked(heap.get(p, 0)))
        );
        assert_eq!(counts.marked_objects, 1 + 400);
        assert_eq!(
            (counts.overflows, counts.rescanned_blocks),
            (0, 0),
            "{counts:?}"
        );
        assert!(counts.stack_peak <= 16, "{counts:?}");
    }

    /// A block ephemeron that such a drain meets while the foreign space is
    /// lent waits for the trace to return, when its foreign key can be
    /// asked: the key, marked later in the same trace, keeps the datum, and
    /// no key is taken for live unasked (`foreign_keys`). Scanned inside
    /// the trace, the key's question had no space to answer it.
    #[test]
    fn a_block_ephemeron_met_inside_a_foreign_trace_waits_for_its_end() {
        let mut heap = Heap::new();
        let mut foreign = TestForeign::default();
        // Index 0, traced through `child`; the key is index 1.
        let node = foreign.add(Foreign::Node(Vec::new()), OTHER as u64);
        let key = foreign.add(Foreign::Node(Vec::new()), OTHER as u64);
        let datum = heap.pair(fixnum(7), fixnum(0));
        let e = heap.ephemeron(key, datum);
        let mut values = vec![e];
        values.extend((0..20).map(|k| heap.pair(fixnum(k), fixnum(0))));
        values.push(key);
        foreign.set(node, Foreign::Node(values));
        let root = heap.vector(&[node]);
        let counts = heap.mark_lent::<TestModel>(&[root], Some(4), None, Some(&mut foreign));
        assert!(heap.marked(e) && heap.marked(datum), "{counts:?}");
        assert_eq!(
            (counts.foreign_keys, counts.ephemerons_broken),
            (0, 0),
            "{counts:?}"
        );
        assert_eq!(counts.overflows, 0, "{counts:?}");
        assert_eq!(heap.get(e, 2), datum);
    }

    /// An ephemeron of the blocks waiting on a foreign key, which a rescan
    /// meets again, is parked once, and broken once its key is found dead,
    /// its link back at rest.
    #[test]
    fn a_block_ephemeron_on_a_foreign_key_is_parked_once() {
        let mut heap = Heap::new();
        let mut foreign = TestForeign::default();
        let key = foreign.add(Foreign::Node(Vec::new()), OTHER as u64);
        let datum = heap.pair(fixnum(2), fixnum(0));
        let e = heap.ephemeron(key, datum);
        let other = heap.pair(fixnum(3), fixnum(0));
        let counts = heap.mark_lent::<TestModel>(&[e, other], Some(1), None, Some(&mut foreign));
        assert_eq!(counts.rescanned_blocks, 1);
        assert_eq!(
            (
                counts.ephemerons_scanned,
                counts.ephemerons_pended,
                counts.ephemerons_broken,
                counts.foreign_keys
            ),
            (2, 1, 1, 0)
        );
        assert!(!heap.marked(datum));
        assert_eq!(
            (heap.get(e, 1), heap.get(e, 2), heap.get(e, 3)),
            (BWP, BWP, fixnum(0))
        );
    }

    /// `object`'s granule moved to its next generation, as a free moves it
    /// (5b.1 PR 3, #1054): `object`'s word is stale from here on, while
    /// the granule still holds it, so no poison sees it.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn stale(heap: &Heap, object: Word) -> Word {
        heap.spaces
            .regions()
            .next_generation(Address::of_word(object));
        object
    }

    /// 5b.1's positive control for the stamp on the foreign path (PR 3,
    /// #1054): a stale word a foreign object reports is refused where the
    /// marker meets it. In CI's controls step; with that check deleted,
    /// the marker marks the pair.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the stamp is a check build's"
    )]
    #[should_panic(expected = "the marker followed a stale reference")]
    fn a_stale_reference_a_foreign_object_reports_is_refused() {
        let mut heap = Heap::new();
        let mut foreign = TestForeign::default();
        let pair = heap.pair(fixnum(1), fixnum(0));
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        stale(&heap, pair);
        let node = foreign.add(Foreign::Node(vec![pair]), OTHER as u64);
        let root = heap.vector(&[node]);
        heap.mark_lent::<TestModel>(&[root], None, None, Some(&mut foreign));
    }

    /// 5b.1's positive control for the stamp on an ephemeron's key (PR 3,
    /// #1054): a stale key is refused where the marker resolves it, as a
    /// strong edge is. In CI's controls step; with that check deleted, the
    /// ephemeron is traced as if its key were live.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the stamp is a check build's"
    )]
    #[should_panic(expected = "the marker followed a stale reference")]
    fn a_stale_ephemeron_key_is_refused() {
        let mut heap = Heap::new();
        let key = heap.pair(fixnum(1), fixnum(0));
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        stale(&heap, key);
        let datum = heap.pair(fixnum(2), fixnum(0));
        let e = heap.ephemeron(key, datum);
        heap.mark(&[e], None);
    }

    /// A marker dropped before its break leaves no wait behind: a block
    /// ephemeron parked on a foreign key has its link at rest, and a block
    /// key a foreign ephemeron waits on has no `KEYHINT`.
    #[test]
    fn a_marker_dropped_early_leaves_no_foreign_wait() {
        let mut heap = Heap::new();
        let mut foreign = TestForeign::default();
        let fkey = foreign.add(Foreign::Node(Vec::new()), OTHER as u64);
        let bkey = heap.pair(fixnum(1), fixnum(0));
        let e = heap.ephemeron(fkey, fixnum(2));
        let fe = foreign.add(Foreign::Ephemeron(Some((bkey, fixnum(3)))), OTHER as u64);
        heap.start();
        let mut walks = ();
        let mut marker =
            Marker::<TestModel, _>::with_foreign(&heap.spaces, &mut walks, &mut foreign);
        marker.pinned(e);
        marker.pinned(fe);
        marker.drain();
        assert_eq!(marker.counts().ephemerons_pended, 2);
        drop(marker);
        assert_eq!(heap.get(e, 3), fixnum(0));
        let meta = heap
            .spaces
            .regions()
            .meta(Address::new(Address::of_word(bkey).get()));
        assert_eq!(meta.load() & KEYHINT, 0);
    }

    /// Random graphs of block and foreign objects and ephemerons, marked
    /// with stacks of one entry, two and the default, against a marking by
    /// rounds over the same graph: the same objects marked, the same
    /// ephemerons broken, each foreign object traced once.
    #[test]
    fn mixed_graphs_mark_as_a_marking_by_rounds_does() {
        mixed_graphs::<TestModel>(OTHER as u64);
    }

    /// `TestModel`'s kinds, with tag `011` a foreign object's though its
    /// bit 2 is clear, as core's arena pair is (`ObjectModel::FOREIGN_TAGS`).
    enum ForeignPairs {}

    // SAFETY: test-only; `TestModel`'s checked table, no walk state.
    unsafe impl ObjectModel for ForeignPairs {
        const LAYOUT: &'static crate::layout::LayoutTable = TestModel::LAYOUT;
        type Walks = ();
        type Heap = ();
        type Hosts = ();
        const FOREIGN_TAGS: u8 = 1 << 0b011;
    }

    // SAFETY: test-only; `TestModel`'s kinds, whose promise holds, with the
    // foreign tag its tests' foreign objects carry named.
    unsafe impl crate::LayoutPromise for ForeignPairs {}

    /// The same graphs, their foreign objects of tag `011`, under a model
    /// that names it: without `FOREIGN_TAGS` the marker would take them for
    /// immediates, and nothing they reach would be marked.
    #[test]
    fn mixed_graphs_mark_alike_where_a_foreign_tag_has_bit_2_clear() {
        mixed_graphs::<ForeignPairs>(0b011);
    }

    /// The model's predicate: bit 2, or a foreign tag.
    #[test]
    fn a_foreign_tag_is_a_reference_of_its_model_alone() {
        let pairish = Word::from_raw((5 << 4) | 0b011);
        assert!(ForeignPairs::is_reference(pairish));
        assert!(!TestModel::is_reference(pairish));
        for model_says in [ForeignPairs::is_reference, TestModel::is_reference] {
            assert!(!model_says(fixnum(9)) && !model_says(BWP));
            assert!(model_says(Word::from_raw(0x1000 | OTHER as u64)));
        }
    }

    /// `TestModel`'s kinds, with tag `011` naming its pair in the blocks
    /// too ([`LayoutTable::with_tag_map`]): the transitional map under which
    /// core's pairs are in the blocks with their tag (5b.5, #1054).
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

    // SAFETY: test-only; `TestModel`'s kinds, whose promise holds; the
    // map adds no field.
    unsafe impl crate::LayoutPromise for MappedPairs {}

    /// A pair's word under the map: its address and tag `011`, its stamp
    /// kept.
    fn mapped(pair: Word) -> Word {
        Word::from_raw((pair.raw() & !0xF) | 0b011)
    }

    /// A mapped word names its kind's object at its address, for the
    /// model that declares the map alone; a word with bit 3 set, which no
    /// 16-byte-aligned object's word has, names nothing.
    #[test]
    fn a_mapped_tag_names_its_kind_for_its_model_alone() {
        let heap = Heap::new();
        let pair = mapped(heap.pair(fixnum(1), fixnum(2)));
        assert!(MappedPairs::is_reference(pair) && !TestModel::is_reference(pair));
        assert_eq!(
            MAPPED.dispatch_word(pair),
            crate::layout::TagDispatch::Kind(crate::test_model::Pair::KIND)
        );
        let span = heap.spaces.regions().object_at(&MAPPED, pair).unwrap();
        assert_eq!(span.start, Address::of_word(pair));
        assert!(
            heap.spaces
                .regions()
                .object_at(TestModel::LAYOUT, pair)
                .is_none()
        );
        let unaligned = Word::from_raw(pair.raw() | 0b1000);
        assert!(!MappedPairs::is_reference(unaligned));
        assert!(
            heap.spaces
                .regions()
                .object_at(&MAPPED, unaligned)
                .is_none()
        );
        assert!(!MappedPairs::is_reference(fixnum(9)) && !MappedPairs::is_reference(BWP));
    }

    /// The marker follows a mapped word, from a root and from a field,
    /// and judges it by its mark, as it does its kind's own tag; under the
    /// model without the map the same graph's pairs read as immediates.
    #[test]
    fn marking_follows_mapped_pairs() {
        let mut heap = Heap::new();
        let leaf = heap.vector(&[fixnum(7)]);
        let inner = mapped(heap.pair(leaf, fixnum(0)));
        let outer = mapped(heap.pair(fixnum(1), inner));
        let lost = mapped(heap.pair(fixnum(2), fixnum(3)));
        let counts = heap.mark_lent::<MappedPairs>(&[outer], None, None, None);
        assert!(heap.marked(outer) && heap.marked(inner) && heap.marked(leaf));
        assert!(!heap.marked(lost));
        assert_eq!(counts.marked_objects, 3);

        let counts = heap.mark_lent::<TestModel>(&[outer], None, None, None);
        assert_eq!(counts.marked_objects, 0, "{counts:?}");
    }

    /// A foreign object's child of a mapped tag is the blocks' object,
    /// marked as the foreign space reports it (`ForeignVisitor::child`):
    /// core's arena objects holding pairs, from 5b.5 to #1057.
    #[test]
    fn a_foreign_objects_mapped_child_is_marked_in_the_blocks() {
        let mut heap = Heap::new();
        let mut foreign = TestForeign::default();
        let pair = mapped(heap.pair(fixnum(1), fixnum(2)));
        let node = foreign.add(Foreign::Node(vec![pair]), OTHER as u64);
        heap.mark_lent::<MappedPairs>(&[node], None, None, Some(&mut foreign));
        assert!(heap.marked(pair));
    }

    /// `TestModel`'s kinds under the whole map core's words have at 5d's end,
    /// three of whose tags are other kinds' final ones (5d.2, #1056).
    enum Transitional {}

    const TRANSITIONAL: crate::layout::LayoutTable =
        crate::layout::LayoutTable::new("Transitional", crate::test_model::TABLE.kinds())
            .with_tag_map(&[
                (0b011, 0b0100),
                (0b0100, 0b0110),
                (0b0101, 0b1100),
                (0b0110, 0b0101),
                (0b0111, 0b1111),
            ]);

    // SAFETY: test-only; `TestModel`'s kinds in a checked table, no walk
    // state.
    unsafe impl ObjectModel for Transitional {
        const LAYOUT: &'static crate::layout::LayoutTable = &TRANSITIONAL;
        type Walks = ();
        type Heap = ();
        type Hosts = ();
    }

    // SAFETY: test-only; `TestModel`'s kinds, whose promise holds; the map
    // adds no field.
    unsafe impl crate::LayoutPromise for Transitional {}

    /// Each object is marked as the kind its word's tag reads as, where that
    /// tag is another kind's final one: a vector's word has the pair's, and
    /// a closure's the vector's. A mark by the tag's own kind would read a
    /// header as a car, or a descriptor as a header.
    #[test]
    fn marking_reads_a_tag_that_is_another_kinds_final_one() {
        let mut heap = Heap::new();
        let worn = |word: Word, tag: u64| Word::from_raw((word.raw() & !0xF) | tag);
        let held = worn(heap.pair(fixnum(1), fixnum(2)), 0b011);
        let string = worn(
            heap.headered(Str::LAYOUT, Str::LAYOUT.tag.bits(), 4),
            0b0101,
        );
        let inner = worn(heap.vector(&[held, string]), 0b0100);
        let cell = heap.headered(Cell::LAYOUT, OTHER, 0);
        heap.set(cell, 1, inner);
        let code = worn(heap.descriptor(1), 0b0111);
        let closure = worn(heap.procedure(code, &[worn(cell, 0b0111)]), 0b0110);
        let outer = worn(heap.pair(closure, fixnum(0)), 0b011);
        let root = worn(heap.vector(&[outer, fixnum(3)]), 0b0100);
        let lost = worn(heap.vector(&[held]), 0b0100);
        let counts = heap.mark_lent::<Transitional>(&[root], None, None, None);
        for word in [root, outer, closure, code, cell, inner, held, string] {
            assert!(heap.marked(word), "{word:?}");
        }
        assert!(!heap.marked(lost));
        assert_eq!((counts.marked_objects, counts.refused_words), (8, 0));
    }

    /// `TestModel`'s kinds, whose ephemerons hold a cell as a key
    /// ([`ObjectModel::holds_key`]), as core's hold an interned symbol.
    enum HeldCells {}

    // SAFETY: test-only; `TestModel`'s checked table, no walk state.
    unsafe impl ObjectModel for HeldCells {
        const LAYOUT: &'static crate::layout::LayoutTable = TestModel::LAYOUT;
        type Walks = ();
        type Heap = ();
        type Hosts = ();
        fn holds_key(header: Word) -> bool {
            Some(header) == Cell::LAYOUT.header_word(0)
        }
    }

    // SAFETY: test-only; `TestModel`'s kinds, whose promise holds.
    unsafe impl crate::LayoutPromise for HeldCells {}

    /// A key the model holds is marked with the datum, for an ephemeron of
    /// the blocks and for a foreign one, and neither waits nor is broken;
    /// a key of another kind, a headerless one among them, is weak still,
    /// and under a model that holds none so is the cell.
    #[test]
    fn a_key_the_model_holds_is_marked_with_the_datum() {
        for foreign_e in [false, true] {
            let mut heap = Heap::new();
            let mut foreign = TestForeign::default();
            let mut keyed = |heap: &Heap, key: Word, within: Word| {
                let datum = heap.pair(within, fixnum(1));
                let e = if foreign_e {
                    foreign.add(Foreign::Ephemeron(Some((key, datum))), OTHER as u64)
                } else {
                    heap.ephemeron(key, datum)
                };
                (e, datum)
            };
            let under = heap.pair(fixnum(3), fixnum(4));
            let cell = heap.headered(Cell::LAYOUT, OTHER, 0);
            heap.set(cell, 1, under);
            // The held key is reached through its ephemeron alone, not its
            // datum; the weak one through its datum, which keeps neither.
            let (held, datum) = keyed(&heap, cell, fixnum(2));
            let pair = heap.pair(fixnum(5), fixnum(6));
            let (weak, lost) = keyed(&heap, pair, pair);

            let roots = [held, weak];
            let counts = heap.mark_lent::<HeldCells>(&roots, None, None, Some(&mut foreign));
            assert!(heap.marked(cell) && heap.marked(under) && heap.marked(datum));
            assert!(!heap.marked(pair) && !heap.marked(lost));
            assert_eq!((counts.ephemerons_pended, counts.ephemerons_broken), (1, 1));

            // `mark_lent` clears the blocks' marks and leaves the foreign ones.
            foreign.marks.fill(false);
            let counts = heap.mark_lent::<TestModel>(&[held], None, None, Some(&mut foreign));
            assert!(!heap.marked(cell) && !heap.marked(datum));
            assert_eq!(counts.ephemerons_broken, 1);
        }
    }

    /// Steps 6 and 7 judge a foreign object of tag `011` by its mark,
    /// under a model that names the tag: live where marking reached it,
    /// dead where it did not, and never refused.
    #[test]
    fn liveness_judges_a_foreign_object_of_a_foreign_tag() {
        let mut heap = Heap::new();
        let mut foreign = TestForeign::default();
        let reached = foreign.add(Foreign::Node(Vec::new()), 0b011);
        let unreached = foreign.add(Foreign::Node(Vec::new()), 0b011);
        heap.start();
        let mut walks = ();
        let mut marker =
            Marker::<ForeignPairs, _>::with_foreign(&heap.spaces, &mut walks, &mut foreign);
        marker.pinned(reached);
        marker.drain();
        marker.fixpoint(None);
        marker.break_ephemerons();
        assert_eq!(marker.liveness(reached), Some(true));
        assert_eq!(marker.liveness(unreached), Some(false));
        assert_eq!(marker.liveness(fixnum(3)), Some(true));
    }

    /// [`mixed_graphs_mark_as_a_marking_by_rounds_does`]' body, over model
    /// `M`, the foreign objects' words of tag `tag`.
    fn mixed_graphs<M: ObjectModel<Walks = ()>>(tag: u64) {
        const VEC: u64 = 0;
        const EPH: u64 = 1;
        const FNODE: u64 = 2;
        const FEPH: u64 = 3;
        let (seeds, n): (u64, usize) = if cfg!(miri) { (6, 12) } else { (96, 48) };
        for seed in 0..seeds {
            let mut rng = Lcg(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
            let mut heap = Heap::new();
            let mut foreign = TestForeign::default();
            let kinds: Vec<u64> = (0..n).map(|_| rng.below(4)).collect();
            let words: Vec<Word> = kinds
                .iter()
                .map(|&kind| match kind {
                    VEC => heap.vector(&[fixnum(0); 3]),
                    EPH => heap.ephemeron(fixnum(0), fixnum(0)),
                    FNODE => foreign.add(Foreign::Node(Vec::new()), tag),
                    _ => foreign.add(Foreign::Ephemeron(Some((fixnum(0), fixnum(0)))), tag),
                })
                .collect();
            // Each slot another object, three times in four, or a fixnum.
            let mut edges: Vec<Vec<Option<usize>>> = Vec::new();
            for (i, &kind) in kinds.iter().enumerate() {
                let len = if kind == EPH || kind == FEPH { 2 } else { 3 };
                let slots: Vec<Option<usize>> = (0..len)
                    .map(|_| (rng.below(4) != 0).then(|| rng.below(n as u64) as usize))
                    .collect();
                let value = |s: Option<usize>| s.map_or(fixnum(7), |j| words[j]);
                let values: Vec<Word> = slots.iter().map(|&s| value(s)).collect();
                match kind {
                    VEC => (0..3).for_each(|k| heap.set(words[i], 1 + k, values[k])),
                    EPH => (0..2).for_each(|k| heap.set(words[i], 1 + k, values[k])),
                    FNODE => foreign.set(words[i], Foreign::Node(values)),
                    _ => foreign.set(words[i], Foreign::Ephemeron(Some((values[0], values[1])))),
                }
                edges.push(slots);
            }
            let roots: Vec<usize> = (0..3).map(|_| rng.below(n as u64) as usize).collect();
            // The reference, by rounds.
            let mut reached = vec![false; n];
            let mut work = roots.clone();
            loop {
                while let Some(i) = work.pop() {
                    if std::mem::replace(&mut reached[i], true) {
                        continue;
                    }
                    if kinds[i] == VEC || kinds[i] == FNODE {
                        work.extend(edges[i].iter().flatten());
                    }
                }
                for i in 0..n {
                    let eph = kinds[i] == EPH || kinds[i] == FEPH;
                    if eph
                        && reached[i]
                        && edges[i][0].is_none_or(|k| reached[k])
                        && let Some(d) = edges[i][1]
                        && !reached[d]
                    {
                        work.push(d);
                    }
                }
                if work.is_empty() {
                    break;
                }
            }
            let cap = [Some(1), Some(2), None][(seed % 3) as usize];
            let root_words: Vec<Word> = roots.iter().map(|&i| words[i]).collect();
            heap.mark_lent::<M>(&root_words, cap, None, Some(&mut foreign));
            for i in 0..n {
                let at = format!("seed {seed}, object {i} of kind {}", kinds[i]);
                let marked = if kinds[i] < FNODE {
                    heap.marked(words[i])
                } else {
                    foreign.marks[foreign.index(words[i]).unwrap()]
                };
                assert_eq!(marked, reached[i], "{at}");
                let traced = foreign
                    .traced
                    .iter()
                    .filter(|&&t| Some(t) == foreign.index(words[i]))
                    .count();
                assert_eq!(traced, usize::from(kinds[i] == FNODE && reached[i]), "{at}");
                if !reached[i] || !(kinds[i] == EPH || kinds[i] == FEPH) {
                    continue;
                }
                let broken = edges[i][0].is_some_and(|k| !reached[k]);
                if kinds[i] == EPH {
                    let pair = (heap.get(words[i], 1), heap.get(words[i], 2));
                    assert_eq!(pair == (BWP, BWP), broken, "{at}");
                    assert_eq!(heap.get(words[i], 3), fixnum(0), "{at}");
                } else {
                    let object = &foreign.objects[foreign.index(words[i]).unwrap()];
                    assert_eq!(*object == Foreign::Ephemeron(None), broken, "{at}");
                }
            }
        }
    }
}
