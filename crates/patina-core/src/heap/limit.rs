//! The heap's limit (5e.7, #1057; `PRD/GC_PRD.md` §17.3): the most a heap
//! may hold, 4 GiB unless `HeapConfig::max_heap`, `--heap-max` or
//! `PATINA_HEAP_MAX` sets another.
//!
//! **What it counts** ([`Heap::held_bytes`]): the blocks that hold memory,
//! their metadata, and the external bytes. Not the VM's stack, which has a
//! cap of its own, nor the calls the tree-walker has pending, which nothing
//! counts (ruling 6 on #782).
//!
//! **How a heap keeps to it.** A collection is posted a [`RESERVE`] short of
//! the limit, which is what the program may allocate before the safe point
//! that runs it. Three things post it. The byte trigger is held to what the
//! limit leaves above L ([`Heap::within_limit`]): near the limit a heap
//! collects more often. Since a block can hold more memory than objects, a
//! refill that finds the heap has taken another block looks at what it holds
//! now ([`Heap::note_growth`]). And since the heap keeps free blocks, what is
//! charged outside it can bring the two there with less than that allocated
//! (`SharedCounts::take_external_room`): the collection it posts gives those
//! blocks' memory back ([`Heap::check_limit`]).
//!
//! **Where it cannot**, the program is told (5e.9): it is raised a
//! `&heap-exhausted`, which it can catch: by a call that asked for more room
//! than there is, and by the safe point whose collection found the heap full
//! ([`Heap::exhausted`]). It is full where what is live leaves less than a
//! 64th of the limit before the reserve, which would have it collect again
//! and again for next to nothing; and where it has less than half of the
//! reserve left and takes of it, though what is live is less: new blocks,
//! since an object over 256 B needs an empty one until stage 8, or a block's
//! worth outside the heap, where compiled code is (#1354). The
//! handler runs in what is left of the reserve: the next collection is
//! posted halfway from there to the limit, and raises again if it finds no
//! more. The process stops, with a message that names the limit, where a
//! refill takes a block that brings the heap past its limit once every free
//! block's memory has been given back, since the reserve ran out with no safe
//! point to raise from; and where what is charged outside the heap took it
//! past its limit, and a program that was told of it goes on to hold more.
//!
//! **A large request** may not fit while the garbage of a call before it
//! waits for its safe point, or for a trigger that is not near. So a call
//! that is about to make something large asks first ([`Heap::room_for`];
//! 5e.8), and where there is no room the machine collects at the call and
//! makes it again. Where there is still none, the call raises.
//!
//! **What runs long with nothing collected** ([`Stretch`]; 5g.6, #1059) may
//! take more than the reserve before the next safe point, and nothing could be
//! raised from there. So a machine that is about to start one has a
//! collection first, if the heap may have no room for it
//! ([`Heap::make_room_ahead`]).

use super::Heap;
use super::account::GcThreshold;
use super::budget::MemoryLimits;
use super::config::HeapConfig;
use super::gc::AtCall;
use crate::TaggedValue;
use patina_gc::space::blocks::{BLOCK, METADATA_PER_BLOCK};
use patina_gc::space::sos::Spaces;

/// What is kept of the limit for the allocation between a collection's post
/// and its safe point: 64 MiB, or a 16th of a limit under 1 GiB. One call of
/// a primitive has no safe point in it, and may make a list of millions.
const RESERVE: usize = 64 << 20;

/// The collections' worth of allocation a heap may hold at once. A check
/// build keeps what a collection freed out of reuse for two more (5b.1,
/// #1054).
const HELD_OVER: usize = if super::GC_CHECK { 3 } else { 1 };

/// The largest request that no call asks room for: it is the reserve's.
const TRUSTED: usize = 64 << 10;

/// The least that is left to allocate between one `&heap-exhausted` and the
/// next, so that its handler can do something. A refill is charged for all
/// the room it takes, a block at most, and each of the lanes has its own.
const LEAST_FOR_HANDLER: usize = 8 * BLOCK;

/// The data bytes a block's metadata takes one byte beside.
const DATA_PER_METADATA: usize = BLOCK / METADATA_PER_BLOCK;

/// A heap's limit, set when it is made.
#[derive(Clone, Copy, Debug)]
pub(super) struct Limit {
    bytes: usize,
    /// What the heap holds where a collection is posted: a reserve short of
    /// the limit, or halfway to the limit from where a collection left a
    /// heap that is past that.
    posted_at: usize,
    /// What it holds where the process stops: the limit, or a little more
    /// than the first collection to find it past the limit left it with.
    stops_at: usize,
    /// The blocks that held memory when the last collection was over.
    blocks: u32,
    /// The least held outside the heap at the end of a collection, since the
    /// last one that found a block's worth more there than this was.
    outside: usize,
    /// The collections, since the heap last had room, that found it crowded:
    /// it had taken more blocks or held more outside, and has less than half
    /// of the reserve left for more.
    crowded: usize,
    /// Whether the last collection found the heap full.
    full: bool,
    /// [`MemoryLimits::memory_budget`], for `(gc-stats)`.
    budget: Option<usize>,
}

impl Limit {
    /// No limit: an account's before its heap has set its own.
    pub(super) const NONE: Self = Self {
        bytes: usize::MAX,
        posted_at: usize::MAX,
        stops_at: usize::MAX,
        blocks: 0,
        outside: 0,
        crowded: 0,
        full: false,
        budget: None,
    };

    /// The limit `config` asks for on a machine of `limits`, held to what
    /// the reservation of `spaces` can hold: the system may have granted
    /// less than was asked.
    pub(super) fn new(config: &HeapConfig, limits: &MemoryLimits, spaces: &Spaces) -> Self {
        let bytes = |size: u64| usize::try_from(size).unwrap_or(usize::MAX);
        let holds = spaces.regions().blocks() as usize * (BLOCK + METADATA_PER_BLOCK);
        let limit = bytes(config.heap_limit_in(limits)).min(holds);
        Self {
            bytes: limit,
            posted_at: Self::reserve_under(limit),
            stops_at: limit,
            budget: limits.memory_budget().map(bytes),
            ..Self::NONE
        }
    }

    /// Where a collection is posted for a heap that is not full.
    fn reserve_under(limit: usize) -> usize {
        limit - RESERVE.min(limit / 16)
    }
}

/// What a heap answers a call that is about to make something large
/// ([`Heap::room_for`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// There is room, as far as the limit goes.
    Enough,
    /// A collection may make it: the machine is to run one and make the
    /// call again.
    AfterCollection,
    /// There is none: the call raises `&heap-exhausted`.
    None,
}

/// The counts of what has an owner of its own, which a program can keep too
/// many of and not see it: keys of `(gc-stats)`. Of two that grew alike, the
/// first is named.
const COUNTS: [&str; 5] = [
    "symbols",
    "ports",
    "binding-records",
    "namespaces",
    "scope-sets",
];

/// The growth of the heap, in bytes, that one more of a count accounts for:
/// a symbol, or a definition, with its name, its cell and what lists it.
const BYTES_FOR_ONE: usize = 256;

/// The other names [`HeapFull::grew`] may have, `(gc-stats)`'s too.
const CODE: &str = "code-bytes";
const DOCUMENTS: &str = "document-bytes";
const EXTERNAL: &str = "external-bytes";
const LIVE: &str = "live-bytes";

/// What a collection found the heap to keep (5g.3, #1059), for
/// [`Heap::what_grew`].
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Kept {
    live: usize,
    code: usize,
    documents: usize,
    external: usize,
    counts: [usize; COUNTS.len()],
}

/// What a `&heap-exhausted` says of its heap (5g.3, #1059).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeapFull {
    /// The heap's limit in bytes.
    pub limit: usize,
    /// What it holds of that: as the limit counts it, so with its free
    /// blocks and what is held outside it for its objects.
    pub held: usize,
    /// What grew most, by its name in `(gc-stats)`, since the last
    /// collection that found less than half of the limit live; none where
    /// nothing did, and the program asked for too much at once.
    pub grew: Option<&'static str>,
}

impl HeapFull {
    /// The condition's irritants: the limit, what is held, and what grew
    /// most as a symbol, or `#f`.
    pub fn irritants(self, heap: &Heap) -> Vec<TaggedValue> {
        let bytes = |n: usize| TaggedValue::fixnum(i64::try_from(n).unwrap_or(i64::MAX));
        let grew = self
            .grew
            .map_or(TaggedValue::FALSE, |name| heap.intern_symbol(name));
        vec![bytes(self.limit), bytes(self.held), grew]
    }

    /// What [`Display`](std::fmt::Display) wrote, for an error that carries
    /// it as text.
    pub fn read(text: &str) -> Option<Self> {
        let mut words = text.split(' ');
        let limit = words.next()?.parse().ok()?;
        let held = words.next()?.parse().ok()?;
        let grew = words.next()?;
        let mut names = COUNTS.into_iter().chain([CODE, DOCUMENTS, EXTERNAL, LIVE]);
        let grew = match grew {
            "#f" => None,
            _ => Some(names.find(|name| *name == grew)?),
        };
        words.next().is_none().then_some(Self { limit, held, grew })
    }
}

impl std::fmt::Display for HeapFull {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let grew = self.grew.unwrap_or("#f");
        write!(f, "{} {} {grew}", self.limit, self.held)
    }
}

/// What a machine is about to do that allocates with nothing collected until
/// it is over, for [`Heap::make_room_ahead`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stretch {
    /// The expansion and compilation of one form of a library's body, which
    /// the new expander reads in one stretch and finishes in another. The
    /// longest of a bundled library is 22 MiB, `(nieper rbtree)`'s.
    Form,
    /// A library's whole load, as the tree-walker runs one that a call asks
    /// for (the owner's ruling of 2026-12-01, #948). The longest is 330 MiB,
    /// `(patina proof)`'s.
    Load,
}

impl Stretch {
    /// The room it is to have under `limit`, if a collection can make it: as
    /// much as the longest takes, but of a small limit only a part, or a
    /// program that keeps most of one would collect before every form.
    fn room(self, limit: usize) -> usize {
        match self {
            Self::Form => (32 << 20).min(limit / 4),
            Self::Load => (512 << 20).min(limit / 2),
        }
    }
}

impl Heap {
    /// Post a collection for the safe point right before `ahead`, if the
    /// limit may have no room for it as the heap stands. Not where next to
    /// nothing was allocated since the last one, which would then find next
    /// to nothing.
    ///
    /// It only makes it rare that such a stretch ends the process: one that
    /// takes more than live data leaves still does.
    pub fn make_room_ahead(&self, ahead: Stretch) {
        let limit = self.heap_limit();
        let short = || self.held_bytes().saturating_add(ahead.room(limit)) > limit;
        if self.bytes_since_gc() >= limit / 64
            && self.mutator().no_gc_depth() == 0
            && self.gc_threshold() != GcThreshold::NEVER
            && short()
        {
            self.raise_pending();
        }
    }

    /// What a `&heap-exhausted` raised now says of the heap.
    #[cold]
    pub fn heap_full(&self) -> HeapFull {
        HeapFull {
            limit: self.heap_limit(),
            held: self.held_bytes(),
            grew: self.what_grew(),
        }
    }

    /// What the last collection kept.
    fn kept(&self) -> Kept {
        Kept {
            live: self.live_bytes(),
            code: self.code_bytes(),
            documents: self.document_bytes(),
            external: self.external_bytes(),
            counts: [
                self.intern_table.with(|table| table.len()),
                self.port_entries(),
                self.binding_records(),
                self.namespaces(),
                self.scope_sets(),
            ],
        }
    }

    /// [`HeapFull::grew`]. A name has to account for its part of the growth:
    /// compiled code or source text for half of the bytes, and a count for
    /// one in every [`BYTES_FOR_ONE`], since what it counts brings others
    /// along. What is left is the program's own: outside the heap, a port's
    /// text, or its objects.
    ///
    /// Since the heap was half full, and not since the collection before:
    /// near the limit those are so close that what grew between two is
    /// chance.
    fn what_grew(&self) -> Option<&'static str> {
        let (from, now) = (self.account.shared.kept.get(), self.kept());
        let live = now.live.saturating_sub(from.live);
        if live < self.heap_limit() / 64 {
            return None;
        }
        let most_of = |now: usize, from: usize| now.saturating_sub(from) >= live / 2;
        if most_of(now.code, from.code) {
            return Some(CODE);
        }
        if most_of(now.documents, from.documents) {
            return Some(DOCUMENTS);
        }
        let grown = |i: usize| now.counts[i].saturating_sub(from.counts[i]);
        // `max_by_key` answers the last of equals.
        let most = (0..COUNTS.len()).rev().max_by_key(|i| grown(*i))?;
        if grown(most) >= live.div_ceil(BYTES_FOR_ONE) {
            return Some(COUNTS[most]);
        }
        Some(match most_of(now.external, from.external) {
            true => EXTERNAL,
            false => LIVE,
        })
    }

    /// The heap's limit in bytes: `(gc-stats)`'s `heap-limit`.
    pub fn heap_limit(&self) -> usize {
        self.account.shared.limit.get().bytes
    }

    /// The memory the process may use, as the heap read it when it was made
    /// ([`MemoryLimits::memory_budget`]): `(gc-stats)`'s `memory-budget`.
    pub fn memory_budget(&self) -> Option<usize> {
        self.account.shared.limit.get().budget
    }

    /// What the limit counts, now.
    fn held_bytes(&self) -> usize {
        self.footprint().saturating_add(self.metadata_bytes())
    }

    /// What may be allocated before the heap holds `up_to`, as the
    /// collection just run found it: with L in as few blocks as hold it,
    /// since the free room in the others is allocated in before the heap
    /// grows.
    fn room_above_live(&self, up_to: usize) -> usize {
        let live = self.live_bytes();
        let in_blocks = live.saturating_sub(self.external_bytes());
        let needed = live.saturating_add(in_blocks / DATA_PER_METADATA);
        let room = up_to.saturating_sub(needed);
        room - room / DATA_PER_METADATA
    }

    /// The limit, if the last collection found the heap full. The safe point
    /// that ran it raises `&heap-exhausted` then.
    pub fn exhausted(&self) -> Option<usize> {
        let limits = self.account.shared.limit.get();
        limits.full.then_some(limits.bytes)
    }

    /// What the limit leaves to allocate before the next collection must be
    /// posted, as the collection just run found the heap: what is short of
    /// the reserve, if that is a 64th of the limit at least.
    fn room_to_next(&self) -> Option<usize> {
        let limit = self.heap_limit();
        let room = self.room_above_live(Limit::reserve_under(limit));
        (room >= limit / 64).then_some(room)
    }

    /// `threshold`, its byte trigger no further off than the limit leaves
    /// room for. Only right after a collection.
    pub(super) fn within_limit(&self, threshold: GcThreshold) -> GcThreshold {
        if threshold.bytes == usize::MAX {
            return threshold;
        }
        // A full heap has half of what is left of the reserve, and no less
        // than a handler can do something in ([`Heap::check_limit`]).
        let left = || self.room_above_live(self.heap_limit()) / 2;
        let room = self.room_to_next();
        let room = room.unwrap_or_else(|| left().max(LEAST_FOR_HANDLER * HELD_OVER));
        GcThreshold {
            bytes: threshold.bytes.min(room / HELD_OVER),
            ..threshold
        }
    }

    /// A refill's look at whether the heap has taken a block since the last
    /// refill: only then can it have come nearer its limit with no bytes
    /// charged for it. An object's memory is not written yet, so a heap past
    /// its limit stops here before it takes the pages.
    #[inline]
    pub(super) fn note_growth(&self) {
        let Some(blocks) = self.blocks_held() else {
            return;
        };
        if blocks > self.account.shared.blocks_seen.replace(blocks) {
            self.grew();
        }
    }

    /// The blocks that hold memory; none while a collection has the
    /// collector out.
    #[inline]
    fn blocks_held(&self) -> Option<u32> {
        let region = self.region.as_ref()?;
        Some(region.spaces().pool().committed_blocks())
    }

    /// [`Self::note_growth`], of a heap that has taken a block.
    #[cold]
    #[inline(never)]
    fn grew(&self) {
        let held = self.keep_to_limit();
        let limits = self.account.shared.limit.get();
        if held > limits.stops_at {
            stop(held, limits.bytes);
        }
        // Not where nothing collects unasked, as under `PATINA_GC=0`: such a
        // heap grows to its limit.
        if self.near_limit() && self.gc_threshold() != GcThreshold::NEVER {
            self.raise_pending();
            self.account.shared.overdue_at.set(0);
        }
    }

    /// Where the heap holds more than its limit, or what is held outside it
    /// posted a collection since the last look, give back the memory of its
    /// free blocks. Answers what it holds then.
    fn keep_to_limit(&self) -> usize {
        let shared = &self.account.shared;
        let limit = shared.limit.get().bytes;
        if shared.external_over.take() || self.held_bytes() > limit {
            self.give_blocks_back(0);
        }
        let held = self.held_bytes();
        self.set_external_room(held);
        held
    }

    /// The memory of the blocks with nothing in them, which the heap fills
    /// before it takes others. Finishes the last collection's sweep.
    fn empty_bytes(&self) -> usize {
        let mut blocks = 0;
        self.sweep_timed(|region| {
            blocks = region.spaces().empty_blocks() as usize;
            false
        });
        blocks * BLOCK
    }

    /// Give the memory of free blocks back to the system, but for `keep`
    /// bytes of them.
    fn give_blocks_back(&self, keep: usize) {
        self.sweep_timed(|region| {
            region.sweep_now(keep);
            false
        });
    }

    /// What may be charged outside a heap that holds `held` before it posts
    /// a collection.
    fn set_external_room(&self, held: usize) {
        let shared = &self.account.shared;
        let limits = shared.limit.get();
        // Up to where a collection is posted, or to the limit for a heap so
        // scattered that it is past that: not one for every charge.
        let up_to = match limits.posted_at {
            posted_at if held <= posted_at => posted_at,
            _ => limits.bytes,
        };
        shared.external_room.set(match self.gc_threshold() {
            GcThreshold::NEVER => isize::MAX,
            _ => up_to as isize - held as isize,
        });
    }

    /// Whether the limit has room for the `bytes` bytes that a call is about
    /// to make, in the heap or outside it. Asked before the call has done
    /// anything. Where there is none and a collection may run here, the call
    /// answers what has the machine collect ([`AtCall::Room`]) and call it
    /// again. Said once, or a check build could not have the memory of what
    /// the collection freed: [`HELD_OVER`] times there. Otherwise, and where
    /// there is no room still, the call raises.
    ///
    /// The zeal modes have a collection first for every request, so that
    /// their lanes try the point; the ones that never collect unasked have
    /// none.
    ///
    /// [`AtCall::Room`]: crate::AtCall::Room
    #[inline]
    pub fn room_for(&self, bytes: usize) -> Room {
        if super::GC_CHECK || bytes > TRUSTED {
            return self.ask_room(bytes);
        }
        Room::Enough
    }

    /// Whether [`Self::room_for`] could say anything but [`Room::Enough`] to
    /// `bytes`, or to fewer.
    #[inline]
    pub(super) fn may_lack_room(&self, bytes: usize) -> bool {
        (super::GC_CHECK || bytes > TRUSTED) && {
            let threshold = self.gc_threshold();
            let limit = self.account.shared.limit.get().bytes;
            let over = || self.held_bytes().saturating_add(bytes) > limit;
            threshold.polls == 0 || over()
        }
    }

    #[cold]
    #[inline(never)]
    fn ask_room(&self, bytes: usize) -> Room {
        let asked = &self.account.shared.room_asked;
        let threshold = self.gc_threshold();
        let zeal = threshold.polls == 0;
        let most = if zeal { 1 } else { HELD_OVER };
        let may_collect = self.mutator().driver_out()
            && self.mutator().no_gc_depth() == 0
            && threshold != GcThreshold::NEVER
            && usize::from(asked.get()) < most;
        // Of a call made again too: what the collection it had freed is the
        // system's again before the call takes more.
        let lacks = !(zeal && may_collect) && self.lacks_room(bytes);
        // No collection makes room for more than the limit.
        let first = may_collect && (zeal || lacks && bytes < self.heap_limit());
        asked.set(if first { asked.get() + 1 } else { 0 });
        match (first, lacks) {
            (true, _) => Room::AfterCollection,
            (_, true) => Room::None,
            _ => Room::Enough,
        }
    }

    /// Whether the limit has no room for `bytes` more, with the memory of
    /// the free blocks given back.
    fn lacks_room(&self, bytes: usize) -> bool {
        let limit = self.account.shared.limit.get().bytes;
        if bytes <= TRUSTED {
            return false;
        }
        let needed = bytes
            .div_ceil(BLOCK)
            .saturating_mul(BLOCK + METADATA_PER_BLOCK);
        let over = || self.held_bytes().saturating_add(needed) > limit;
        over() && {
            self.give_blocks_back(0);
            self.set_external_room(self.held_bytes());
            over()
        }
    }

    /// What the call that was just told to have a collection first is to
    /// have: room, or the idle collection of a wait (`heap/idle.rs`).
    pub(super) fn asked_at_call(&self) -> AtCall {
        match self.account.shared.room_asked.get() {
            0 => AtCall::Idle,
            _ => AtCall::Room,
        }
    }

    /// The call in hand is given up, by an interrupt that came before it was
    /// made again: the next one is to have the collection it asks for.
    #[cold]
    pub fn call_given_up(&self) {
        self.account.shared.room_asked.set(0);
    }

    /// Stops the process where one object of `bytes` bytes is more than the
    /// limit by itself: the reservation, which may be smaller, would end it
    /// without a word of the limit.
    #[inline]
    pub(super) fn check_large(&self, bytes: usize) {
        let limit = self.account.shared.limit.get().bytes;
        if bytes > limit {
            stop(bytes, limit);
        }
    }

    /// Whether a collection is due for the limit's sake, for the reason the
    /// log gives.
    pub(super) fn near_limit(&self) -> bool {
        self.held_bytes() > self.account.shared.limit.get().posted_at
    }

    /// The end of a collection: keep to the limit, and see whether the heap
    /// is full and where the next collection is posted. A heap still in the
    /// reserve, whose blocks no collection empties, would otherwise have one
    /// for each block it takes (#1345).
    ///
    /// Only what is charged outside the heap with no room asked for, as the
    /// frames a capture holds are, takes it past its limit. It then has room
    /// for a handler, once: the process stops where a later collection finds
    /// more than that held, and the heap has not been within its limit since.
    /// Room anew at each would let a program that catches on and on grow for
    /// good.
    pub(super) fn check_limit(&self) {
        let shared = &self.account.shared;
        let mut limits = shared.limit.get();
        let outside = self.external_bytes();
        // By a block's worth outside too, since the code of the form that
        // runs, or a file it has open, is no sign that the heap fills up.
        let more_outside = outside >= limits.outside.saturating_add(BLOCK);
        let grew = self.blocks_held() > Some(limits.blocks) || more_outside;
        let reserve_from = Limit::reserve_under(limits.bytes);
        let mut held = self.keep_to_limit();
        if held > reserve_from {
            // What is empty of the reserve goes back. Moving the post for
            // blocks the heap is to fill again would use the reserve up.
            let over = (held - reserve_from).next_multiple_of(BLOCK);
            self.give_blocks_back(self.empty_bytes().saturating_sub(over));
            held = self.held_bytes();
        }
        let left = limits.bytes.saturating_sub(held);
        let crowded = left < (limits.bytes - reserve_from) / 2;
        limits.blocks = self.blocks_held().unwrap_or(0);
        // The least and not the last, so that slow growth adds up.
        if more_outside || outside < limits.outside {
            limits.outside = outside;
        }
        limits.crowded = match (crowded, grew) {
            (true, true) => limits.crowded + 1,
            (true, false) => limits.crowded,
            (false, _) => 0,
        };
        // Not at once in a check build, where the garbage of the last two
        // collections is held as if it were live.
        limits.full = self.room_to_next().is_none() || grew && limits.crowded >= HELD_OVER;
        limits.posted_at = match held > reserve_from || limits.full {
            true => held + (left / 2).max(LEAST_FOR_HANDLER),
            false => reserve_from,
        };
        limits.stops_at = match left {
            0 if limits.stops_at > limits.bytes => limits.stops_at,
            0 => held + LEAST_FOR_HANDLER,
            _ => limits.bytes,
        };
        if held > limits.stops_at {
            stop(held, limits.bytes);
        }
        shared.limit.set(limits);
        self.set_external_room(held);
        if self.live_bytes() < limits.bytes / 2 {
            shared.kept.set(self.kept());
        }
    }
}

/// Stop the process with one line on stderr. An abort and not a panic, for
/// the reasons `Reservation::ensure_within` gives, whose end of the heap this
/// one comes before. What the program wrote to the file ports it has open is
/// written out first, as at an exit.
#[cold]
#[inline(never)]
fn stop(needs: usize, limit: usize) -> ! {
    use std::io::Write as _;
    let failures = crate::port::flush_open_output_files();
    let _ = writeln!(
        std::io::stderr(),
        "patina: the heap is full: it needs {needs} bytes, and its limit is {limit} \
         (--heap-max or PATINA_HEAP_MAX sets another)"
    );
    for (path, error) in failures {
        let _ = writeln!(std::io::stderr(), "patina: {}: {error}", path.display());
    }
    std::process::abort()
}

// The limits under test are far under the reservation a heap gets here, and
// over the one it gets under Miri.
#[cfg(all(test, not(miri)))]
mod tests {
    use super::*;
    use crate::TaggedValue;
    use crate::heap::gc::{GcController, GcMode};
    use crate::heap::telemetry::CollectReason;
    use crate::heap::{Owned, SharedHeap, new_shared_heap_with};
    use crate::{GcDriver, NoGcScope};
    use std::cell::RefCell;
    use std::time::Duration;

    const MIB: usize = 1 << 20;

    /// A heap of `mib` MiB and its controller, wired up as a backend's are.
    fn limited(mib: u64, mode: GcMode) -> (SharedHeap, RefCell<GcController>) {
        let shared = new_shared_heap_with(HeapConfig::new().max_heap(mib << 20));
        let gc = RefCell::new(GcController::new(mode));
        shared
            .borrow()
            .set_gc_threshold(gc.borrow().current_threshold());
        (shared, gc)
    }

    /// Collect with nothing rooted but what the heap holds itself, and
    /// answer what brought it, as the machine and the log have it.
    fn collect(shared: &SharedHeap, gc: &RefCell<GcController>) -> CollectReason {
        gc.borrow_mut().collect(&mut shared.borrow_mut(), &[], None);
        let reason = shared.borrow().telemetry.with(|telemetry| {
            let record = telemetry.unfinished.as_ref();
            record.expect("the collection just run").reason
        });
        GcController::finish_collection(gc, shared, Duration::ZERO);
        reason
    }

    /// Pairs, in blocks of their own, until a collection is posted.
    fn pairs_until_posted(heap: &Heap) {
        while !heap.mutator().gc_posted() {
            heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        }
    }

    #[test]
    fn a_heap_has_the_limit_its_configuration_gives() {
        assert_eq!(limited(32, GcMode::On).0.borrow().heap_limit(), 32 * MIB);
        assert_eq!(limited(1, GcMode::On).0.borrow().heap_limit(), 16 * MIB);
        let limits = MemoryLimits::detect();
        let heap = Heap::new();
        assert_eq!(
            heap.memory_budget(),
            limits.memory_budget().map(|b| b as usize)
        );
        // A reservation too small for the default, as in a small address
        // space, cuts the limit too.
        let default = limits.default_heap_limit();
        if limits.heap_reservation_bytes() >= limits.heap_reservation_for(default) {
            assert_eq!(heap.heap_limit() as u64, limits.default_heap_limit());
        }
    }

    /// A collection is posted ahead of a stretch that the limit may have no
    /// room for, where it can find something and may run.
    #[test]
    fn a_collection_is_posted_ahead_of_what_may_not_fit() {
        let ahead = |mode, live: usize, garbage: usize, stretch, nested: bool| {
            let (shared, gc) = limited(128, mode);
            let outside = shared.borrow().external_bytes_handle();
            outside.charge(live * MIB);
            collect(&shared, &gc);
            outside.charge(garbage * MIB);
            assert!(!shared.borrow().mutator().gc_posted());
            let _scope = nested.then(|| NoGcScope::enter(&shared));
            shared.borrow().make_room_ahead(stretch);
            shared.borrow().mutator().gc_posted()
        };
        use Stretch::{Form, Load};
        let on = GcMode::On;
        // A form is to have 32 MiB, a load 64.
        assert!(!ahead(on, 80, 8, Form, false));
        assert!(ahead(on, 90, 8, Form, false));
        assert!(!ahead(on, 50, 8, Load, false));
        assert!(ahead(on, 60, 8, Load, false));
        // Next to no garbage, where nothing may collect, and no collector.
        assert!(!ahead(on, 90 + 8, 1, Form, false));
        assert!(!ahead(on, 90, 8, Form, true));
        assert!(!ahead(GcMode::Off, 90, 8, Form, false));
    }

    /// What grew is told since the heap was half full, however many
    /// collections it has had since, and not from its start.
    #[test]
    fn what_grew_is_told_from_the_last_collection_with_room() {
        let (shared, gc) = limited(64, GcMode::On);
        let outside = shared.borrow().external_bytes_handle();
        let grew = || {
            collect(&shared, &gc);
            shared.borrow().heap_full().grew
        };
        outside.charge(30 * MIB);
        assert_eq!(grew(), None);
        let kept: Vec<_> = (0..50_000)
            .map(|i| {
                let heap = shared.borrow();
                heap.hold(heap.intern_symbol(&format!("{i:0100}")))
            })
            .collect();
        for _ in 0..3 {
            assert_eq!(grew(), Some("symbols"));
        }
        outside.charge(20 * MIB);
        assert_eq!(grew(), Some(EXTERNAL));
        outside.release(45 * MIB);
        drop(kept);
        assert_eq!(grew(), None);
    }

    /// An error carries what the condition says as text.
    #[test]
    fn what_a_full_heap_says_is_read_back_from_its_text() {
        for grew in [
            None,
            Some("symbols"),
            Some("scope-sets"),
            Some(CODE),
            Some(LIVE),
        ] {
            let full = HeapFull {
                limit: 32 * MIB,
                held: 31,
                grew,
            };
            assert_eq!(HeapFull::read(&full.to_string()), Some(full));
        }
        for other in ["", "33554432", "33554432 31", "1 2 other", "1 2 #f 3"] {
            assert_eq!(HeapFull::read(other), None, "{other}");
        }
    }

    /// A heap with 30 MiB live collects at 2L more, 60 MiB, unless its limit
    /// leaves less: 64 MiB leaves 30, less the metadata of blocks to hold it.
    #[test]
    fn the_byte_trigger_is_held_to_what_the_limit_leaves() {
        for (mib, expected) in [(1024, None), (64, Some(27 * MIB..=28 * MIB))] {
            let (shared, gc) = limited(mib, GcMode::On);
            let kept = shared.borrow().external_bytes_handle();
            kept.charge(30 * MIB);
            collect(&shared, &gc);
            let heap = shared.borrow();
            let live = heap.live_bytes();
            assert!(live >= 30 * MIB);
            let trigger = heap.gc_threshold().bytes;
            match expected {
                Some(range) => assert!(range.contains(&(trigger * HELD_OVER)), "{trigger}"),
                None => assert_eq!(trigger, 2 * live),
            }
            kept.release(30 * MIB);
        }
    }

    /// A heap that comes near its limit before its byte trigger posts a
    /// collection, and has the reserve left when it does. One that never
    /// collects unasked is let grow to the limit.
    #[test]
    fn a_heap_that_grows_near_its_limit_posts_a_collection() {
        let (shared, gc) = limited(32, GcMode::On);
        let late = GcThreshold::bytes(60 * MIB);
        shared.borrow().set_gc_threshold(late);
        pairs_until_posted(&shared.borrow());
        let held = shared.borrow().held_bytes();
        assert!((30 * MIB..=30 * MIB + 2 * BLOCK).contains(&held), "{held}");
        // Past there, what is held outside may still take it to the limit.
        let room = shared.borrow().account.shared.external_room.get();
        assert_eq!(room, (32 * MIB - held) as isize);
        assert_eq!(collect(&shared, &gc), CollectReason::Limit);
        assert!(!shared.borrow().mutator().gc_posted());

        let (shared, _) = limited(32, GcMode::Off);
        let heap = shared.borrow();
        while heap.held_bytes() <= 31 * MIB {
            heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        }
        assert!(!heap.mutator().gc_posted());
    }

    /// A call is told to have a collection first where the limit has no room
    /// for what it asks, and one could run: once, or until the memory is
    /// free in a check build. A free block's memory is room (5e.8).
    #[test]
    fn a_call_asks_for_the_room_the_limit_does_not_have() {
        let (shared, gc) = limited(32, GcMode::On);
        shared
            .borrow()
            .set_gc_threshold(GcThreshold::bytes(60 * MIB));
        let asked = |bytes| shared.borrow().room_for(bytes) == Room::AfterCollection;
        let times = |bytes| (0..5).take_while(|_| asked(bytes)).count();
        let external = shared.borrow().external_bytes_handle();
        external.charge(20 * MIB);
        assert!(!asked(20 * MIB), "no machine holds the driver");

        let mut driver = GcDriver::acquire(&shared).expect("the driver is free");
        assert_eq!(times(8 * MIB), 0, "there is room");
        assert_eq!(times(20 * MIB), HELD_OVER);
        assert_eq!(times(20 * MIB), HELD_OVER, "of the next call");
        let room = |bytes| shared.borrow().room_for(bytes);
        assert_eq!(room(32 * MIB), Room::None, "no collection makes that much");
        assert_eq!(shared.borrow().asked_at_call(), AtCall::Idle);
        assert!(asked(20 * MIB));
        assert_eq!(shared.borrow().asked_at_call(), AtCall::Room);
        shared.borrow().call_given_up();
        assert_eq!(times(20 * MIB), HELD_OVER, "after an interrupt");
        let nested = NoGcScope::enter(&shared);
        assert!(!asked(20 * MIB), "nothing collects beneath a context");
        drop(nested);

        // The collection asked for is one like any other, but not posted
        // where it cannot run.
        let mut at_call = |roots: bool| {
            GcController::collect_at_call(&gc, &mut driver, AtCall::Room, |collect| {
                if roots {
                    collect(&[]);
                }
            })
        };
        assert!(!at_call(false));
        assert_eq!(shared.borrow().gc_deferred_collections(), 0);
        assert!(at_call(true));
        GcController::finish_collection(&gc, &shared, Duration::ZERO);
        assert_eq!(shared.borrow().gc_collections(), 1);
        external.release(20 * MIB);

        // Blocks that hold nothing make the room themselves.
        shared
            .borrow()
            .set_gc_threshold(GcThreshold::bytes(60 * MIB));
        pairs_until_posted(&shared.borrow());
        for _ in 0..3 {
            collect(&shared, &gc);
        }
        assert!(shared.borrow().committed_bytes() > 24 * MIB);
        assert_eq!(times(20 * MIB), 0);
        assert!(shared.borrow().committed_bytes() < 2 * MIB);

        // The zeal modes try every call, and what never collects unasked
        // tries none.
        for (mode, bytes, asks) in [
            (GcMode::ZealMajor, MIB, 1),
            (GcMode::Off, 20 * MIB, 0),
            (GcMode::Null, 20 * MIB, 0),
        ] {
            let threshold = GcController::new(mode).current_threshold();
            shared.borrow().set_gc_threshold(threshold);
            external.charge(20 * MIB);
            assert_eq!(times(bytes), asks, "{mode}");
            external.release(20 * MIB);
        }
    }

    /// Every charge of what is held outside the heap posts a collection
    /// where it brings the heap within the reserve of its limit, and a
    /// release makes room.
    #[test]
    fn what_is_held_outside_posts_a_collection_near_the_limit() {
        type Charge = fn(&Heap, usize);
        let charges: [(&str, Charge); 3] = [
            ("external bytes", |heap, bytes| {
                heap.charge_external_bytes(bytes)
            }),
            ("a captured frame", Heap::note_frames),
            ("a frame's growth", |heap, bytes| {
                heap.external_bytes_handle().charge_frame_growth(bytes);
            }),
        ];
        for (name, charge) in charges {
            let (shared, _) = limited(32, GcMode::On);
            let heap = shared.borrow();
            heap.set_gc_threshold(GcThreshold::bytes(60 * MIB));
            // The first block, at which the heap looks what it holds.
            heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
            let room = 30 * MIB - heap.held_bytes();
            heap.charge_external_bytes(MIB);
            heap.release_external_bytes(MIB);
            charge(&heap, room);
            assert!(!heap.mutator().gc_posted(), "{name}");
            charge(&heap, 1);
            assert!(heap.mutator().gc_posted(), "{name}");
        }
    }

    /// A heap whose live objects come within a 64th of the limit of the
    /// reserve is full, and its next collection is posted halfway from what
    /// it holds to the limit. It is not once they have gone.
    #[test]
    fn a_heap_with_no_room_above_what_is_live_is_full() {
        let (shared, gc) = limited(32, GcMode::On);
        let external = shared.borrow().external_bytes_handle();
        for (kept, full) in [(29 * MIB, false), (MIB, true), (0, true)] {
            external.charge(kept);
            collect(&shared, &gc);
            let heap = shared.borrow();
            assert_eq!(heap.exhausted(), full.then_some(32 * MIB), "{kept}");
            let posted_at = heap.account.shared.limit.get().posted_at;
            let halfway = (heap.held_bytes() + 32 * MIB) / 2;
            assert_eq!(posted_at, if full { halfway } else { 30 * MIB });
        }
        // What a handler may allocate, by the trigger too.
        let trigger = shared.borrow().gc_threshold().bytes * HELD_OVER;
        assert!((900 << 10..=MIB).contains(&trigger), "{trigger}");
        // As the reserve fills, there is still some: a collection for each
        // object that a handler makes would get nowhere.
        external.charge(2 * MIB - (100 << 10));
        collect(&shared, &gc);
        let trigger = shared.borrow().gc_threshold().bytes;
        assert_eq!(trigger, LEAST_FOR_HANDLER);
        let posted_at = shared.borrow().account.shared.limit.get().posted_at;
        assert_eq!(posted_at - shared.borrow().held_bytes(), LEAST_FOR_HANDLER);
        external.release(20 * MIB);
        collect(&shared, &gc);
        assert_eq!(shared.borrow().exhausted(), None);
        let posted_at = shared.borrow().account.shared.limit.get().posted_at;
        assert_eq!(posted_at, 30 * MIB);
        external.release(12 * MIB - (100 << 10));
    }

    /// A heap that has filled most of its reserve with blocks that a
    /// collection empties is not full. It has its reserve back, and keeps the
    /// others: a program that lives near its limit would only take their
    /// memory again.
    #[test]
    fn a_heap_of_empty_blocks_is_not_full() {
        let (shared, gc) = limited(32, GcMode::On);
        let external = shared.borrow().external_bytes_handle();
        external.charge(20 * MIB);
        for held in [
            31 * MIB + MIB / 4,
            31 * MIB + MIB / 2,
            31 * MIB + 3 * MIB / 4,
        ] {
            let heap = shared.borrow();
            heap.set_gc_threshold(GcThreshold::NEVER);
            while heap.held_bytes() < held {
                heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
            }
            drop(heap);
            collect(&shared, &gc);
            assert_eq!(shared.borrow().exhausted(), None, "{held}");
        }
        let held = shared.borrow().held_bytes();
        assert!((30 * MIB - 2 * BLOCK..=30 * MIB).contains(&held), "{held}");
        let posted_at = shared.borrow().account.shared.limit.get().posted_at;
        assert_eq!(posted_at, 30 * MIB);
        external.release(20 * MIB);
    }

    /// A vector that a full block has one hole for.
    fn vector(shared: &SharedHeap) -> TaggedValue {
        let heap = shared.borrow();
        heap.set_gc_threshold(GcThreshold::NEVER);
        heap.alloc_vector_fill(100, TaggedValue::NULL)
    }

    /// 14 MiB of blocks with every other vector in them dead, collected:
    /// the handles that keep the rest.
    fn scattered(shared: &SharedHeap, gc: &RefCell<GcController>) -> Vec<Owned> {
        let mut kept = Vec::new();
        while shared.borrow().held_bytes() < 14 * MIB {
            vector(shared);
            let every_other = vector(shared);
            kept.push(shared.borrow().hold(every_other));
        }
        for _ in 0..3 {
            collect(shared, gc);
        }
        kept
    }

    /// A heap whose every block holds something live, and which has filled
    /// most of its reserve, is full once it takes other blocks (#1345), and
    /// not while it makes do with the room in those it has.
    #[test]
    fn a_scattered_heap_is_full_when_it_takes_blocks() {
        let (shared, gc) = limited(32, GcMode::On);
        let external = shared.borrow().external_bytes_handle();
        let mut kept = scattered(&shared, &gc);
        let outside = 31 * MIB + MIB / 4 - shared.borrow().held_bytes();
        external.charge(outside);
        collect(&shared, &gc);
        for _ in 0..3 {
            collect(&shared, &gc);
            assert_eq!(shared.borrow().exhausted(), None);
        }
        assert!(shared.borrow().live_bytes() < 26 * MIB);
        let mut full = None;
        for _ in 0..HELD_OVER {
            let blocks = shared.borrow().blocks_held();
            while shared.borrow().blocks_held() == blocks {
                let more = vector(&shared);
                kept.push(shared.borrow().hold(more));
            }
            assert_eq!(shared.borrow().exhausted(), None);
            collect(&shared, &gc);
            full = shared.borrow().exhausted();
            // One that finds it has taken none in between changes nothing.
            collect(&shared, &gc);
        }
        assert_eq!(full, Some(32 * MIB));
        assert_eq!(shared.borrow().exhausted(), None);
        external.release(outside);
    }

    /// So is one that holds more outside with every collection and takes no
    /// block, as a program that keeps compiling does (#1354): told of it
    /// while it has room left, and not stopped at its limit untold.
    #[test]
    fn a_crowded_heap_is_full_when_it_holds_more_outside() {
        let (shared, gc) = limited(32, GcMode::On);
        let external = shared.borrow().external_bytes_handle();
        let kept = scattered(&shared, &gc);
        external.charge(31 * MIB - shared.borrow().held_bytes());
        while shared.borrow().exhausted().is_none() {
            let blocks = shared.borrow().blocks_held();
            external.charge(64 << 10);
            collect(&shared, &gc);
            assert_eq!(shared.borrow().blocks_held(), blocks);
            assert!(shared.borrow().held_bytes() < 32 * MIB);
        }
        assert!(shared.borrow().live_bytes() < 26 * MIB);
        // Not again while it holds no more.
        collect(&shared, &gc);
        assert_eq!(shared.borrow().exhausted(), None);
        drop(kept);
        let held = shared.borrow().external_bytes();
        external.release(held);
    }

    /// Less than a block's worth more outside is no sign that a crowded heap
    /// fills up, as an open file's buffer is not, however often it comes and
    /// goes (#1354). Growth as slow as that adds up, though.
    #[test]
    fn a_crowded_heap_is_not_full_for_a_little_held_outside() {
        let (shared, gc) = limited(32, GcMode::On);
        let external = shared.borrow().external_bytes_handle();
        let kept = scattered(&shared, &gc);
        external.charge(31 * MIB + 2 * BLOCK - shared.borrow().held_bytes());
        // This counts as growth, being more than there was.
        collect(&shared, &gc);
        assert_eq!(shared.borrow().account.shared.limit.get().crowded, 1);
        assert_eq!(shared.borrow().exhausted().is_some(), HELD_OVER == 1);
        const LITTLE: usize = 8 << 10;
        for _ in 0..3 * HELD_OVER {
            external.charge(LITTLE);
            collect(&shared, &gc);
            assert_eq!(shared.borrow().exhausted(), None);
            external.release(LITTLE);
            collect(&shared, &gc);
            assert_eq!(shared.borrow().exhausted(), None);
        }
        let mut charged = 0;
        while shared.borrow().exhausted().is_none() {
            assert!(charged <= HELD_OVER * BLOCK, "slow growth is seen");
            external.charge(LITTLE);
            charged += LITTLE;
            collect(&shared, &gc);
        }
        assert!(charged >= BLOCK);
        drop(kept);
        let held = shared.borrow().external_bytes();
        external.release(held);
    }

    /// What is charged outside the heap with no room asked for may take it
    /// past its limit. The collection that finds it so does not stop the
    /// process: the heap is full, and its handler has a few blocks still.
    #[test]
    fn a_heap_charged_past_its_limit_is_full() {
        let (shared, gc) = limited(32, GcMode::On);
        let external = shared.borrow().external_bytes_handle();
        // The first block a heap takes has it look at what it may be charged.
        shared
            .borrow()
            .alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        assert!(!shared.borrow().collection_overdue());
        external.charge(40 * MIB);
        assert!(shared.borrow().mutator().gc_posted());
        // The next return runs it, where another may wait 64 MiB more.
        assert!(shared.borrow().collection_overdue());
        collect(&shared, &gc);
        assert!(!shared.borrow().collection_overdue());
        assert_eq!(shared.borrow().exhausted(), Some(32 * MIB));
        let blocks = shared.borrow().blocks_held().unwrap();
        while shared.borrow().blocks_held().unwrap() < blocks + 6 {
            shared
                .borrow()
                .alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        }
        // It has that room once: one that is told again has no more.
        let stops_at = || shared.borrow().account.shared.limit.get().stops_at;
        let before = stops_at();
        assert!(before > 40 * MIB);
        external.charge(16 << 10);
        collect(&shared, &gc);
        assert_eq!(shared.borrow().exhausted(), Some(32 * MIB));
        assert_eq!(stops_at(), before);
        external.release(40 * MIB + (16 << 10));
        collect(&shared, &gc);
        assert_eq!(shared.borrow().exhausted(), None);
        assert_eq!(stops_at(), 32 * MIB);
    }

    /// One that goes on to hold more outside than that room is stopped by the
    /// collection that finds it so, though it takes no block: in a process of
    /// its own, this test's again.
    #[test]
    fn a_heap_charged_past_its_limit_again_and_again_stops() {
        use std::os::unix::process::ExitStatusExt;
        const CHILD: &str = "PATINA_TEST_CHARGED_AGAIN";
        if std::env::var_os(CHILD).is_some() {
            let (shared, gc) = limited(32, GcMode::On);
            let external = shared.borrow().external_bytes_handle();
            for _ in 0..3 {
                external.charge(40 * MIB);
                collect(&shared, &gc);
                eprintln!("told");
            }
            return;
        }
        let name = "heap::limit::tests::a_heap_charged_past_its_limit_again_and_again_stops";
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", name, "--nocapture"])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert_eq!(output.status.signal(), Some(libc::SIGABRT), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(stderr.matches("told").count(), 1, "{stderr}");
        assert!(stderr.contains("the heap is full: it needs 83"), "{stderr}");
    }

    /// What is held outside the heap can bring the two to the limit while
    /// the heap keeps blocks that a collection emptied: the collection it
    /// posts gives them back, though what brought it was dead by then. A
    /// heap past where one is posted has the reserve still.
    #[test]
    fn external_bytes_near_the_limit_take_the_free_blocks() {
        let (shared, gc) = limited(32, GcMode::On);
        shared
            .borrow()
            .set_gc_threshold(GcThreshold::bytes(60 * MIB));
        pairs_until_posted(&shared.borrow());
        // A check build frees what it freed two collections later.
        for _ in 0..3 {
            collect(&shared, &gc);
        }
        let external = shared.borrow().external_bytes_handle();
        let committed = shared.borrow().committed_bytes();
        assert!(committed > 24 * MIB, "blocks kept: {committed}");
        shared
            .borrow()
            .set_gc_threshold(GcThreshold::bytes(60 * MIB));
        let mut charged = 0;
        while !shared.borrow().mutator().gc_posted() {
            external.charge(64 << 10);
            charged += 64 << 10;
            assert!(shared.borrow().held_bytes() <= 32 * MIB + (64 << 10));
        }
        assert!(charged < 8 * MIB, "{charged}");
        external.release(charged);
        collect(&shared, &gc);
        let committed = shared.borrow().committed_bytes();
        assert!(committed < 2 * MIB, "{committed}");
    }
}
