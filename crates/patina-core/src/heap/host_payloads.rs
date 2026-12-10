//! The `HostPayloadTable`: what a heap object holds in Rust that the heap
//! cannot lay out in its arenas, kept out of the object's slot (#987, GC
//! stage 4f.2; `PRD/GC_PRD.md` §9.5, §9.9 and §14, in the interim form the
//! plan's D2 chose).
//!
//! An object of such a kind holds a [`HostId`], and the table holds the
//! payload: a tree-walker capture's `Rc<CpsContinuation>`
//! (`HeapObjectData::Continuation`, 4f.3, #988), and a tree-walker
//! closure's shape and frame, two `Rc`s (`HeapObjectData::Closure`, 4f.5,
//! #990), and an environment specifier's environment, a namespace's or a
//! host's frame's `Rc` (`HeapObjectData::EnvironmentSpecifier`, 4f.7,
//! #992), and a macro's compiled body and the relinks it carries, behind
//! one `Rc` (`HeapObjectData::Macro`, 4g.8, #1026). Before the table the object held the `Rc` itself, and the sweep
//! that freed the object dropped it under the heap's mutable borrow, with
//! whatever the last `Rc` held: a `ContEnv` chain as deep as a recursion,
//! namespaces, placeholder stores. Now no payload of any kind drops in the
//! sweep: each drops in the drain.
//!
//! - **The representation** is a typed slab: one `Vec` of slots behind a
//!   [`HeapTable`], each payload an internal enum, inline, keyed by a `u32`
//!   index, with a generation in a check build, so that a stale id panics
//!   where it is used. Registering a payload allocates nothing but the
//!   slab's growth. The slab's capacity is charged as external bytes and
//!   given back as it shrinks. It keeps the room the last collection's
//!   interval reached (#990): a tree-walker program makes a closure at every
//!   `let`, and a slab cut to its survivors after each drain regrew through
//!   every doubling in the next interval, each growth counted as bytes
//!   allocated that no collection reclaims (the rule the syntax tables keep,
//!   `docs/GC_DESIGN.md` §6). A burst's room is given back at the
//!   collection after it, once an interval has needed less, so a slab a
//!   burst left large is charged, and held for one interval, not for good.
//!   A registration takes the lowest free slot, so survivors stay at the
//!   bottom and a burst's top is truncated, and a collection whose interval
//!   registered nothing keeps at most twice the slab's span, its slots up
//!   to the highest one held (#1015): so after a program's two `(gc)`s the
//!   charge follows that span, where it read anywhere from one to four times
//!   it by the intervals before, which moved the steady-state lane's
//!   readings. No entry moves, so a survivor registered while no lower slot
//!   was free still sets the span, and the span still depends on the order
//!   payloads were registered in, less than before. A macro entry charges
//!   its body's bytes as external bytes too, measured once when the payload
//!   is made ([`MacroPayload::new`], `CompiledMacro::heap_bytes`), from its
//!   registration until classification queues it (#1026; Q4 (a), the
//!   owner's ruling of 2026-12-04); they are not the slab's capacity, and
//!   `(gc-stats)`'s `host-payload-bytes` leaves them out.
//! - **Tracing**: each entry records its owner, the word its object was
//!   allocated as (5a.0.7b, #1053),
//!   never traced, as the `PortTable` and the `CodeStore` record theirs. The
//!   owner's trace arm (`GcVisitor::trace_object_children`) reports the id
//!   (`SlotVisitor::host`), and `GcVisitor::trace_host`, one arm per kind,
//!   clones the payload's `Rc`s out (a capture's one, a closure's two, a
//!   specifier's one, a macro's one) under one short access
//!   ([`HostPayloadTable::clone_out`]) and traces them with the table
//!   closed, so a payload is traced inside the mark phase's one fixpoint
//!   (§9.5) whatever reaches its owner, an ephemeron's datum included. A
//!   check build holds the entry's owner to the object traced
//!   (`HostPayloadTable::check_owner`).
//! - **Classification** (`Heap::queue_dead_finals`) reads the table's own
//!   list: every entry whose owner is unmarked is queued, here and as
//!   `FinalKind::HostPayload` in the `FinalRegistry`, so the one drain takes
//!   ports and payloads out in `(id, kind)` order. Nothing is moved or
//!   dropped there. A namespace whose every `Rc` the queued entries hold
//!   gives its `NamespaceCharge` up there (ruling 6 (iv) on #782, #992;
//!   [`HostPayloadTable::last_holder_namespaces`]), so that the sweep's
//!   figures leave it out; its `Rc`s still drop in the drain. A queued
//!   macro entry gives its body's external bytes back there, after the
//!   access, for the same reason (#1026). A check build asserts, in the object arena's sweep, that
//!   every dead owner's entry was queued ([`HostPayloadTable::assert_queued`]).
//! - **The drain** takes the queued payloads out ([`HostPayloadTable::take_queued`])
//!   and drops them after the access, with no heap borrow and no heap
//!   table's access open, under `finalizing`'s F4 checks: a payload's drop
//!   reaches `drop_deep`, a namespace's charge, the placeholder list's own
//!   table.
//! - **Teardown** queues every entry under the heap's borrow and drains them
//!   once it is released, as the registry's ports.
//!
//! One access at a time, never one inside another, and never one open while
//! marking traces, a payload drops, or anything is called. Every access but
//! two marks the table borrowed, and so refuses one opened inside it: the
//! closure read ([`HostPayloadTable::closure`]), on every tree-walker call,
//! and marking's read of any kind ([`HostPayloadTable::clone_out`]) are
//! unguarded (`HeapTable::with_unguarded`, as the port table's read is,
//! #818), and each one's closure clones `Rc`s out and does nothing else,
//! which its `SAFETY` comment holds it to. The table is on
//! the `HandleTable`, by `Rc`, beside the `FinalRegistry` and the
//! `PortTable`, and teardown's new handle table takes it over.

use std::rc::Rc;

use super::ExternalBytes;
use super::table::HeapTable;
use crate::Trace;
use crate::binding_record::CarriedRelink;
use crate::compiled_macro::CompiledMacro;
use crate::continuation::CpsContinuation;
use crate::cps_expr::LambdaShape;
use crate::environment::Environment;
#[cfg(any(test, debug_assertions, feature = "gc-check"))]
use crate::tagged_value::HeapIndex;
use crate::tagged_value::TaggedValue;
use patina_gc::Generation;

/// The key of a host payload, defined in `patina-gc` since 5a.2 (#1053)
/// with the [`Generation`] it carries in a check build, and re-exported at
/// this path. Only core makes and reads one: its constructor and readers
/// are hidden, and every function that takes or answers one is core's own.
pub use patina_gc::HostId;

/// What a host payload is: a closed enum, one arm a kind. Every kind since
/// #992; 5a's trait replaces the enum (§14). Every match names its arms.
pub(crate) enum HostPayload {
    /// A tree-walker capture (`HeapObjectData::Continuation`).
    Continuation(Rc<CpsContinuation>),
    /// A tree-walker closure (`HeapObjectData::Closure`, #990): its lambda's
    /// shape, shared by every closure of that lambda (#989), and the frame
    /// it captured.
    Closure {
        shape: Rc<LambdaShape>,
        env: Rc<Environment>,
    },
    /// An environment specifier's environment
    /// (`HeapObjectData::EnvironmentSpecifier`, #992): a namespace,
    /// parentless or a host's, or, built by a host through
    /// `Cx::alloc_environment_specifier`, a raw frame (#835), which the VM
    /// refuses where it is used. Only a namespace carries a
    /// `NamespaceCharge`, which classification may give up
    /// ([`HostPayloadTable::last_holder_namespaces`]); a frame has nothing
    /// to give up.
    Environment(Rc<Environment>),
    /// A macro's body and the relinks it carries (`HeapObjectData::Macro`,
    /// 4g.8, #1026), behind one `Rc`, so that the arm is one word and the
    /// slot stays four (`a_slot_is_four_words_in_release`).
    Macro(Rc<MacroPayload>),
}

/// What a macro object holds in Rust (4g.8, #1026): its compiled rules, and
/// the relinked identifiers among its literals, each with the record a
/// generator's expansion relinked it to (#837). The literals and the
/// template scopes' set stay in the object (#718, #789). Made once, when
/// the object is, and never changed.
#[derive(Trace)]
pub(crate) struct MacroPayload {
    pub(crate) body: Rc<CompiledMacro>,
    pub(crate) relinks: Box<[CarriedRelink]>,
    /// What the payload charges as external bytes (#1026): its own `Rc`
    /// allocation and the body's ([`CompiledMacro::heap_bytes`]), charged
    /// when it registers and given back when classification queues it.
    #[trace(skip, reason = "a byte count")]
    pub(crate) bytes: usize,
}

impl MacroPayload {
    /// A payload of `body` and `relinks`, its charge measured.
    pub(crate) fn new(body: Rc<CompiledMacro>, relinks: Box<[CarriedRelink]>) -> Self {
        let bytes = crate::environment::RC_COUNTS + size_of::<MacroPayload>() + body.heap_bytes();
        MacroPayload {
            body,
            relinks,
            bytes,
        }
    }
}

/// Traced wherever it is reached, which is from its entry alone: each macro
/// object registers a payload of its own.
impl crate::heap::trace::TraceThroughRc for MacroPayload {}

/// What one slot of the slab is, for tests that read the slab's charge.
#[cfg(test)]
pub(crate) const SLOT_BYTES: usize = size_of::<Slot>();

/// One slot of the slab.
enum Slot {
    /// A payload, and its owner beside whether the last classification
    /// found the owner dead and queued it for the drain.
    Occupied {
        owner: Owner,
        payload: HostPayload,
        /// The registration's generation: nothing in a release build.
        generation: Generation,
    },
    /// On the free list.
    Vacant,
}

/// An entry's owner, the word its object was allocated as, and whether
/// classification has queued the entry, in one word
/// (`TaggedValue::with_flag`): a word and a flag apart would make the slot
/// five words in a release build, which the slab charges for every closure
/// (5a.0.7b, #1053). The word is `DEAD_SLOT` between an entry's
/// registration and its allocator's [`HostPayloadTable::set_owner`].
#[derive(Clone, Copy)]
struct Owner(u64);

impl Owner {
    /// The owner of an entry whose object is not allocated yet.
    fn pending() -> Self {
        Self::new(TaggedValue::DEAD_SLOT)
    }

    fn new(word: TaggedValue) -> Self {
        Self(word.with_flag(false))
    }

    /// The owner's word.
    fn word(self) -> TaggedValue {
        // SAFETY: an `Owner`'s bits are only ever `with_flag`'s (`new`,
        // `queue`), of `DEAD_SLOT` or of the word `set_owner` recorded, which
        // `queue_dead` reads only while its object is in the heap.
        unsafe { TaggedValue::split_flag(self.0) }.0
    }

    fn queued(self) -> bool {
        // SAFETY: as `word`'s; only the flag is read.
        unsafe { TaggedValue::split_flag(self.0) }.1
    }

    fn queue(&mut self) {
        *self = Self(self.word().with_flag(true));
    }
}

/// The table's state, behind its one `HeapTable`.
struct Slab {
    entries: Vec<Slot>,
    /// The vacant slots below `entries.len()`, reused before the slab grows,
    /// kept in descending order so that `pop` answers the lowest (#1015):
    /// live entries stay packed at the slab's bottom, and the slots a
    /// burst left at its top fall vacant and are truncated away by the next
    /// shrink, rather than a survivor in the burst's room keeping the slab
    /// as long as the burst made it. Only the drain frees slots, and it
    /// sorts the list once after freeing them.
    free: Vec<u32>,
    /// The entries the classifications since the last drain queued.
    queued: Vec<HostId>,
    /// How many of `queued` are environment specifiers' entries: so that
    /// classification's namespace walk ([`HostPayloadTable::last_holder_namespaces`])
    /// is free when no specifier died, as in every collection of a program
    /// that makes none.
    environments_queued: u32,
    /// The external bytes charged for the slab ([`Slab::bytes`] when last
    /// measured).
    charged: usize,
    /// The external bytes the held macro entries' bodies charge, queued ones
    /// excepted (#1026): what classification has not yet given back.
    macro_bytes: usize,
    /// The most entries the slab has spanned since the last drain settled
    /// it ([`Slab::shrink`]): the room this interval needed, which the next
    /// shrink keeps.
    peak: usize,
    /// Whether anything registered since the last shrink. An interval that
    /// registered nothing, as between a program's two `(gc)`s, gives the
    /// slab no reason to keep room for a churn, so its shrink keeps only
    /// twice the slab's span (#1015).
    registered: bool,
    /// The generation the next registration takes: one count for the whole
    /// table, so no two registrations share one, whatever slot each takes.
    next_generation: Generation,
}

impl Slab {
    /// What the slab charges: its slots, at capacity. The free list and the
    /// queue are bounded by it and not charged.
    fn bytes(&self) -> usize {
        self.entries.capacity() * size_of::<Slot>()
    }

    /// The change to the charge since the last measure: what to charge, or
    /// what to give back, once the access has ended.
    fn recharge(&mut self) -> Recharge {
        let bytes = self.bytes();
        let change = if bytes > self.charged {
            Recharge::Charge(bytes - self.charged)
        } else if bytes < self.charged {
            Recharge::Release(self.charged - bytes)
        } else {
            Recharge::None
        };
        self.charged = bytes;
        change
    }

    /// The occupied slot `id` names, or a panic: a stale id, or one from
    /// another table.
    #[track_caller]
    fn slot(&self, id: HostId) -> &HostPayload {
        match self.entries.get(id.index() as usize) {
            Some(Slot::Occupied {
                payload,
                generation,
                ..
            }) => {
                // No code in a release build, where a generation is empty.
                if *generation != id.generation() {
                    stale_id(id);
                }
                payload
            }
            Some(Slot::Vacant) | None => stale_id(id),
        }
    }

    /// Let go of the free slots at the slab's end, and of the capacity a
    /// burst left, once per collection: the slab keeps room for the larger
    /// of what it holds and what the interval just ended spanned (`peak`),
    /// and below a quarter of that it shrinks to twice it; with neither, as
    /// after an interval that registered nothing and kept nothing, or at
    /// teardown, to nothing. So a churn of payloads that die each interval
    /// finds its room again, and a burst's is given back one interval later.
    /// After an interval that registered nothing it shrinks below half, not
    /// a quarter, so a collection that follows another with no registration
    /// between leaves the slab at most twice its span, whatever room the
    /// intervals before kept (#1015).
    fn shrink(&mut self) {
        let mut len = self.entries.len();
        while len > 0 && matches!(self.entries[len - 1], Slot::Vacant) {
            len -= 1;
        }
        if len < self.entries.len() {
            self.entries.truncate(len);
            self.free.retain(|&index| (index as usize) < len);
        }
        let need = len.max(self.peak);
        self.peak = len;
        let slack = if std::mem::take(&mut self.registered) {
            4
        } else {
            2
        };
        if need == 0 || self.entries.capacity() > slack * need.max(FLOOR) {
            self.entries.shrink_to(2 * need);
            self.free.shrink_to(2 * self.free.len());
        }
    }
}

/// The entry count below which the shrink trigger stops falling: the slab
/// shrinks, to twice the room it needs ([`Slab::shrink`]), once its capacity
/// passes four times the larger of that and this. So a slab that needs one
/// slot keeps up to 64, and shrinks to 2 past them.
const FLOOR: usize = 16;

/// A change to the slab's charge, made after the access.
#[must_use]
enum Recharge {
    None,
    Charge(usize),
    Release(usize),
}

/// One heap's host payloads. See the [module docs](self).
pub(crate) struct HostPayloadTable {
    slab: HeapTable<Slab>,
    /// The heap's external bytes, which the slab's capacity is charged to.
    account: ExternalBytes,
}

impl HostPayloadTable {
    pub(crate) fn new(account: ExternalBytes) -> Rc<Self> {
        Rc::new(Self {
            slab: HeapTable::new(Slab {
                entries: Vec::new(),
                free: Vec::new(),
                queued: Vec::new(),
                environments_queued: 0,
                charged: 0,
                macro_bytes: 0,
                peak: 0,
                registered: false,
                next_generation: Generation::default(),
            }),
            account,
        })
    }

    /// Make the charge `change` asks for, with no access open.
    fn apply(&self, change: Recharge) {
        match change {
            Recharge::None => {}
            Recharge::Charge(bytes) => self.account.charge(bytes),
            Recharge::Release(bytes) => self.account.release(bytes),
        }
    }

    /// An entry for `payload`, owned by the object about to be allocated
    /// holding the id answered, whose word its allocator records next
    /// ([`Self::set_owner`]). Only an allocator calls it.
    pub(crate) fn register(&self, payload: HostPayload) -> HostId {
        // A macro's body is charged as external bytes while its entry is
        // held (#1026), and given back when classification queues it.
        let body_bytes = match &payload {
            HostPayload::Macro(m) => m.bytes,
            HostPayload::Continuation(_)
            | HostPayload::Closure { shape: _, env: _ }
            | HostPayload::Environment(_) => 0,
        };
        let (id, change) = self.slab.with_mut(|slab| {
            let generation = slab.next_generation.advance();
            let slot = Slot::Occupied {
                owner: Owner::pending(),
                payload,
                generation,
            };
            slab.registered = true;
            let index = match slab.free.pop() {
                Some(index) => {
                    slab.entries[index as usize] = slot;
                    index
                }
                None => {
                    let index =
                        u32::try_from(slab.entries.len()).expect("more than 2^32 host payloads");
                    slab.entries.push(slot);
                    slab.peak = slab.peak.max(slab.entries.len());
                    index
                }
            };
            let id = HostId::from_parts(index, generation);
            slab.macro_bytes += body_bytes;
            (id, slab.recharge())
        });
        self.apply(change);
        if body_bytes > 0 {
            self.account.charge(body_bytes);
        }
        id
    }

    /// Record `owner`, the word the object naming `id` was allocated as:
    /// what classification asks the marks about, by word. Its allocator
    /// calls it once, before anything can collect.
    pub(crate) fn set_owner(&self, id: HostId, owner: TaggedValue) {
        self.slab
            .with_mut(|slab| match slab.entries.get_mut(id.index() as usize) {
                Some(Slot::Occupied {
                    owner: recorded,
                    payload: _,
                    generation,
                }) => {
                    if *generation != id.generation() {
                        stale_id(id);
                    }
                    // Once, and before any classification: a second call
                    // would take the entry's queued flag with the old word.
                    #[cfg(any(debug_assertions, feature = "gc-check"))]
                    assert!(
                        recorded.word() == TaggedValue::DEAD_SLOT && !recorded.queued(),
                        "host payload {id:?} told its owner twice (#1053)"
                    );
                    *recorded = Owner::new(owner);
                }
                Some(Slot::Vacant) | None => stale_id(id),
            });
    }

    /// [`Self::register`] and [`Self::set_owner`] at once, for a test of
    /// the table alone: an entry owned by the object slot `slot`.
    #[cfg(test)]
    pub(crate) fn register_at(&self, slot: HeapIndex, payload: HostPayload) -> HostId {
        let id = self.register(payload);
        self.set_owner(id, TaggedValue::test_word(TaggedValue::object, slot));
        id
    }

    /// [`Self::queue_dead`] with `live` asked the owner's slot index, for
    /// a test of the table alone, whose owners are slots no heap holds.
    #[cfg(test)]
    pub(crate) fn queue_dead_slots(
        &self,
        mut live: impl FnMut(HeapIndex, HostId) -> bool,
    ) -> Vec<u32> {
        self.queue_dead(|owner, id| live(owner.heap_index(), id))
    }

    /// The capture `id` names, its `Rc` cloned out under one short access.
    #[track_caller]
    pub(crate) fn continuation(&self, id: HostId) -> Rc<CpsContinuation> {
        self.slab.with(|slab| match slab.slot(id) {
            HostPayload::Continuation(k) => Rc::clone(k),
            HostPayload::Closure { shape: _, env: _ }
            | HostPayload::Environment(_)
            | HostPayload::Macro(_) => wrong_kind(id),
        })
    }

    /// The closure `id` names: its shape's and its frame's `Rc`s, cloned out
    /// under one short access, for a call to bind with the table closed
    /// (#990, plan D6).
    #[inline(always)]
    #[track_caller]
    pub(crate) fn closure(&self, id: HostId) -> (Rc<LambdaShape>, Rc<Environment>) {
        // SAFETY: the closure clones two `Rc`s out of the table, or panics on
        // a stale id or a wrong kind: none of it can reach the table.
        unsafe {
            self.slab.with_unguarded(|slab| match slab.slot(id) {
                HostPayload::Closure { shape, env } => (Rc::clone(shape), Rc::clone(env)),
                HostPayload::Continuation(_)
                | HostPayload::Environment(_)
                | HostPayload::Macro(_) => wrong_kind(id),
            })
        }
    }

    /// The environment specifier `id` names: its environment's `Rc`, cloned
    /// out under one short access (#992). Not hot: an `eval`, an
    /// `environment`. Marking reads every kind through [`Self::clone_out`].
    #[track_caller]
    pub(crate) fn environment(&self, id: HostId) -> Rc<Environment> {
        self.slab.with(|slab| match slab.slot(id) {
            HostPayload::Environment(env) => Rc::clone(env),
            HostPayload::Continuation(_)
            | HostPayload::Closure { shape: _, env: _ }
            | HostPayload::Macro(_) => wrong_kind(id),
        })
    }

    /// The macro `id` names: its payload's `Rc`, cloned out under one short
    /// access (#1026), for an expansion to read. Marking reads every kind
    /// through [`Self::clone_out`].
    #[track_caller]
    pub(crate) fn macro_payload(&self, id: HostId) -> Rc<MacroPayload> {
        self.slab.with(|slab| match slab.slot(id) {
            HostPayload::Macro(m) => Rc::clone(m),
            HostPayload::Continuation(_)
            | HostPayload::Closure { shape: _, env: _ }
            | HostPayload::Environment(_) => wrong_kind(id),
        })
    }

    /// The payload `id` names, its `Rc`s cloned out under one short access,
    /// whatever its kind: for marking (`GcVisitor::trace_host`), which
    /// matches every kind. Unguarded, as the closure read is, since marking
    /// reaches every closure: marking a closure costs what it did when its
    /// arm read [`Self::closure`] (#990). A wrong kind is not refused here,
    /// as the typed reads refuse one: a check build holds the entry's owner
    /// to the object traced instead (`check_owner`).
    #[inline(always)]
    #[track_caller]
    pub(crate) fn clone_out(&self, id: HostId) -> HostPayload {
        // SAFETY: the closure clones the slot's `Rc`s out of the table, or
        // panics on a stale id: none of it can reach the table.
        unsafe {
            self.slab.with_unguarded(|slab| match slab.slot(id) {
                HostPayload::Continuation(k) => HostPayload::Continuation(Rc::clone(k)),
                HostPayload::Closure { shape, env } => HostPayload::Closure {
                    shape: Rc::clone(shape),
                    env: Rc::clone(env),
                },
                HostPayload::Environment(env) => HostPayload::Environment(Rc::clone(env)),
                HostPayload::Macro(m) => HostPayload::Macro(Rc::clone(m)),
            })
        }
    }

    /// A check build's comparison of `owner`, the object marking traces,
    /// with the word `id`'s entry records as its owner
    /// ([`Self::set_owner`]): marking reads a payload through
    /// [`Self::clone_out`], which takes any kind, so an object whose id named
    /// another object's entry, of its kind or another, would be traced as
    /// that entry's payload silently. Its owner is what refuses it.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[track_caller]
    pub(crate) fn check_owner(&self, id: HostId, owner: TaggedValue) {
        let recorded = self
            .slab
            .with(|slab| match slab.entries.get(id.index() as usize) {
                Some(Slot::Occupied {
                    owner: recorded,
                    payload: _,
                    generation,
                }) if *generation == id.generation() => recorded.word(),
                Some(Slot::Occupied { .. } | Slot::Vacant) | None => stale_id(id),
            });
        if recorded != owner {
            traced_through_another(id, owner, recorded);
        }
    }

    /// Classification's part of ruling 6 (iv) on #782 (#992): the
    /// namespaces whose every `Rc` the queued entries hold, cloned out for
    /// the caller to give their charges up once the access has ended.
    ///
    /// A namespace is counted per pointer, since one can be named by any
    /// number of specifiers and by closures over it; counted are the `Rc`s
    /// an entry holds itself, the queued specifiers' environments and the
    /// queued closures' frames. A dead capture's frame is reached through
    /// its `CpsContinuation`, and a dead macro's definition and foreign
    /// frames through its `CompiledMacro`, uncounted, so a namespace one
    /// also holds keeps its charge until its `Drop`, in the drain. Every queued entry is
    /// counted, not only this classification's: a heap collected with no
    /// drain can hold an earlier one's, and a second give-up does nothing.
    ///
    /// Sound because a queued entry's owner is unreachable and stays so: no
    /// marking traces a queued entry, whether or not another collection
    /// runs before the drain, and nothing reads one again. The only
    /// `Weak<Environment>`s, the handle table's tracked list, are upgraded
    /// only while marking. A new holder of a `Weak<Environment>` that
    /// upgrades outside marking would have to exclude its namespace here.
    /// Answers nothing, allocating nothing, when no specifier is queued: a
    /// namespace only queued closures hold keeps its charge until its drop,
    /// so that a collection with dead closures and no dead specifier, the
    /// tree-walker's common case, sorts nothing (`Heap::queue_dead_finals`
    /// lists the other namespaces this count does not see).
    pub(crate) fn last_holder_namespaces(&self) -> Vec<Rc<Environment>> {
        self.slab.with(|slab| {
            if slab.environments_queued == 0 {
                return Vec::new();
            }
            let payload = |id: &HostId| match slab.entries.get(id.index() as usize) {
                Some(Slot::Occupied { payload, .. }) => Some(payload),
                Some(Slot::Vacant) | None => None,
            };
            let mut held: Vec<&Rc<Environment>> = slab
                .queued
                .iter()
                .filter_map(|id| match payload(id) {
                    Some(HostPayload::Environment(env)) if env.is_namespace() => Some(env),
                    Some(
                        HostPayload::Environment(_)
                        | HostPayload::Continuation(_)
                        | HostPayload::Closure { shape: _, env: _ }
                        | HostPayload::Macro(_),
                    )
                    | None => None,
                })
                .collect();
            if held.is_empty() {
                return Vec::new();
            }
            held.sort_unstable_by_key(|env| Rc::as_ptr(env));
            let candidates: Vec<*const Environment> = {
                let mut pointers: Vec<_> = held.iter().map(|env| Rc::as_ptr(env)).collect();
                pointers.dedup();
                pointers
            };
            for id in &slab.queued {
                match payload(id) {
                    Some(HostPayload::Closure { shape: _, env })
                        if candidates.binary_search(&Rc::as_ptr(env)).is_ok() =>
                    {
                        held.push(env);
                    }
                    Some(
                        HostPayload::Closure { shape: _, env: _ }
                        | HostPayload::Continuation(_)
                        | HostPayload::Environment(_)
                        | HostPayload::Macro(_),
                    )
                    | None => {}
                }
            }
            held.sort_unstable_by_key(|env| Rc::as_ptr(env));
            held.chunk_by(|a, b| Rc::ptr_eq(a, b))
                .filter(|group| Rc::strong_count(group[0]) == group.len())
                .map(|group| Rc::clone(group[0]))
                .collect()
        })
    }

    /// Classification: queue every entry not yet queued whose owner `live`
    /// says is dead, asked the owner's word and the entry's id, and
    /// answer the indices queued, for the `FinalRegistry`'s queue. Under the
    /// heap's mutable borrow: it moves no payload and drops nothing. A
    /// queued specifier's environment forgets it as its cached mutable
    /// specifier (`Environment::forget_specifier`), before the sweep frees
    /// its slot.
    pub(crate) fn queue_dead(&self, mut live: impl FnMut(TaggedValue, HostId) -> bool) -> Vec<u32> {
        let (indices, released) = self.slab.with_mut(|slab| {
            let Slab {
                entries,
                queued,
                environments_queued,
                macro_bytes,
                ..
            } = slab;
            let start = queued.len();
            let mut released = 0;
            for (index, slot) in entries.iter_mut().enumerate() {
                let Slot::Occupied {
                    owner,
                    payload,
                    generation,
                } = slot
                else {
                    continue;
                };
                if owner.queued() {
                    continue;
                }
                let id = HostId::from_parts(index as u32, *generation);
                // An entry never told its owner would be asked about no
                // object, and so never queued.
                #[cfg(any(debug_assertions, feature = "gc-check"))]
                assert!(
                    owner.word().is_object(),
                    "host payload {id:?} reached a classification with no owner: its allocator \
                     registered it and never called `set_owner` (#1053)"
                );
                if !live(owner.word(), id) {
                    owner.queue();
                    queued.push(id);
                    match payload {
                        HostPayload::Environment(env) => {
                            *environments_queued += 1;
                            // A raw frame a host holds by its `Rc` outlives
                            // its cached mutable specifier: forget the dead
                            // word.
                            env.forget_specifier(owner.word());
                        }
                        // What a queued entry holds outside the arenas
                        // leaves the external bytes at classification,
                        // before the sweep settles L (#1026).
                        HostPayload::Macro(m) => released += m.bytes,
                        HostPayload::Continuation(_)
                        | HostPayload::Closure { shape: _, env: _ } => {}
                    }
                }
            }
            *macro_bytes -= released;
            (
                queued[start..].iter().map(|id| id.index()).collect(),
                released,
            )
        });
        if released > 0 {
            self.account.release(released);
        }
        indices
    }

    /// Teardown's classification: queue every entry not yet queued, and
    /// answer the indices queued. Nothing registers after it, so the drain
    /// that follows keeps no room and gives the whole charge back.
    pub(crate) fn queue_all(&self) -> Vec<u32> {
        self.slab.with_mut(|slab| slab.peak = 0);
        self.queue_dead(|_, _| false)
    }

    /// The drain's part: take every queued entry's payload out, in index
    /// order, free its slot and settle the slab ([`Slab::shrink`]), and
    /// answer the payloads for the caller to drop once the access has ended.
    /// What the slab gives back is released after the access; a release
    /// allocates nothing. A drain with no payload queued calls
    /// [`HostPayloadTable::settle`] instead, so the slab settles once a
    /// collection either way.
    pub(crate) fn take_queued(&self) -> Vec<(u32, HostPayload)> {
        let (payloads, change) = self.slab.with_mut(|slab| {
            let mut queued = std::mem::take(&mut slab.queued);
            slab.environments_queued = 0;
            queued.sort_unstable_by_key(|id| id.index());
            let mut payloads = Vec::with_capacity(queued.len());
            for id in queued {
                let index = id.index() as usize;
                match std::mem::replace(&mut slab.entries[index], Slot::Vacant) {
                    Slot::Occupied { owner, payload, .. } if owner.queued() => {
                        payloads.push((id.index(), payload));
                    }
                    Slot::Occupied { .. } | Slot::Vacant => not_queued_entry(id),
                }
                slab.free.push(id.index());
            }
            // Lowest slot first for the registrations to come (#1015).
            slab.free.sort_unstable_by(|a, b| b.cmp(a));
            slab.shrink();
            (payloads, slab.recharge())
        });
        self.apply(change);
        payloads
    }

    /// The drain's part when the collection queued no payload: settle the
    /// slab, giving back the room no interval needs any more.
    pub(crate) fn settle(&self) {
        let change = self.slab.with_mut(|slab| {
            slab.shrink();
            slab.recharge()
        });
        self.apply(change);
    }

    /// A check build's part of the sweep: each of `dead`, a dead owner's
    /// slot index and the id its object held, which the object arena's
    /// sweep found, was queued by this collection's classification, owned by
    /// that slot: so no payload's owner is freed with its entry left live,
    /// to be traced by nothing and dropped by nothing until teardown.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) fn assert_queued(&self, dead: &[(HeapIndex, HostId)]) {
        if dead.is_empty() {
            return;
        }
        self.slab.with(|slab| {
            for &(object, id) in dead {
                let held = match slab.entries.get(id.index() as usize) {
                    Some(Slot::Occupied {
                        owner,
                        payload: _,
                        generation,
                    }) => {
                        // By index: the sweep names the slot it freed, and
                        // has no word for it.
                        *generation == id.generation()
                            && owner.word().is_object()
                            && owner.word().heap_index() == object
                            && owner.queued()
                    }
                    Some(Slot::Vacant) | None => false,
                };
                if !held {
                    payload_not_queued(object, id);
                }
            }
        });
    }

    /// The external bytes the slab charges now.
    pub(crate) fn capacity_bytes(&self) -> usize {
        self.slab.with(|slab| slab.charged)
    }

    /// The external bytes the held macro bodies charge now (#1026), for
    /// tests.
    #[cfg(test)]
    pub(crate) fn macro_bytes(&self) -> usize {
        self.slab.with(|slab| slab.macro_bytes)
    }

    /// The entries held, queued ones included, and the queued ones, for
    /// tests.
    #[cfg(test)]
    pub(crate) fn counts(&self) -> (usize, usize) {
        self.slab
            .with(|slab| (slab.entries.len() - slab.free.len(), slab.queued.len()))
    }
}

#[cold]
#[inline(never)]
#[track_caller]
fn stale_id(id: HostId) -> ! {
    panic!(
        "host payload {id:?} read, but its entry is free or another's: an id kept past the \
         drain that took its payload (#987)"
    )
}

#[cold]
#[inline(never)]
#[track_caller]
fn wrong_kind(id: HostId) -> ! {
    panic!(
        "host payload {id:?} read as a kind it is not: a capture, a closure, a specifier's \
         environment or a macro read as another of the four (#990, #992, #1026)"
    )
}

#[cfg(any(debug_assertions, feature = "gc-check"))]
#[cold]
#[inline(never)]
#[track_caller]
fn traced_through_another(id: HostId, traced: TaggedValue, owner: TaggedValue) -> ! {
    panic!(
        "host payload {id:?} reported by {traced:?}, but its entry belongs to {owner:?}: an \
         object naming another's entry (#1053)"
    )
}

#[cold]
#[inline(never)]
fn not_queued_entry(id: HostId) -> ! {
    panic!("the drain met host payload {id:?} on the queue, but its entry is not queued (#987)")
}

#[cfg(any(debug_assertions, feature = "gc-check"))]
#[cold]
#[inline(never)]
fn payload_not_queued(object: HeapIndex, id: HostId) -> ! {
    panic!(
        "the sweep freed object slot {object}, whose host payload {id:?} the collection did \
         not queue: its entry is owned by another slot, or was never registered, and nothing \
         would trace or drop it (#987)"
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::cont_value::ContEnv;
    use crate::cps_expr::{CpsExpr, CpsExprKind};
    use crate::environment::Environment;
    use crate::heap::{Heap, HeapObjectData, SharedHeap, new_shared_heap};

    /// A capture resuming in `env`, under `cont_env`.
    pub(crate) fn capture(env: Rc<Environment>, cont_env: ContEnv) -> Rc<CpsContinuation> {
        Rc::new(CpsContinuation {
            body: Rc::new(CpsExpr::new(CpsExprKind::ContRef("k".into()))),
            param: Rc::from("v"),
            env,
            boundary: None,
            trampoline: 0,
            crosses_callback: false,
            dynamic_winds: vec![],
            prompt_stack: vec![],
            exception_handlers: vec![],
            captured_cont_env: cont_env,
            resume: None,
        })
    }

    /// An id naming no entry, for a literal object no table reads (the
    /// census's rows).
    #[cfg_attr(not(feature = "gc-census"), allow(dead_code))]
    pub(crate) fn any_id() -> HostId {
        HostId::from_parts(0, Generation::default())
    }

    fn table() -> Rc<HostPayloadTable> {
        HostPayloadTable::new(Heap::new().external_bytes_handle())
    }

    fn global(shared: &SharedHeap) -> Rc<Environment> {
        Rc::new(Environment::with_heap(shared))
    }

    /// A freed slot is taken by the next registration, compared by index
    /// alone, so that the test means the same in a build whose ids carry a
    /// generation: a live entry above it keeps the slab from shrinking it
    /// away, so only the free list can answer it.
    #[test]
    fn a_drained_slot_is_reused_by_the_next_registration() {
        let shared = new_shared_heap();
        let k = capture(global(&shared), ContEnv::new());
        let table = table();
        let dead = table.register_at(10, HostPayload::Continuation(Rc::clone(&k)));
        let live = table.register_at(11, HostPayload::Continuation(Rc::clone(&k)));
        assert_eq!(
            table.queue_dead_slots(|owner, _| owner == 11),
            vec![dead.index()]
        );
        assert_eq!(table.take_queued().len(), 1);
        let next = table.register_at(12, HostPayload::Continuation(Rc::clone(&k)));
        assert_eq!(next.index(), dead.index(), "the free slot is reused");
        assert_ne!(next.index(), live.index());
        assert_eq!(table.counts(), (2, 0));
    }

    /// The lowest free slot is taken first, whatever order the drain freed
    /// them in (#1015): with slots 1 and 2 free, a free list kept as a stack
    /// answered 2, the slot freed last.
    #[test]
    fn the_lowest_free_slot_is_reused_first() {
        let shared = new_shared_heap();
        let k = capture(global(&shared), ContEnv::new());
        let table = table();
        let ids: Vec<HostId> = (0..4)
            .map(|owner| table.register_at(owner, HostPayload::Continuation(Rc::clone(&k))))
            .collect();
        let dead = table.queue_dead_slots(|owner, _| owner == 0 || owner == 3);
        assert_eq!(dead, vec![ids[1].index(), ids[2].index()]);
        assert_eq!(table.take_queued().len(), 2);
        let next = table.register_at(10, HostPayload::Continuation(Rc::clone(&k)));
        assert_eq!(next.index(), ids[1].index(), "the lowest free slot");
        let after = table.register_at(11, HostPayload::Continuation(Rc::clone(&k)));
        assert_eq!(after.index(), ids[2].index());
    }

    /// Survivors stay at the slab's bottom, so a burst's slots at its top
    /// fall vacant and the shrink truncates them, though survivors were
    /// registered after the burst began (#1015). Here every fourth of 256
    /// entries lives across a drain; the next 64 registrations fill the
    /// lowest holes, and once the rest of the burst dies the slab spans no
    /// further than its survivors.
    #[test]
    fn survivors_pack_at_the_bottom_and_a_bursts_top_is_truncated() {
        let shared = new_shared_heap();
        let k = capture(global(&shared), ContEnv::new());
        let table = table();
        for owner in 0..256 {
            table.register_at(owner, HostPayload::Continuation(Rc::clone(&k)));
        }
        table.queue_dead_slots(|owner, _| owner % 4 == 0);
        drop(table.take_queued());
        let refill: Vec<u32> = (1000..1064)
            .map(|owner| {
                table
                    .register_at(owner, HostPayload::Continuation(Rc::clone(&k)))
                    .index()
            })
            .collect();
        assert!(refill.iter().all(|&index| index < 86), "{refill:?}");
        // Every first-burst entry dies but the refill's and slot 0's owner.
        table.queue_dead_slots(|owner, _| owner == 0 || owner >= 1000);
        drop(table.take_queued());
        table.settle();
        let span = table.slab.with(|slab| slab.entries.len());
        assert!(span <= 86, "the slab spans {span} slots for 65 entries");
        assert_eq!(table.counts(), (65, 0));
    }

    /// A shrink after an interval that registered nothing keeps at most
    /// twice the slab's span, where one after a churn keeps up to four
    /// times its need (#1015): 40 entries in slots 0..40, in room for 128,
    /// which a busy interval keeps, go to room for 80 at the next
    /// collection with no registration between.
    #[test]
    fn an_idle_intervals_shrink_keeps_twice_what_the_slab_holds() {
        let shared = new_shared_heap();
        let k = capture(global(&shared), ContEnv::new());
        let table = table();
        for owner in 0..128 {
            table.register_at(owner, HostPayload::Continuation(Rc::clone(&k)));
        }
        let room = |table: &HostPayloadTable| table.capacity_bytes() / SLOT_BYTES;
        assert_eq!(room(&table), 128);
        table.queue_dead_slots(|owner, _| owner < 40);
        drop(table.take_queued());
        assert_eq!(room(&table), 128, "a busy interval's room is kept");
        table.settle();
        assert!(room(&table) <= 80, "room for {} slots", room(&table));
        assert!(room(&table) >= 40);
        assert_eq!(table.counts(), (40, 0));
    }

    /// Classification queues and moves nothing; the drain takes the payload
    /// out, and its caller drops it. An entry queued once is never queued
    /// again.
    #[test]
    fn a_dead_owners_payload_waits_for_the_drain() {
        let shared = new_shared_heap();
        let k = capture(global(&shared), ContEnv::new());
        let weak = Rc::downgrade(&k);
        let table = table();
        let id = table.register_at(3, HostPayload::Continuation(k));
        assert_eq!(table.queue_dead_slots(|_, _| false), vec![id.index()]);
        assert_eq!(table.queue_dead_slots(|_, _| false), Vec::<u32>::new());
        assert!(weak.upgrade().is_some(), "classification dropped nothing");
        assert_eq!(table.counts(), (1, 1));
        let taken = table.take_queued();
        assert!(weak.upgrade().is_some(), "taken out, not dropped");
        drop(taken);
        assert!(weak.upgrade().is_none());
        assert_eq!(table.counts(), (0, 0));
    }

    /// A check build refuses an id kept past the drain of its entry, though
    /// the slot was taken again.
    #[test]
    // The generation is `patina-gc`'s (5a.2), whose `gc-check` core's
    // forwards to, so the two cfgs agree.
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "an id kept past the drain")]
    fn a_check_build_refuses_a_stale_host_id() {
        let shared = new_shared_heap();
        let k = capture(global(&shared), ContEnv::new());
        let table = table();
        let stale = table.register_at(1, HostPayload::Continuation(Rc::clone(&k)));
        table.register_at(2, HostPayload::Continuation(Rc::clone(&k)));
        table.queue_dead_slots(|owner, _| owner == 2);
        drop(table.take_queued());
        table.register_at(3, HostPayload::Continuation(k));
        table.continuation(stale);
    }

    /// The slab's capacity is charged to the heap's external bytes as it
    /// grows, and given back once a burst of dead payloads is drained.
    #[test]
    fn the_slabs_capacity_is_charged_and_given_back() {
        let shared = new_shared_heap();
        let k = capture(global(&shared), ContEnv::new());
        let heap = Heap::new();
        let table = HostPayloadTable::new(heap.external_bytes_handle());
        for owner in 0..1000 {
            table.register_at(owner, HostPayload::Continuation(Rc::clone(&k)));
        }
        let charged = table.capacity_bytes();
        assert!(charged >= 1000 * size_of::<Slot>(), "{charged}");
        assert_eq!(heap.external_bytes(), charged);
        table.queue_all();
        drop(table.take_queued());
        assert_eq!(table.capacity_bytes(), 0);
        assert_eq!(heap.external_bytes(), 0);
    }

    /// A lambda's shape with no parameters and a body of `body`.
    fn shape(body: crate::tagged_value::TaggedValue) -> Rc<LambdaShape> {
        Rc::new(LambdaShape {
            params: vec![],
            variadic: None,
            cont_param: Rc::from("k"),
            body: CpsExpr::rc(CpsExprKind::Literal(body)),
            binding_scopes: Rc::new(crate::ScopeSet::new()),
        })
    }

    /// The slot and the payload pinned in numbers (#990): a closure's slab
    /// entry, which the per-closure charge in `PRD/GC_PRD.md` counts, is
    /// four words in a release build and five in a check build, whose ids
    /// carry a generation. Three words and four until #992: a third kind of
    /// payload holding one `Rc` beside the capture's leaves the closure's
    /// two `Rc`s one niche (null) for two kinds, so the payload takes a tag
    /// word of its own.
    #[test]
    fn a_slot_is_four_words_in_release() {
        assert_eq!(size_of::<HostPayload>(), 24);
        // The generation is `patina-gc`'s, so its cfg decides (5a.2).
        let expected = if patina_gc::GC_CHECK { 40 } else { 32 };
        assert_eq!(size_of::<Slot>(), expected);
    }

    /// An entry's owner is the word its object was allocated as, stamp and
    /// all, and classification asks about that word (5a.0.7b, #1053): the
    /// flag the owner's word carries in the slab never reaches `live`.
    /// (`a_raw_frames_mutable_specifier_is_forgotten_when_it_dies` has the
    /// environment that forgets its specifier by the same word.)
    #[test]
    fn classification_asks_about_the_owners_word() {
        let shared = new_shared_heap();
        let env = global(&shared);
        let mut heap = shared.borrow_mut();
        // A slot freed and reused, so that a check build's word is stamped.
        let first = heap.alloc_environment_specifier(Rc::clone(&env), false);
        crate::heap::trace_sentinels::collect_from(&mut heap, &[]);
        let owner = heap.alloc_environment_specifier(Rc::clone(&env), false);
        assert_eq!(owner.heap_index(), first.heap_index(), "the slot is reused");
        let mut asked = Vec::new();
        let table = Rc::clone(heap.handles.payloads());
        assert!(
            table
                .queue_dead(|word, _| {
                    asked.push(word);
                    true
                })
                .is_empty()
        );
        assert_eq!(asked, [owner]);
        // Queued, the entry is not asked about again, and its slot still
        // names the same owner for the sweep's check.
        assert_eq!(table.queue_dead(|word, _| word != owner).len(), 1);
        assert!(table.queue_dead(|_, _| panic!("asked twice")).is_empty());
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            let HeapObjectData::EnvironmentSpecifier { id, mutable: _ } = heap.get_object(owner)
            else {
                panic!("not a specifier")
            };
            table.assert_queued(&[(owner.heap_index(), *id)]);
        }
        drop(heap);
        drop(table.take_queued());
    }

    /// A closure's entry (#990), as a capture's: registered, queued, taken
    /// out by the drain and dropped by its caller, frame and all, and its
    /// slot reused by the next registration.
    #[test]
    fn a_closure_entry_registers_drains_and_is_reused() {
        let shared = new_shared_heap();
        let env = global(&shared);
        let weak = Rc::downgrade(&env);
        let shape = shape(crate::tagged_value::TaggedValue::NULL);
        let table = table();
        let dead = table.register_at(
            10,
            HostPayload::Closure {
                shape: Rc::clone(&shape),
                env,
            },
        );
        let live = table.register_at(
            11,
            HostPayload::Closure {
                shape: Rc::clone(&shape),
                env: global(&shared),
            },
        );
        let (read, frame) = table.closure(dead);
        assert!(Rc::ptr_eq(&read, &shape));
        drop((read, frame));
        assert_eq!(
            table.queue_dead_slots(|owner, _| owner == 11),
            vec![dead.index()]
        );
        let taken = table.take_queued();
        assert_eq!(taken.len(), 1);
        assert!(weak.upgrade().is_some(), "taken out, not dropped");
        drop(taken);
        assert!(weak.upgrade().is_none(), "the frame dropped with the entry");
        let next = table.register_at(
            12,
            HostPayload::Closure {
                shape,
                env: global(&shared),
            },
        );
        assert_eq!(next.index(), dead.index(), "the free slot is reused");
        assert_ne!(next.index(), live.index());
        assert_eq!(table.counts(), (2, 0));
    }

    /// A body with no rules, over `definition_env` if it has one.
    fn compiled_macro(definition_env: Option<Rc<Environment>>) -> Rc<CompiledMacro> {
        Rc::new(CompiledMacro {
            name: Rc::from("m"),
            rules: vec![],
            max_pvars: 0,
            definition_scopes: crate::scope::ScopeSet::new(),
            template_symbols: std::collections::HashSet::new(),
            inherited_identifiers: std::collections::HashMap::new(),
            definition_env,
            foreign_expansions: vec![],
        })
    }

    /// A macro's entry (#1026), as a closure's: registered, read back,
    /// queued, taken out by the drain and dropped by its caller, its
    /// definition frame with it, and its slot reused by the next
    /// registration.
    #[test]
    fn a_macro_entry_registers_drains_and_is_reused() {
        let shared = new_shared_heap();
        let env = global(&shared);
        let weak = Rc::downgrade(&env);
        let body = compiled_macro(Some(env));
        let table = table();
        let payload = |body| HostPayload::Macro(Rc::new(MacroPayload::new(body, Box::new([]))));
        let dead = table.register_at(10, payload(Rc::clone(&body)));
        let live = table.register_at(11, payload(compiled_macro(None)));
        assert!(Rc::ptr_eq(&table.macro_payload(dead).body, &body));
        drop(body);
        assert_eq!(
            table.queue_dead_slots(|owner, _| owner == 11),
            vec![dead.index()]
        );
        let taken = table.take_queued();
        assert_eq!(taken.len(), 1);
        assert!(weak.upgrade().is_some(), "taken out, not dropped");
        drop(taken);
        assert!(weak.upgrade().is_none(), "the frame dropped with the entry");
        let next = table.register_at(12, payload(compiled_macro(None)));
        assert_eq!(next.index(), dead.index(), "the free slot is reused");
        assert_ne!(next.index(), live.index());
        assert_eq!(table.counts(), (2, 0));
    }

    /// A macro's id read as a closure's is refused, and a closure's read
    /// as a macro's (#1026).
    #[test]
    #[should_panic(expected = "#1026")]
    fn a_macro_read_as_a_closure_panics() {
        let table = table();
        let id = table.register_at(
            1,
            HostPayload::Macro(Rc::new(MacroPayload::new(
                compiled_macro(None),
                Box::new([]),
            ))),
        );
        let _ = table.closure(id);
    }

    /// A closure's id read as a capture's is refused (#990).
    #[test]
    #[should_panic(expected = "#990")]
    fn a_closure_read_as_a_capture_panics() {
        let shared = new_shared_heap();
        let table = table();
        let id = table.register_at(
            1,
            HostPayload::Closure {
                shape: shape(crate::tagged_value::TaggedValue::NULL),
                env: global(&shared),
            },
        );
        table.continuation(id);
    }

    /// A capture's id read as a closure's is refused (#990).
    #[test]
    #[should_panic(expected = "#990")]
    fn a_capture_read_as_a_closure_panics() {
        let shared = new_shared_heap();
        let table = table();
        let id = table.register_at(
            1,
            HostPayload::Continuation(capture(global(&shared), ContEnv::new())),
        );
        let _ = table.closure(id);
    }

    /// A specifier's entry (#992), as a closure's: registered, read,
    /// queued, taken out by the drain and dropped by its caller, environment
    /// and all, and its slot reused by the next registration.
    #[test]
    fn an_environment_entry_registers_drains_and_is_reused() {
        let shared = new_shared_heap();
        let env = global(&shared);
        let weak = Rc::downgrade(&env);
        let table = table();
        let dead = table.register_at(10, HostPayload::Environment(env));
        let live = table.register_at(11, HostPayload::Environment(global(&shared)));
        assert!(Rc::ptr_eq(
            &table.environment(dead),
            &weak.upgrade().unwrap()
        ));
        assert_eq!(
            table.queue_dead_slots(|owner, _| owner == 11),
            vec![dead.index()]
        );
        let taken = table.take_queued();
        assert_eq!(taken.len(), 1);
        assert!(weak.upgrade().is_some(), "taken out, not dropped");
        drop(taken);
        assert!(
            weak.upgrade().is_none(),
            "the environment dropped with the entry"
        );
        let next = table.register_at(12, HostPayload::Environment(global(&shared)));
        assert_eq!(next.index(), dead.index(), "the free slot is reused");
        assert_ne!(next.index(), live.index());
        assert_eq!(table.counts(), (2, 0));
    }

    /// A specifier's id read as a closure's is refused (#992).
    #[test]
    #[should_panic(expected = "#990")]
    fn an_environment_read_as_a_closure_panics() {
        let shared = new_shared_heap();
        let table = table();
        let id = table.register_at(1, HostPayload::Environment(global(&shared)));
        let _ = table.closure(id);
    }

    /// A closure's id read as a specifier's is refused (#992).
    #[test]
    #[should_panic(expected = "#990")]
    fn a_closure_read_as_an_environment_panics() {
        let shared = new_shared_heap();
        let table = table();
        let id = table.register_at(
            1,
            HostPayload::Closure {
                shape: shape(crate::tagged_value::TaggedValue::NULL),
                env: global(&shared),
            },
        );
        table.environment(id);
    }

    /// The sweep's assertion reaches specifiers (#992): a specifier object
    /// whose entry is owned by another slot dies, and classification, which
    /// reads the owners, leaves it unqueued.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "the collection did not queue")]
    fn a_check_build_refuses_a_specifier_left_unqueued() {
        let shared = new_shared_heap();
        let env = global(&shared);
        let mut heap = shared.borrow_mut();
        let owner = heap.alloc_environment_specifier(env, false);
        let id = match heap.get_object(owner) {
            HeapObjectData::EnvironmentSpecifier { id, mutable: _ } => *id,
            _ => unreachable!(),
        };
        // A second object naming the first's entry: its death queues
        // nothing, since the entry's owner lives.
        heap.alloc_object(HeapObjectData::EnvironmentSpecifier { id, mutable: false });
        crate::heap::trace_sentinels::collect_from(&mut heap, &[owner]);
    }

    /// Classification's namespace count (ruling 6 (iv) on #782, #992), on
    /// the table alone: a namespace is answered only when the queued
    /// entries, specifiers' and closures' both, hold every `Rc` of it,
    /// counted per namespace; never a frame.
    #[test]
    fn last_holder_namespaces_counts_per_namespace() {
        let shared = new_shared_heap();
        let table = table();
        let a = global(&shared);
        for owner in 0..3 {
            table.register_at(owner, HostPayload::Environment(Rc::clone(&a)));
        }
        table.register_at(
            3,
            HostPayload::Closure {
                shape: shape(crate::tagged_value::TaggedValue::NULL),
                env: Rc::clone(&a),
            },
        );
        let a_ptr = Rc::as_ptr(&a);
        let a_weak = Rc::downgrade(&a);
        drop(a);
        table.queue_dead_slots(|owner, _| owner >= 4);
        let answered = table.last_holder_namespaces();
        assert_eq!(answered.len(), 1, "the four entries hold every Rc of A");
        assert_eq!(Rc::as_ptr(&answered[0]), a_ptr);
        drop(answered);
        let held = a_weak.upgrade().unwrap();
        assert!(
            table.last_holder_namespaces().is_empty(),
            "a held clone of A"
        );
        drop(held);

        // B: one queued entry and one unqueued.
        let b = global(&shared);
        table.register_at(10, HostPayload::Environment(Rc::clone(&b)));
        table.register_at(11, HostPayload::Environment(b));
        table.queue_dead_slots(|owner, _| owner == 11 || owner < 10);
        assert_eq!(
            table.last_holder_namespaces().len(),
            1,
            "A alone: B is held by a live entry too"
        );

        // A frame held by one queued entry: not a namespace.
        let frame = Rc::new(Environment::child_frame(global(&shared)));
        table.register_at(20, HostPayload::Environment(frame));
        table.queue_dead_slots(|owner, _| owner == 11 || owner < 10);
        assert_eq!(table.last_holder_namespaces().len(), 1, "A alone");
        drop(table.take_queued());
        assert!(table.last_holder_namespaces().is_empty(), "nothing queued");
    }

    /// The sweep's assertion reaches closures (#990): a closure object
    /// whose entry is owned by another slot dies, and classification, which
    /// reads the owners, leaves it unqueued.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "the collection did not queue")]
    fn a_check_build_refuses_a_closure_left_unqueued() {
        let shared = new_shared_heap();
        let env = global(&shared);
        let mut heap = shared.borrow_mut();
        let owner = heap.alloc_closure(shape(crate::tagged_value::TaggedValue::NULL), env);
        let id = match heap.get_object(owner) {
            HeapObjectData::Closure { id } => *id,
            _ => unreachable!(),
        };
        // A second object naming the first's entry: its death queues
        // nothing, since the entry's owner lives.
        heap.alloc_object(HeapObjectData::Closure { id });
        crate::heap::trace_sentinels::collect_from(&mut heap, &[owner]);
    }

    /// The sweep's assertion reaches macros (#1026): a macro object whose
    /// entry is owned by another slot dies, and classification, which reads
    /// the owners, leaves it unqueued.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "the collection did not queue")]
    fn a_check_build_refuses_a_macro_left_unqueued() {
        let shared = new_shared_heap();
        let mut heap = shared.borrow_mut();
        let owner = heap.alloc_macro(compiled_macro(None), vec![]);
        let id = match heap.get_object(owner) {
            HeapObjectData::Macro { id, .. } => *id,
            _ => unreachable!(),
        };
        // A second object naming the first's entry: its death queues
        // nothing, since the entry's owner lives.
        heap.alloc_object(HeapObjectData::Macro {
            id,
            literals: Box::new([]),
            scopes: crate::heap::scope_sets::ScopeSetId::EMPTY,
            carried: 0,
        });
        crate::heap::trace_sentinels::collect_from(&mut heap, &[owner]);
    }

    /// A check build's positive control for the sweep's assertion: a
    /// continuation object whose entry is owned by another slot dies, and
    /// classification, which reads the owners, leaves it unqueued.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "the collection did not queue")]
    fn a_check_build_refuses_a_payload_left_unqueued() {
        let shared = new_shared_heap();
        let k = capture(global(&shared), ContEnv::new());
        let mut heap = shared.borrow_mut();
        let owner = heap.alloc_continuation(k);
        let id = match heap.get_object(owner) {
            HeapObjectData::Continuation { id, bytes: _ } => *id,
            _ => unreachable!(),
        };
        // A second object naming the first's entry: its death queues
        // nothing, since the entry's owner lives.
        heap.alloc_object(HeapObjectData::Continuation { id, bytes: 0 });
        crate::heap::trace_sentinels::collect_from(&mut heap, &[owner]);
    }

    /// The positive control for classification's check of a dead entry's
    /// owner (`check_payload_slot`): an entry whose owner slot holds an
    /// object of another kind, as a slot reused without the entry being
    /// queued would, panics when the collection finds that slot unmarked.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "without its entry being queued")]
    fn a_check_build_refuses_a_payload_whose_owner_slot_was_reused() {
        let shared = new_shared_heap();
        let k = capture(global(&shared), ContEnv::new());
        let mut heap = shared.borrow_mut();
        // A string port: an object slot, and never registered.
        let reused = heap.alloc_port(crate::port::Port::new_output_string());
        heap.handles
            .payloads()
            .register_at(reused.heap_index(), HostPayload::Continuation(k));
        crate::heap::trace_sentinels::collect_from(&mut heap, &[]);
    }

    /// The fixpoint (§9.5), a payload reached in a later round: a capture
    /// reachable only as a live ephemeron's datum holds, in its payload's
    /// environment, the only path to a second ephemeron's key. The round
    /// that retains the first traces the payload, which marks the key, so
    /// the next round retains the second, and neither is broken.
    #[test]
    fn an_ephemerons_key_reached_only_through_a_payload_is_kept() {
        use crate::heap::sentinels::Sentinels;
        use crate::heap::trace_sentinels::{collect_from, env_holding};
        use crate::tagged_value::TaggedValue;

        let shared = new_shared_heap();
        let (key, outer_key) = {
            let mut heap = shared.borrow_mut();
            let key = heap.alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);
            let outer_key = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
            (key, outer_key)
        };
        let k = capture(env_holding(&shared, key), ContEnv::new());
        let mut heap = shared.borrow_mut();
        let mut s = Sentinels::new(&mut heap);
        let datum = s.vector(&mut heap, "the inner ephemeron's datum");
        let inner = heap.alloc_ephemeron(key, datum);
        let continuation = heap.alloc_continuation(k);
        let outer = heap.alloc_ephemeron(outer_key, continuation);
        collect_from(&mut heap, &[outer, outer_key, inner]);
        assert!(
            matches!(heap.ephemeron_state(inner), Some(Some(_))),
            "the inner ephemeron, whose key only the payload reaches, was broken"
        );
        assert!(matches!(heap.ephemeron_state(outer), Some(Some(_))));
        s.assert_survived(&heap);
    }

    /// The fixpoint, the other way: a capture that only a live ephemeron's
    /// datum reaches has its payload traced, and what the payload alone
    /// holds survives.
    #[test]
    fn a_payload_only_an_ephemerons_datum_reaches_is_traced() {
        use crate::heap::sentinels::Sentinels;
        use crate::heap::trace_sentinels::{collect_from, env_holding};
        use crate::tagged_value::TaggedValue;

        let shared = new_shared_heap();
        let (s, held) = {
            let mut heap = shared.borrow_mut();
            let mut s = Sentinels::new(&mut heap);
            let held = s.pair(&mut heap, "the payload's environment's binding");
            (s, held)
        };
        let k = capture(env_holding(&shared, held), ContEnv::new());
        let mut heap = shared.borrow_mut();
        let key = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let continuation = heap.alloc_continuation(k);
        let ephemeron = heap.alloc_ephemeron(key, continuation);
        collect_from(&mut heap, &[ephemeron, key]);
        assert!(matches!(heap.ephemeron_state(ephemeron), Some(Some(_))));
        s.assert_survived(&heap);
    }

    /// The fixpoint through a closure's frame (#990): a closure reachable
    /// only as a live ephemeron's datum binds, in its frame, the only path
    /// to a second ephemeron's key, which the round that traces the closure
    /// marks.
    #[test]
    fn an_ephemerons_key_reached_only_through_a_closures_frame_is_kept() {
        use crate::heap::sentinels::Sentinels;
        use crate::heap::trace_sentinels::{collect_from, env_holding};
        use crate::tagged_value::TaggedValue;

        let shared = new_shared_heap();
        let (key, outer_key) = {
            let mut heap = shared.borrow_mut();
            let key = heap.alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);
            let outer_key = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
            (key, outer_key)
        };
        let env = env_holding(&shared, key);
        let mut heap = shared.borrow_mut();
        let mut s = Sentinels::new(&mut heap);
        let datum = s.vector(&mut heap, "the inner ephemeron's datum");
        let inner = heap.alloc_ephemeron(key, datum);
        let closure = heap.alloc_closure(shape(TaggedValue::NULL), env);
        let outer = heap.alloc_ephemeron(outer_key, closure);
        collect_from(&mut heap, &[outer, outer_key, inner]);
        assert!(
            matches!(heap.ephemeron_state(inner), Some(Some(_))),
            "the inner ephemeron, whose key only the closure's frame reaches, was broken"
        );
        assert!(matches!(heap.ephemeron_state(outer), Some(Some(_))));
        s.assert_survived(&heap);
    }

    /// The fixpoint, the other way: a closure that only a live ephemeron's
    /// datum reaches has its payload traced, its shape's body and its
    /// frame's binding both.
    #[test]
    fn a_closure_only_an_ephemerons_datum_reaches_is_traced() {
        use crate::heap::sentinels::Sentinels;
        use crate::heap::trace_sentinels::{collect_from, env_holding};
        use crate::tagged_value::TaggedValue;

        let shared = new_shared_heap();
        let (s, held, body) = {
            let mut heap = shared.borrow_mut();
            let mut s = Sentinels::new(&mut heap);
            let held = s.pair(&mut heap, "the closure's frame's binding");
            let body = s.vector(&mut heap, "the closure's shape's body");
            (s, held, body)
        };
        let env = env_holding(&shared, held);
        let mut heap = shared.borrow_mut();
        let key = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let closure = heap.alloc_closure(shape(body), env);
        let ephemeron = heap.alloc_ephemeron(key, closure);
        collect_from(&mut heap, &[ephemeron, key]);
        assert!(matches!(heap.ephemeron_state(ephemeron), Some(Some(_))));
        s.assert_survived(&heap);
    }

    /// Marking's read (`clone_out`, `GcVisitor::trace_host`) answers each
    /// kind's own `Rc`s, each cloned once, and leaves them in the entry:
    /// the witness, under Miri, of its unguarded access.
    #[test]
    fn clone_out_answers_each_kind() {
        let shared = new_shared_heap();
        let env = global(&shared);
        let k = capture(Rc::clone(&env), ContEnv::new());
        let shape = shape(TaggedValue::NULL);
        let m = Rc::new(MacroPayload::new(compiled_macro(None), Box::new([])));
        let table = table();
        let capture_id = table.register_at(1, HostPayload::Continuation(Rc::clone(&k)));
        let closure_id = table.register_at(
            2,
            HostPayload::Closure {
                shape: Rc::clone(&shape),
                env: Rc::clone(&env),
            },
        );
        let env_id = table.register_at(3, HostPayload::Environment(Rc::clone(&env)));
        let macro_id = table.register_at(4, HostPayload::Macro(Rc::clone(&m)));
        // The test's own, and the entries': two of `env` there.
        let counts = |extra: usize| {
            assert_eq!(Rc::strong_count(&k), 2 + extra);
            assert_eq!(Rc::strong_count(&shape), 2 + extra);
            assert_eq!(Rc::strong_count(&m), 2 + extra);
        };
        counts(0);
        let env_count = Rc::strong_count(&env);

        let HostPayload::Continuation(read) = table.clone_out(capture_id) else {
            panic!("a capture's entry read as another kind")
        };
        assert!(Rc::ptr_eq(&read, &k));
        assert_eq!(Rc::strong_count(&k), 3);
        drop(read);
        let HostPayload::Closure {
            shape: read_shape,
            env: read_env,
        } = table.clone_out(closure_id)
        else {
            panic!("a closure's entry read as another kind")
        };
        assert!(Rc::ptr_eq(&read_shape, &shape) && Rc::ptr_eq(&read_env, &env));
        assert_eq!(Rc::strong_count(&shape), 3);
        assert_eq!(Rc::strong_count(&env), env_count + 1);
        drop((read_shape, read_env));
        let HostPayload::Environment(read) = table.clone_out(env_id) else {
            panic!("a specifier's entry read as another kind")
        };
        assert!(Rc::ptr_eq(&read, &env));
        assert_eq!(Rc::strong_count(&env), env_count + 1);
        drop(read);
        let HostPayload::Macro(read) = table.clone_out(macro_id) else {
            panic!("a macro's entry read as another kind")
        };
        assert!(Rc::ptr_eq(&read, &m));
        assert_eq!(Rc::strong_count(&m), 3);
        drop(read);
        counts(0);
        assert_eq!(Rc::strong_count(&env), env_count);
        assert_eq!(table.counts(), (4, 0));
    }

    /// The positive control for marking's check of a payload's owner
    /// (`check_owner`): a live object naming another object's entry, of its
    /// own kind, is refused where marking reports the id, which the typed
    /// reads' wrong-kind check could not see.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "an object naming another's entry")]
    fn a_check_build_refuses_a_payload_reported_by_another_object() {
        let shared = new_shared_heap();
        let env = global(&shared);
        let mut heap = shared.borrow_mut();
        let owner = heap.alloc_environment_specifier(env, false);
        let id = match heap.get_object(owner) {
            HeapObjectData::EnvironmentSpecifier { id, mutable: _ } => *id,
            _ => unreachable!(),
        };
        let other = heap.alloc_object(HeapObjectData::EnvironmentSpecifier { id, mutable: false });
        crate::heap::trace_sentinels::collect_from(&mut heap, &[owner, other]);
    }
}
