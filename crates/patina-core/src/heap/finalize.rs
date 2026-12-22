//! The `FinalRegistry`: the objects whose death the heap acts on in Rust,
//! after the collection that finds them dead (#785, GC stage 4a;
//! `PRD/GC_PRD.md` §9.6, §9.9 steps 7 and 11, §14).
//!
//! Two kinds:
//! - **A file port** (`FinalKind::Port`): its drop flushes and closes a
//!   file, and a `FileSystem` other than the operating system's may supply
//!   the writer that does it. So a dead file port is not dropped inside the
//!   collection, under the heap's mutable borrow, but registered when its
//!   object is made (`Heap::alloc_port`), queued by the collection that
//!   finds the object dead, and dropped by the drain, once the collection
//!   has returned.
//! - **A host payload** (`FinalKind::HostPayload`, #987): what a heap object
//!   holds in Rust out of its slot, in the heap's `HostPayloadTable`
//!   (`heap/host_payloads.rs`): a tree-walker capture's
//!   `Rc<CpsContinuation>`, a tree-walker closure's shape and frame
//!   (#990), an environment specifier's environment (#992), or a macro's
//!   compiled body and carried relinks (#1026). Its drop can reach a recursion-deep chain, a
//!   namespace's charge and the placeholder list's own table, so it drops in
//!   the drain too. It registers nothing here: classification reads the
//!   payload table's own list, and queues the dead ones' entries here, so
//!   that one drain takes both kinds out in `(id, kind)` order.
//!
//! - **Classification** ([`Heap::queue_dead_finals`]) runs after marking,
//!   the ephemeron fixpoint and its break included, and before the sweep
//!   reuses the mark bits: an entry whose object is unmarked moves from the
//!   registered list to the queue, so it is never classified again once its
//!   slot is reused, and a payload whose owner is unmarked is queued in its
//!   table and here. A queued port whose every `Rc` the queued entries hold,
//!   counted per port, gives up its charge there, so the L the sweep settles
//!   counts no dead file port, as when the sweep dropped it. A namespace
//!   whose every `Rc` the queued payload entries hold, counted per
//!   namespace across the specifiers' and the closures' entries, gives up
//!   its `NamespaceCharge` there too (ruling 6 (iv) on #782, #992); its
//!   `Rc`s drop in the drain, which gives nothing back a second time. A capture's own
//!   bytes are its object's payload bytes, which marking left out of L. The
//!   frames a dead closure or capture held are not its payload: marking,
//!   which never traced the payload, did not count them, and the sweep's
//!   settlement of the frame account (`ByteAccount`) reclaims them.
//! - **The drain** ([`finalize_after_collection`]) runs in both collection
//!   entries, `GcController::safe_point` and `collect_at_call`, once the
//!   collection has returned and the heap's borrow with it: before Scheme
//!   resumes, and before a call retried after `Step::Collect` opens again.
//!   It takes the queued entries out in id order, their ports and their
//!   payloads out of their tables, and drops them with no heap borrow and
//!   no table access open, under F4's checks ([`finalizing`]). The
//!   machine's run is still on the stack, so a writer must not call back
//!   into the interpreter.
//! - **Teardown** ([`teardown`]) queues every entry and every payload under
//!   the heap's borrow, so that no registered index names a slot it frees,
//!   and drains them once the borrow is released (F5).
//!
//! None of this table, the `PortTable` and the `HostPayloadTable` is
//! accessed inside an access to another (#687). The registry is on the
//! `HandleTable`, by `Rc`, beside the other two, and teardown's new handle
//! table takes all three over.
//!
//! **The lists are `patina-gc`'s** (5a.7's PR 5, Q-W2 (a) on #1053): this
//! registry is `patina_gc::FinalRegistry` behind the table's guard, with
//! its young and old lists, keyed by the arena word (`TaggedValue::to_word`)
//! and the kind with the id, as `MarkRegion` classifies it once 5a.12c
//! hands it core's heap. Until then core's collector classifies it
//! (`classify_major`, with the mark bits), and a young entry its first
//! collection finds live becomes old, which changes no drain: a major
//! classifies both lists. `queue` waits for its first caller, a terminated
//! thread (stage 9).

use std::rc::Rc;
use std::time::Instant;

use super::gc::{AssertNoGc, MarkBits};
use super::table::HeapTable;
use super::{GC_CHECK, Heap, HeapObjectData, HostId, PortId, SharedHeap};
use crate::tagged_value::{HeapIndex, TaggedValue};

/// What an entry finalizes: `patina-gc`'s kinds, of which core registers
/// `Port`, a file port whose `PortTable` entry the id names, and queues
/// `HostPayload`, whose `HostPayloadTable` slot the id names (#987), never
/// registered. Its order, the drain's second key, puts a port before a
/// payload of the same id, as core's own enum did.
pub(crate) use patina_gc::FinalKind;

/// One heap's objects to finalize: `patina-gc`'s registry, behind the
/// table's guard. See the [module docs](self).
pub(crate) struct FinalRegistry {
    lists: HeapTable<patina_gc::FinalRegistry>,
}

impl FinalRegistry {
    pub(crate) fn new() -> Rc<Self> {
        Rc::new(Self {
            lists: HeapTable::new(patina_gc::FinalRegistry::default()),
        })
    }

    /// Register `object`, to be finalized as `kind`'s `id` once a
    /// collection finds it dead. Only a constructor calls it. Its word is a
    /// key the collector never traces, so the entry keeps nothing alive.
    pub(crate) fn register(&self, object: TaggedValue, kind: FinalKind, id: u32) {
        self.lists
            .with_mut(|lists| lists.register(object.to_word(), kind, id));
    }

    /// Classification: queue every entry whose object `live` says is dead,
    /// and answer those it queued.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the reference classification the tests hold MarkRegion's epilogue to, since the switch (5a.12c)"
        )
    )]
    fn queue_dead(
        &self,
        mut live: impl FnMut(TaggedValue, FinalKind, u32) -> bool,
    ) -> Vec<(FinalKind, u32)> {
        self.lists.with_mut(|lists| {
            let start = lists.queued().len();
            lists.classify_major(|word, kind, id| {
                // SAFETY: `register` made the word from a value
                // (`TaggedValue::to_word`), and it goes only to the marks,
                // as a key, and to the check build's slot check, which
                // bounds-checks its index.
                let object = unsafe { TaggedValue::from_word(word) };
                live(object, kind, id)
            });
            lists.queued()[start..].to_vec()
        })
    }

    /// The lists, lent to a major of `MarkRegion`, whose step 7 classifies
    /// them (5a.12c, `heap/arena_space.rs`): the table keeps an empty
    /// registry until [`Self::restore`] puts them back, inside the same
    /// pause, during which nothing registers.
    pub(crate) fn lend(&self) -> patina_gc::FinalRegistry {
        self.lists.with_mut(std::mem::take)
    }

    /// The lists [`Self::lend`] lent, back.
    pub(crate) fn restore(&self, lists: patina_gc::FinalRegistry) {
        self.lists.with_mut(|held| {
            assert_eq!(
                held.counts(),
                patina_gc::FinalCounts::default(),
                "an entry was registered while the registry was lent to a major"
            );
            *held = lists;
        });
    }

    /// Queue the host payloads in the slots `indices`, which their table's
    /// classification queued (#987), for the drain to take out with the
    /// ports, in one order.
    fn queue_payloads(&self, indices: &[u32]) {
        if indices.is_empty() {
            return;
        }
        self.lists.with_mut(|lists| lists.queue_found(indices));
    }

    /// Teardown's classification: queue every entry.
    fn queue_all(&self) {
        self.lists.with_mut(patina_gc::FinalRegistry::queue_all);
    }

    /// The queued entries, taken out in id order.
    fn drain(&self) -> Vec<(FinalKind, u32)> {
        self.lists.with_mut(|lists| lists.drain())
    }

    /// A check build's part of the sweep: each dead port of `ids` that is
    /// the registry's was queued by this collection's classification, so a
    /// registration a constructor missed panics rather than leaking its
    /// descriptor until teardown.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    fn assert_queued(&self, ids: &[PortId]) {
        if ids.is_empty() {
            return;
        }
        self.lists.with(|lists| {
            for id in ids {
                if !lists.queued().contains(&(FinalKind::Port, id.number())) {
                    not_queued(*id);
                }
            }
        });
    }

    /// The entries registered and the entries queued, for tests.
    #[cfg(test)]
    pub(crate) fn counts(&self) -> (usize, usize) {
        self.lists.with(|lists| {
            let counts = lists.counts();
            (counts.young + counts.old, counts.queued)
        })
    }
}

impl Heap {
    /// Classification (§9.9 step 7): queue each registered object that the
    /// mark bits, complete and not yet reused by the sweep, leave unmarked.
    /// Each queued port whose every `Rc` the queued entries hold gives up its
    /// charge, dropped after the table's access and before the sweep settles
    /// the account: so L, the next trigger and the record's external bytes
    /// count no dead file port. A port another owner keeps keeps its charge,
    /// until its last `Rc` drops; nothing runs between here and the drain
    /// that could change the count.
    ///
    /// The host payloads are classified from their table's own list (#987),
    /// by their owners' mark bits, and queued there and here: nothing of
    /// theirs moves or drops before the drain. A capture's charge is its
    /// object's payload bytes, which marking counted only for live objects,
    /// so it is out of L already; so is a closure's, a constant payload of
    /// its object (#990), and a macro's relinks, which its object's
    /// `carried` charges (#1026).
    ///
    /// A specifier's namespace follows the ports' every-`Rc` rule (ruling 6
    /// (iv) on #782, #992): a namespace whose every `Rc` the queued entries
    /// hold, counted per namespace across the queued specifiers' and
    /// closures' entries, gives its `NamespaceCharge` up here, before the
    /// sweep settles L. Any other namespace keeps its charge until its last
    /// `Rc` drops: in the drain, or at the VM's code release, each before
    /// the collection's finish settles L again. That covers a namespace with
    /// a live holder (a closure, a link table), and conservatively four
    /// that only the dead hold but this count does not see: one a dead
    /// capture also holds, through its `CpsContinuation`; one only queued
    /// closures hold, with no queued specifier's entry, since the candidates
    /// come from specifier entries alone; the parent of a frame a queued
    /// closure holds, whose `Rc` the frame holds; and one a dead macro's
    /// `definition_env` or `foreign_expansions` also holds, through its
    /// queued payload's `CompiledMacro`, which the drain drops (#1026).
    /// The give-up is idempotent, so the namespace's drop gives nothing back
    /// a second time.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "the reference classification the tests hold MarkRegion's epilogue to, since the switch (5a.12c)"
        )
    )]
    pub(crate) fn queue_dead_finals(&mut self, marks: &MarkBits) {
        let objects = &self.objects;
        let queued = self.handles.finals().queue_dead(|object, kind, id| {
            let live = marks.is_marked(object).unwrap_or(true);
            if GC_CHECK && !live {
                check_final_slot(objects, object.heap_index(), kind, id);
            }
            live
        });
        let payloads = self.handles.payloads().queue_dead(|owner, id| {
            let live = marks.is_marked(owner).unwrap_or(true);
            // An owner in the blocks has no slot; a check build holds a
            // major's to the payloads it traced (`CorePayloads::prune`).
            if GC_CHECK && !live && owner.is_arena_object() {
                check_payload_slot(objects, owner.heap_index(), id);
            }
            live
        });
        self.handles.finals().queue_payloads(&payloads);
        // Ruling 6 (iv) on #782 (#992): a namespace whose every `Rc` the
        // queued entries hold gives its charge up here, before the sweep
        // settles L, once the table's access has ended. Its `Drop`, in the
        // drain, gives nothing back a second time. Each clone drops at the
        // end of its iteration, never the last `Rc`.
        for namespace in self.handles.payloads().last_holder_namespaces() {
            namespace.give_up_namespace_charge();
        }
        if queued.is_empty() {
            return;
        }
        let ids: Vec<PortId> = queued
            .iter()
            .filter_map(|&(kind, id)| match kind {
                FinalKind::Port => Some(PortId::from_number(id)),
                // Never registered, so never answered here.
                FinalKind::HostPayload => None,
                other => not_cores(other),
            })
            .collect();
        let charges = self.handles.ports().take_last_charges(&ids);
        drop(charges);
    }

    /// The classification's part that a major of `MarkRegion` leaves to
    /// the heap (5a.12c, `heap/arena_space.rs`), once its step 7 has queued
    /// `queued` and before the sweep: each dead file port's charges taken
    /// out of the account, as [`Self::queue_dead_finals`] takes them; and in
    /// a check build, each dead registered object's slot, found in
    /// `registered`, the entries as the major was lent them, and each dead
    /// payload's owner's slot, held to what it was registered as.
    pub(crate) fn finish_lent_classification(
        &self,
        queued: &[(FinalKind, u32)],
        checks: &LentChecks,
    ) {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            for &(kind, id) in queued {
                if kind == FinalKind::HostPayload {
                    continue;
                }
                let &(word, ..) = (checks.registered.iter())
                    .find(|&&(_, k, i)| (k, i) == (kind, id))
                    .expect("a queued entry the major was lent");
                // SAFETY: `register` made the word from a value, and it
                // goes only to the slot check, which bounds-checks its
                // index.
                let object = unsafe { TaggedValue::from_word(word) };
                check_final_slot(&self.objects, object.heap_index(), kind, id);
            }
            for &(owner, id) in &checks.dead_payloads {
                if owner.is_arena_object() {
                    check_payload_slot(&self.objects, owner.heap_index(), id);
                }
            }
        }
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        let _ = checks;
        let ids: Vec<PortId> = queued
            .iter()
            .filter_map(|&(kind, id)| match kind {
                FinalKind::Port => Some(PortId::from_number(id)),
                FinalKind::HostPayload => None,
                other => not_cores(other),
            })
            .collect();
        if ids.is_empty() {
            return;
        }
        let charges = self.handles.ports().take_last_charges(&ids);
        drop(charges);
    }

    /// The sweep's part in a check build, once the object arena is swept:
    /// `finalized`, the dead ports the sweep left to the drain, were queued.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) fn assert_finals_queued(&self, finalized: &[PortId]) {
        self.handles.finals().assert_queued(finalized);
    }

    /// Teardown's part under the borrow: queue every registered entry, so
    /// that none names a slot the teardown frees.
    pub(crate) fn queue_every_final(&self) {
        self.handles.finals().queue_all();
        let payloads = self.handles.payloads().queue_all();
        self.handles.finals().queue_payloads(&payloads);
    }

    /// Finalize the queued entries of a heap no one else can reach, for core's
    /// tests, which collect through a `&mut Heap`.
    #[cfg(test)]
    pub(crate) fn finalize_queued(&mut self) {
        finalize(&self.handles);
    }
}

/// What a check build records around a major of `MarkRegion` for
/// [`Heap::finish_lent_classification`]'s slot checks: empty in a release
/// build.
#[derive(Debug, Default)]
pub(crate) struct LentChecks {
    /// The registry's entries as the major was lent them.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) registered: Vec<(patina_gc::Word, FinalKind, u32)>,
    /// Each payload the major's step 6 queued, with its owner.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    pub(crate) dead_payloads: Vec<(TaggedValue, HostId)>,
}

/// A check build's check of a dead registered object: its slot still holds
/// what it was registered as, since a slot is freed only by a sweep, and the
/// sweep frees it only after this classification.
#[cold]
#[inline(never)]
fn check_final_slot(objects: &[HeapObjectData], object: HeapIndex, kind: FinalKind, id: u32) {
    match kind {
        FinalKind::Port => {}
        FinalKind::HostPayload => {
            unreachable!("host payloads are classified from their own table, never registered")
        }
        other => not_cores(other),
    }
    match objects.get(object as usize) {
        Some(HeapObjectData::Port(port)) if port.number() == id => {}
        other => panic!(
            "finalization entry for port {id} names object slot {object}, which holds {:?}: \
             a registered object's slot was freed or reused without its entry being queued (#785)",
            other.map(std::mem::discriminant)
        ),
    }
}

/// A check build's check of a dead payload's owner in the object arena, a
/// macro (the other kinds are in the blocks since 5c.5): its slot still
/// holds the object that names the entry, as [`check_final_slot`] checks a
/// port's.
#[cold]
#[inline(never)]
fn check_payload_slot(objects: &[HeapObjectData], owner: HeapIndex, id: HostId) {
    match objects.get(owner as usize) {
        Some(HeapObjectData::Macro { id: held, .. }) if *held == id => {}
        other => panic!(
            "host payload {id:?} names object slot {owner}, which holds {:?}: a payload's \
             owner was freed or reused without its entry being queued (#987)",
            other.map(std::mem::discriminant)
        ),
    }
}

/// A kind of `patina-gc`'s that core neither registers nor queues: only
/// `register` (a port) and `queue_payloads` (a payload) write the registry.
#[cold]
#[inline(never)]
fn not_cores(kind: FinalKind) -> ! {
    unreachable!("core registers only ports and queues only host payloads, not {kind:?}")
}

#[cfg(any(debug_assertions, feature = "gc-check"))]
#[cold]
#[inline(never)]
fn not_queued(id: PortId) -> ! {
    panic!(
        "the sweep freed a port object whose entry {} is the finalization registry's, but the \
         collection did not queue it: its object was never registered (#785)",
        id.number()
    )
}

/// The drain (§9.9 step 11): finalize what the collection just run queued,
/// with the heap's borrow released, and add its time to the collection's
/// record, as `after`'s. Called by both collection entries once a collection
/// ran. Out of line and not generic, so each machine's entry grows by a call.
#[inline(never)]
pub(crate) fn finalize_after_collection(heap: &SharedHeap) {
    let started = Instant::now();
    run_finalizers(heap);
    heap.borrow_mut().note_finalized(started.elapsed());
}

/// Free every slot of `heap` and finalize every entry, as its owner does
/// when it is dropped (`Heap::teardown`, #604, F5): every entry is queued
/// under the borrow, which teardown's sweep needs, and finalized once the
/// borrow is released, so that a file port's writer flushes with no heap
/// borrow open. A heap someone still holds a borrow of is left as it is,
/// leaking rather than freeing what the borrow may read. A second teardown
/// frees and finalizes nothing.
pub fn teardown(heap: &SharedHeap) {
    let Ok(mut torn) = heap.try_borrow_mut() else {
        return;
    };
    torn.teardown();
    drop(torn);
    run_finalizers(heap);
    // The VM code bodies teardown's sweep moved to the code store's pending
    // list (#942), dropped with no heap borrow open.
    let dead_code = heap.borrow().take_dead_vm_code();
    drop(dead_code);
}

/// Finalize the queued entries of `heap`, which no one borrows, under F4's
/// checks.
fn run_finalizers(heap: &SharedHeap) {
    let handles = Rc::clone(&heap.borrow().handles);
    finalizing(heap, || finalize(&handles));
}

/// Take the queued entries out of the registry, then their ports out of the
/// `PortTable` and their payloads out of the `HostPayloadTable`, never one
/// access inside another, and drop them with no access open, in the
/// registry's `(id, kind)` order: a file whose `Rc` was the last flushes and
/// closes, a flush error ignored, and a `MemoryFs` writer commits; a
/// payload's drop lets go of what it held, with no heap table's access open,
/// since it can reach `drop_deep`, a namespace's charge and the placeholder
/// list (#987). A drop, not `Port::close`, which would close a port another
/// owner still holds: only the last `Rc`'s drop closes the file. An output
/// port another owner holds stays open, and no table reaches it, so it is
/// noted for exit to write out (`port_table::note_released`, #786).
fn finalize(handles: &super::handles::HandleTable) {
    let queued = handles.finals().drain();
    if queued.is_empty() {
        handles.payloads().settle();
        return;
    }
    let mut payload_count = 0;
    let ids: Vec<PortId> = queued
        .iter()
        .filter_map(|&(kind, id)| match kind {
            FinalKind::Port => Some(PortId::from_number(id)),
            FinalKind::HostPayload => {
                payload_count += 1;
                None
            }
            other => not_cores(other),
        })
        .collect();
    let ports = handles.ports().take_finalized(&ids);
    super::port_table::note_released(&ports);
    let payloads = if payload_count == 0 {
        handles.payloads().settle();
        Vec::new()
    } else {
        handles.payloads().take_queued()
    };
    debug_assert_eq!(payloads.len(), payload_count);
    let mut ports = ports.into_iter();
    let mut payloads = payloads.into_iter();
    for (kind, id) in queued {
        match kind {
            FinalKind::Port => drop(ports.next()),
            FinalKind::HostPayload => {
                let payload = payloads.next();
                debug_assert_eq!(payload.as_ref().map(|(index, _)| *index), Some(id));
                drop(payload);
            }
            other => not_cores(other),
        }
    }
}

/// F4, asserted (`PRD/GC_PRD.md` §9.6): `run`, a finalization, reaches no
/// poll, under an [`AssertNoGc`], and in a check build allocates nothing
/// on the heap, which is not borrowed while it runs.
pub(crate) fn finalizing(heap: &SharedHeap, run: impl FnOnce()) {
    let allocated = GC_CHECK.then(|| allocations(heap));
    let window = AssertNoGc::new(heap);
    run();
    drop(window);
    if let Some(before) = allocated {
        let after = allocations(heap);
        if after != before {
            allocated_while_finalizing(before, after);
        }
    }
}

/// What the heap has allocated: the allocations since the last collection,
/// and the bytes, which external charges count too.
fn allocations(heap: &SharedHeap) -> (usize, u64) {
    let heap = heap.borrow();
    (heap.allocs_since_gc, heap.bytes_allocated())
}

#[cold]
#[inline(never)]
fn allocated_while_finalizing(before: (usize, u64), after: (usize, u64)) -> ! {
    panic!(
        "a finalizer allocated: {before:?} allocations and bytes before it, {after:?} after; \
         finalization allocates nothing (F4, #785)"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::gc::{DynSlotVisitor, MarkSweepCollector, RootPass, RootProvider};
    use crate::heap::layouts::CoreModel;
    use crate::port::Port;
    use std::path::Path;

    #[derive(Default)]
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

    fn collect(heap: &mut Heap, roots: &[TaggedValue]) {
        crate::heap::gc::Collector::collect(
            &mut MarkSweepCollector::new(),
            heap,
            &[&Roots(roots.to_vec())],
        );
    }

    fn text(fs: &crate::vfs::MemoryFs, path: &str) -> Option<String> {
        fs.get_text_file(Path::new(path))
    }

    /// A file port nothing reaches is queued by the collection that finds it
    /// dead, and a rooted one never is; only file ports register.
    #[test]
    fn a_dead_file_port_is_queued_and_a_rooted_one_is_not() {
        let fs = crate::vfs::MemoryFs::new();
        let mut heap = Heap::new();
        let kept = heap.alloc_port(Port::open_output_file("/kept", &fs).unwrap());
        let dead = Port::open_output_file("/dead", &fs).unwrap();
        dead.write_string("dead").unwrap();
        heap.alloc_port(dead);
        heap.alloc_port(Port::new_output_string());
        assert_eq!(
            heap.handles.finals().counts(),
            (2, 0),
            "the string port is not registered"
        );

        heap.get_port(kept).unwrap().write_string("kept").unwrap();
        collect(&mut heap, &[kept]);
        assert_eq!(heap.handles.finals().counts(), (1, 1));
        assert_eq!(
            heap.port_entries(),
            2,
            "the dead file port's entry waits for the drain"
        );
        heap.finalize_queued();
        assert_eq!(heap.handles.finals().counts(), (1, 0));
        assert_eq!(heap.port_entries(), 1);
        assert_eq!(text(&fs, "/dead").as_deref(), Some("dead"));

        collect(&mut heap, &[kept]);
        assert_eq!(
            heap.handles.finals().counts(),
            (1, 0),
            "a live port is never queued"
        );
        assert_eq!(text(&fs, "/kept"), None, "not written out while it lives");
    }

    /// A port held only as an ephemeron's datum is kept while the key lives,
    /// and queued by the collection that finds the key dead.
    #[test]
    fn a_port_an_ephemeron_holds_is_queued_once_its_key_dies() {
        let fs = crate::vfs::MemoryFs::new();
        let mut heap = Heap::new();
        let datum = Port::open_output_file("/datum", &fs).unwrap();
        datum.write_string("datum").unwrap();
        let port = heap.alloc_port(datum);
        let key = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let ephemeron = heap.alloc_ephemeron(key, port);

        collect(&mut heap, &[ephemeron, key]);
        assert_eq!(
            heap.handles.finals().counts(),
            (1, 0),
            "kept while the key lives"
        );
        collect(&mut heap, &[ephemeron]);
        assert_eq!(
            heap.handles.finals().counts(),
            (0, 1),
            "queued once the key died"
        );
        assert_eq!(text(&fs, "/datum"), None);
        heap.finalize_queued();
        assert_eq!(text(&fs, "/datum").as_deref(), Some("datum"));
    }

    /// After a collection that queues N dead file ports, and before the
    /// drain, L and the external bytes leave out their N buffers: the ports
    /// are still open, but nothing counts them.
    #[test]
    fn a_queued_port_leaves_l_before_the_drain() {
        use crate::heap::FILE_PORT_BYTES;

        let fs = crate::vfs::MemoryFs::new();
        let shared: SharedHeap = crate::new_shared_heap();
        let mut controller = crate::GcController::new(crate::GcMode::On);
        let kept = shared
            .borrow_mut()
            .alloc_port(Port::open_output_file("/kept", &fs).unwrap());
        for i in 0..4 {
            let port = Port::open_output_file(&format!("/dead-{i}"), &fs).unwrap();
            port.write_string("dead").unwrap();
            shared.borrow_mut().alloc_port(port);
        }
        assert_eq!(shared.borrow().external_bytes(), 5 * FILE_PORT_BYTES);
        controller.collect(&mut shared.borrow_mut(), &[&Roots(vec![kept])], false);
        {
            let heap = shared.borrow();
            assert_eq!(heap.external_bytes(), FILE_PORT_BYTES);
            assert!(
                heap.live_bytes() < 2 * FILE_PORT_BYTES,
                "{}",
                heap.live_bytes()
            );
            assert_eq!(heap.open_file_ports(), 1);
            assert_eq!(heap.handles.finals().counts(), (1, 4));
        }
        assert_eq!(
            text(&fs, "/dead-0"),
            None,
            "not written out inside the collection"
        );
        finalize_after_collection(&shared);
        for i in 0..4 {
            assert_eq!(text(&fs, &format!("/dead-{i}")).as_deref(), Some("dead"));
        }
        assert_eq!(shared.borrow().external_bytes(), FILE_PORT_BYTES);
        assert_eq!(shared.borrow().port_entries(), 1);
    }

    /// A dead port another owner keeps is queued and drained like any other,
    /// but keeps its charge, and stays open, until its last `Rc` drops.
    #[test]
    fn a_dead_port_a_host_keeps_stays_open_and_charged() {
        let fs = crate::vfs::MemoryFs::new();
        let mut heap = Heap::new();
        let host = Port::open_output_file("/host", &fs).unwrap();
        heap.alloc_port(Rc::clone(&host));
        collect(&mut heap, &[]);
        heap.finalize_queued();
        assert_eq!((heap.open_file_ports(), heap.port_entries()), (1, 0));
        assert!(host.is_open());
        host.write_string("host").unwrap();
        drop(host);
        assert_eq!(text(&fs, "/host").as_deref(), Some("host"));
        assert_eq!(heap.open_file_ports(), 0);
    }

    /// A port a host gave two objects, whose entries hold its every `Rc`
    /// once the host lets go, leaves L with the collection that finds both
    /// dead, and is written out once, by the drain.
    #[test]
    fn a_port_with_two_dead_objects_leaves_l_with_their_collection() {
        let fs = crate::vfs::MemoryFs::new();
        let mut heap = Heap::new();
        let port = Port::open_output_file("/twice", &fs).unwrap();
        port.write_string("twice").unwrap();
        heap.alloc_port(Rc::clone(&port));
        heap.alloc_port(port);
        collect(&mut heap, &[]);
        assert_eq!((heap.external_bytes(), heap.open_file_ports()), (0, 0));
        assert!(heap.live_bytes() < crate::heap::FILE_PORT_BYTES);
        assert_eq!(text(&fs, "/twice"), None);
        heap.finalize_queued();
        assert_eq!(text(&fs, "/twice").as_deref(), Some("twice"));
        assert_eq!(heap.port_entries(), 0);
    }

    /// The drain answers the queued entries in id order, whatever order they
    /// were queued in.
    #[test]
    fn the_drain_answers_in_id_order() {
        let registry = FinalRegistry::new();
        for (object, id) in [(10, 3), (11, 1), (12, 2), (13, 0)] {
            registry.register(
                TaggedValue::test_word(TaggedValue::object, object),
                FinalKind::Port,
                id,
            );
        }
        let queued = registry.queue_dead(|object, _, _| object.heap_index() == 13);
        assert_eq!(queued.len(), 3);
        let ids: Vec<u32> = registry.drain().into_iter().map(|(_, id)| id).collect();
        assert_eq!(ids, vec![1, 2, 3]);
        assert!(registry.drain().is_empty());
        registry.queue_all();
        assert_eq!(registry.drain(), vec![(FinalKind::Port, 0)]);
    }

    /// Teardown finalizes every entry, live or queued, with the heap's borrow
    /// released; a second teardown finalizes nothing (F5).
    #[test]
    fn teardown_finalizes_every_entry_once() {
        let fs = crate::vfs::MemoryFs::new();
        let shared: SharedHeap = crate::new_shared_heap();
        let kept = {
            let mut heap = shared.borrow_mut();
            let port = Port::open_output_file("/live", &fs).unwrap();
            port.write_string("live").unwrap();
            let kept = heap.alloc_port(port);
            let dead = Port::open_output_file("/queued", &fs).unwrap();
            dead.write_string("queued").unwrap();
            heap.alloc_port(dead);
            kept
        };
        collect(&mut shared.borrow_mut(), &[kept]);
        assert_eq!(shared.borrow().handles.finals().counts(), (1, 1));

        teardown(&shared);
        assert_eq!(text(&fs, "/live").as_deref(), Some("live"));
        assert_eq!(text(&fs, "/queued").as_deref(), Some("queued"));
        let heap = shared.borrow();
        assert_eq!(heap.handles.finals().counts(), (0, 0));
        assert_eq!((heap.port_entries(), heap.open_file_ports()), (0, 0));
        drop(heap);
        teardown(&shared);
        assert_eq!(shared.borrow().handles.finals().counts(), (0, 0));
    }

    /// A heap someone holds a borrow of is not torn down, nor finalized.
    #[test]
    fn teardown_leaves_a_borrowed_heap_alone() {
        let fs = crate::vfs::MemoryFs::new();
        let shared: SharedHeap = crate::new_shared_heap();
        shared
            .borrow_mut()
            .alloc_port(Port::open_output_file("/out", &fs).unwrap());
        let held = shared.borrow();
        teardown(&shared);
        assert_eq!(held.handles.finals().counts(), (1, 0));
        assert_eq!(text(&fs, "/out"), None);
    }

    /// A check build refuses a classification whose dead entry's slot no
    /// longer holds its port: a slot freed, or reused, without its entry
    /// being queued.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "without its entry being queued")]
    fn a_check_build_refuses_an_entry_whose_slot_was_freed() {
        let mut heap = Heap::new();
        // A string port is not registered: its slot is freed with no entry.
        let freed = heap.alloc_port(Port::new_output_string());
        collect(&mut heap, &[]);
        heap.handles.finals().register(freed, FinalKind::Port, 0);
        collect(&mut heap, &[]);
    }

    /// A check build refuses a sweep that frees a port object whose entry is
    /// the registry's but was never registered, so a constructor that forgot
    /// to register panics rather than leaking its descriptor.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "never registered")]
    fn a_check_build_refuses_a_finalized_port_that_was_never_registered() {
        let mut heap = Heap::new();
        let id = heap.handles.ports().insert(Port::new_output_string(), true);
        let object = heap.alloc_object(HeapObjectData::Port(id));
        heap.handles.ports().set_owner(id, object);
        collect(&mut heap, &[]);
    }

    // Host payloads (#987, #988).

    use crate::cont_value::{ContEnv, ContValue};
    use crate::cps_expr::{CpsExpr, CpsExprKind};
    use crate::environment::Environment;
    use crate::heap::host_payloads::SLOT_BYTES;
    use crate::heap::host_payloads::tests::capture;
    use std::rc::Weak;

    /// A capture whose environment is a namespace of its own, held only by
    /// the capture, and a test of whether it has been dropped.
    fn lone_capture(
        shared: &SharedHeap,
    ) -> (Rc<crate::continuation::CpsContinuation>, Weak<Environment>) {
        let env = Rc::new(Environment::with_heap(shared));
        let weak = Rc::downgrade(&env);
        (capture(env, ContEnv::new()), weak)
    }

    /// A dead capture's payload is queued by the collection that finds its
    /// object dead, the sweep drops none of it, and the drain does, under
    /// F4's checks: its namespace's charge given back then, which allocates
    /// nothing.
    #[test]
    fn a_dead_captures_payload_is_dropped_by_the_drain_not_the_sweep() {
        let shared: SharedHeap = crate::new_shared_heap();
        let (k, env) = lone_capture(&shared);
        let weak = Rc::downgrade(&k);
        let (live_k, _) = lone_capture(&shared);
        let kept = {
            let mut heap = shared.borrow_mut();
            heap.alloc_continuation(k);
            heap.alloc_continuation(live_k)
        };
        let namespaces = shared.borrow().namespaces();
        collect(&mut shared.borrow_mut(), &[kept]);
        assert!(weak.upgrade().is_some(), "the sweep dropped the payload");
        assert!(env.upgrade().is_some());
        assert_eq!(shared.borrow().host_payload_counts(), (2, 1));
        assert_eq!(shared.borrow().handles.finals().counts(), (0, 1));
        finalize_after_collection(&shared);
        assert!(weak.upgrade().is_none(), "the drain dropped it");
        assert!(env.upgrade().is_none());
        assert_eq!(shared.borrow().namespaces(), namespaces - 1);
        assert_eq!(shared.borrow().host_payload_counts(), (1, 0));
        assert!(shared.borrow().get_continuation(kept).is_some());
    }

    /// A lambda's shape with no parameters and a body of `()`.
    fn empty_shape() -> Rc<crate::cps_expr::LambdaShape> {
        Rc::new(crate::cps_expr::LambdaShape {
            params: vec![],
            variadic: None,
            cont_param: Rc::from("k"),
            body: CpsExpr::rc(CpsExprKind::Literal(TaggedValue::NULL)),
            binding_scopes: Rc::new(crate::ScopeSet::new()),
        })
    }

    /// A dead closure's payload (#990), as a capture's: queued by the
    /// collection that finds its object dead, dropped by the drain, not the
    /// sweep, its namespace's charge given back then.
    #[test]
    fn a_dead_closures_payload_is_dropped_by_the_drain_not_the_sweep() {
        let shared: SharedHeap = crate::new_shared_heap();
        let env = Rc::new(Environment::with_heap(&shared));
        let env_weak = Rc::downgrade(&env);
        let shape = empty_shape();
        let shape_weak = Rc::downgrade(&shape);
        let (live_k, _) = lone_capture(&shared);
        let kept = {
            let mut heap = shared.borrow_mut();
            heap.alloc_closure(shape, env);
            heap.alloc_continuation(live_k)
        };
        let namespaces = shared.borrow().namespaces();
        collect(&mut shared.borrow_mut(), &[kept]);
        assert!(env_weak.upgrade().is_some(), "the sweep dropped the frame");
        assert!(
            shape_weak.upgrade().is_some(),
            "the sweep dropped the shape"
        );
        assert_eq!(shared.borrow().host_payload_counts(), (2, 1));
        assert_eq!(shared.borrow().handles.finals().counts(), (0, 1));
        finalize_after_collection(&shared);
        assert!(env_weak.upgrade().is_none(), "the drain dropped the frame");
        assert!(shape_weak.upgrade().is_none(), "and the shape");
        assert_eq!(shared.borrow().namespaces(), namespaces - 1);
        assert_eq!(shared.borrow().host_payload_counts(), (1, 0));
    }

    /// F4 over a payload whose frame holds rare tables (#987's acceptance):
    /// a dead capture's namespace, held by it alone, with its rare tables
    /// and a placeholder store holding a placeholder that code linked. The
    /// sweep's pass empties the store of a namespace the collection did not
    /// trace, before anything allocates over the pairs it held, so the drain
    /// drops
    /// an empty store; its drop opens the placeholder list's table and the
    /// namespace gives its charge back, with no access open and nothing
    /// allocated (`finalizing`'s checks), and the heap's external bytes fall
    /// by everything the namespace and its store charged.
    #[test]
    fn the_drain_drops_a_payload_whose_namespace_holds_rare_tables() {
        let shared: SharedHeap = crate::new_shared_heap();
        let external = shared.borrow().external_bytes();
        let (k, env) = lone_capture(&shared);
        {
            let ns = env.upgrade().unwrap();
            ns.define(&shared, "x", TaggedValue::fixnum(1));
            ns.link_record(&shared, "later").expect("a placeholder");
            assert_eq!(
                ns.weak_entries().map(|store| store.counted()),
                Some((1, 1)),
                "a placeholder store holding the placeholder"
            );
        }
        let weak = Rc::downgrade(&k);
        shared.borrow_mut().alloc_continuation(k);
        let namespaces = shared.borrow().namespaces();
        collect(&mut shared.borrow_mut(), &[]);
        {
            let ns = env.upgrade().expect("the sweep dropped the payload");
            assert_eq!(
                ns.weak_entries().map(|store| store.counted()),
                Some((0, 0)),
                "the sweep's pass emptied the untraced namespace's store"
            );
        }
        finalize_after_collection(&shared);
        assert!(weak.upgrade().is_none(), "the drain dropped it");
        assert!(env.upgrade().is_none());
        let heap = shared.borrow();
        assert_eq!(heap.namespaces(), namespaces - 1);
        assert_eq!(heap.host_payload_counts(), (0, 0));
        assert_eq!(
            heap.external_bytes() - heap.host_payload_bytes(),
            external,
            "everything but the room the slab keeps for the next interval (#990)"
        );
    }

    /// A namespace of `shared`'s with `bindings` bindings.
    fn namespace_with(shared: &SharedHeap, bindings: i64) -> Rc<Environment> {
        let ns = Rc::new(Environment::with_heap(shared));
        for i in 0..bindings {
            ns.define(shared, format!("binding-{i}"), TaggedValue::fixnum(i));
        }
        ns
    }

    /// The heap's external bytes less the slab's own charge, which the
    /// specifiers' entries grow (#990).
    fn external_less_slab(shared: &SharedHeap) -> usize {
        let heap = shared.borrow();
        heap.external_bytes() - heap.host_payload_bytes()
    }

    /// The specifier twin of the capture's rare-tables test (#992, D4): a
    /// dead specifier's namespace, held by it alone, with a placeholder
    /// store holding a placeholder. Classification gives its
    /// `NamespaceCharge` up, and the sweep's pass empties its store, but
    /// the namespace is not dropped in the sweep: the store stays listed,
    /// emptied, which `check_swept` walks inside the collection, until the
    /// drain drops the namespace under F4, and its handle takes the store
    /// off the list.
    #[test]
    fn the_drain_drops_a_specifiers_namespace_that_holds_rare_tables() {
        let shared: SharedHeap = crate::new_shared_heap();
        let external = shared.borrow().external_bytes();
        let ns = Rc::new(Environment::with_heap(&shared));
        ns.define(&shared, "x", TaggedValue::fixnum(1));
        ns.link_record(&shared, "later").expect("a placeholder");
        assert_eq!(
            ns.weak_entries().map(|store| store.counted()),
            Some((1, 1)),
            "a placeholder store holding the placeholder"
        );
        let store_id = ns.env_id();
        let env = Rc::downgrade(&ns);
        shared.borrow_mut().alloc_environment_specifier(ns, false);
        let namespaces = shared.borrow().namespaces();
        collect(&mut shared.borrow_mut(), &[]);
        {
            let ns = env.upgrade().expect("the sweep dropped the namespace");
            assert_eq!(
                ns.weak_entries().map(|store| store.counted()),
                Some((0, 0)),
                "the sweep's pass emptied the untraced namespace's store"
            );
            assert_eq!(ns.charged_bytes(), Some(0), "its charge given up");
            // What the emptied store still charges, its buffer's room, is
            // all the namespace leaves in the external bytes until the drain.
            let residual = ns.weak_entries().unwrap().charged();
            assert_eq!(external_less_slab(&shared), external + residual);
        }
        {
            let heap = shared.borrow();
            assert!(heap.handles.placeholders().holds(store_id), "still listed");
            assert_eq!(heap.namespaces(), namespaces - 1);
        }
        finalize_after_collection(&shared);
        assert!(env.upgrade().is_none(), "the drain dropped it");
        let heap = shared.borrow();
        assert!(!heap.handles.placeholders().holds(store_id), "off the list");
        assert_eq!(heap.namespaces(), namespaces - 1);
        assert_eq!(heap.host_payload_counts(), (0, 0));
        assert_eq!(heap.external_bytes() - heap.host_payload_bytes(), external);
    }

    /// Ruling 6 (iv) on #782 (#992), the "only when": a dead specifier over
    /// a namespace a live closure keeps gives nothing up, at classification
    /// or in the drain, and the namespace, alive, is charged its growth.
    #[test]
    fn a_specifier_whose_namespace_a_live_closure_keeps_gives_nothing_up() {
        let shared: SharedHeap = crate::new_shared_heap();
        let base = external_less_slab(&shared);
        let ns = namespace_with(&shared, 10);
        let charge = ns.charged_bytes().unwrap();
        let weak = Rc::downgrade(&ns);
        let kept = {
            let mut heap = shared.borrow_mut();
            let closure = heap.alloc_closure(empty_shape(), Rc::clone(&ns));
            heap.alloc_environment_specifier(ns, false);
            closure
        };
        let namespaces = shared.borrow().namespaces();
        collect(&mut shared.borrow_mut(), &[kept]);
        assert_eq!(external_less_slab(&shared), base + charge);
        assert_eq!(shared.borrow().namespaces(), namespaces);
        finalize_after_collection(&shared);
        let ns = weak.upgrade().expect("the live closure keeps it");
        assert_eq!(external_less_slab(&shared), base + charge);
        assert_eq!(shared.borrow().namespaces(), namespaces);
        for i in 0..50 {
            ns.define(&shared, format!("more-{i}"), TaggedValue::fixnum(i));
        }
        assert!(ns.charged_bytes().unwrap() > charge);
        assert_eq!(
            external_less_slab(&shared),
            base + ns.charged_bytes().unwrap()
        );
    }

    /// A dead specifier and a dead closure over one namespace: the queued
    /// entries hold every `Rc` of it between them, counted across the two
    /// kinds, so classification gives its charge up (#992).
    #[test]
    fn a_dead_specifier_and_a_dead_closure_over_one_namespace_give_its_charge_up_at_classification()
    {
        let shared: SharedHeap = crate::new_shared_heap();
        let base = external_less_slab(&shared);
        let ns = namespace_with(&shared, 10);
        let weak = Rc::downgrade(&ns);
        {
            let mut heap = shared.borrow_mut();
            heap.alloc_closure(empty_shape(), Rc::clone(&ns));
            heap.alloc_environment_specifier(ns, false);
        }
        let namespaces = shared.borrow().namespaces();
        collect(&mut shared.borrow_mut(), &[]);
        assert_eq!(external_less_slab(&shared), base);
        assert_eq!(shared.borrow().namespaces(), namespaces - 1);
        assert!(weak.upgrade().is_some(), "dropped in the sweep (D4)");
        finalize_after_collection(&shared);
        assert!(weak.upgrade().is_none());
        assert_eq!(external_less_slab(&shared), base);
        assert_eq!(shared.borrow().namespaces(), namespaces - 1);
    }

    /// Two dead specifiers over one namespace: counted per namespace, so
    /// its charge is given up at classification, and once (#992).
    #[test]
    fn two_dead_specifiers_over_one_namespace_give_its_charge_up_once() {
        let shared: SharedHeap = crate::new_shared_heap();
        let base = external_less_slab(&shared);
        let ns = namespace_with(&shared, 10);
        {
            let mut heap = shared.borrow_mut();
            heap.alloc_environment_specifier(Rc::clone(&ns), false);
            heap.alloc_environment_specifier(ns, true);
        }
        let namespaces = shared.borrow().namespaces();
        collect(&mut shared.borrow_mut(), &[]);
        assert_eq!(external_less_slab(&shared), base);
        assert_eq!(shared.borrow().namespaces(), namespaces - 1);
        finalize_after_collection(&shared);
        assert_eq!(external_less_slab(&shared), base);
        assert_eq!(shared.borrow().namespaces(), namespaces - 1);
    }

    /// The lopsided case the count leaves conservative (#992): a namespace
    /// whose specifier went in an earlier drain while a live closure kept
    /// it, and whose last holder is that closure, now dead. No specifier's
    /// entry is queued, so classification does not look and the charge
    /// stays in the sweep's figures; the drain drops the namespace and
    /// gives it back, once.
    #[test]
    fn a_namespace_only_dead_closures_hold_gives_its_charge_back_in_the_drain() {
        let shared: SharedHeap = crate::new_shared_heap();
        let base = external_less_slab(&shared);
        let ns = namespace_with(&shared, 10);
        let charge = ns.charged_bytes().unwrap();
        let weak = Rc::downgrade(&ns);
        let closure = {
            let mut heap = shared.borrow_mut();
            let closure = heap.alloc_closure(empty_shape(), Rc::clone(&ns));
            heap.alloc_environment_specifier(ns, false);
            closure
        };
        let namespaces = shared.borrow().namespaces();
        // The specifier dies while the closure lives: nothing is given up.
        collect(&mut shared.borrow_mut(), &[closure]);
        finalize_after_collection(&shared);
        assert_eq!(shared.borrow().host_payload_counts(), (1, 0));
        assert_eq!(external_less_slab(&shared), base + charge);
        assert_eq!(shared.borrow().namespaces(), namespaces);
        // Then the closure dies, the namespace's only holder.
        collect(&mut shared.borrow_mut(), &[]);
        assert!(weak.upgrade().is_some(), "dropped in the sweep (D4)");
        assert_eq!(
            external_less_slab(&shared),
            base + charge,
            "no specifier queued: classification gave nothing up"
        );
        assert_eq!(shared.borrow().namespaces(), namespaces);
        finalize_after_collection(&shared);
        assert!(weak.upgrade().is_none(), "the drain dropped it");
        assert_eq!(external_less_slab(&shared), base);
        assert_eq!(shared.borrow().namespaces(), namespaces - 1);
    }

    /// The core half of the VM's code-release case (#992): a test-held
    /// `Rc` stands for a released unit's link table. Whichever lets the
    /// namespace go last, the drain or the holder, its charge leaves once:
    /// (a) a holder dropped after the drain keeps the charge through both,
    /// and its drop gives it back; (b) a holder dropped before the
    /// collection leaves the specifier the last holder, and classification
    /// gives it up, and the drain nothing more.
    #[test]
    fn a_namespace_another_holder_keeps_is_given_back_once_whichever_lets_go_last() {
        // (a)
        let shared: SharedHeap = crate::new_shared_heap();
        let base = external_less_slab(&shared);
        let ns = namespace_with(&shared, 10);
        let charge = ns.charged_bytes().unwrap();
        let holder = Rc::clone(&ns);
        shared.borrow_mut().alloc_environment_specifier(ns, false);
        let namespaces = shared.borrow().namespaces();
        collect(&mut shared.borrow_mut(), &[]);
        assert_eq!(external_less_slab(&shared), base + charge);
        assert_eq!(shared.borrow().namespaces(), namespaces);
        finalize_after_collection(&shared);
        assert_eq!(external_less_slab(&shared), base + charge);
        assert_eq!(shared.borrow().namespaces(), namespaces);
        drop(holder);
        assert_eq!(external_less_slab(&shared), base);
        assert_eq!(shared.borrow().namespaces(), namespaces - 1);

        // (b)
        let shared: SharedHeap = crate::new_shared_heap();
        let base = external_less_slab(&shared);
        let ns = namespace_with(&shared, 10);
        let holder = Rc::clone(&ns);
        shared.borrow_mut().alloc_environment_specifier(ns, false);
        let namespaces = shared.borrow().namespaces();
        drop(holder);
        collect(&mut shared.borrow_mut(), &[]);
        assert_eq!(external_less_slab(&shared), base);
        assert_eq!(shared.borrow().namespaces(), namespaces - 1);
        finalize_after_collection(&shared);
        assert_eq!(external_less_slab(&shared), base);
        assert_eq!(shared.borrow().namespaces(), namespaces - 1);
    }

    /// The drain takes ports and payloads out together, in one drain: the
    /// port's file is written out, and the capture's and the closure's
    /// namespaces dropped. (Their `(id, kind)` order is the `debug_assert`
    /// inside `finalize`'s.)
    #[test]
    fn the_drain_takes_ports_and_payloads_together() {
        let fs = crate::vfs::MemoryFs::new();
        let shared: SharedHeap = crate::new_shared_heap();
        let (k, env) = lone_capture(&shared);
        let closure_env = Rc::new(Environment::with_heap(&shared));
        let closure_weak = Rc::downgrade(&closure_env);
        let spec_env = Rc::new(Environment::with_heap(&shared));
        let spec_weak = Rc::downgrade(&spec_env);
        let namespaces = shared.borrow().namespaces();
        {
            let mut heap = shared.borrow_mut();
            heap.alloc_closure(empty_shape(), closure_env);
            let port = Port::open_output_file("/both", &fs).unwrap();
            port.write_string("both").unwrap();
            heap.alloc_port(port);
            heap.alloc_continuation(k);
            heap.alloc_environment_specifier(spec_env, false);
        }
        collect(&mut shared.borrow_mut(), &[]);
        assert_eq!(shared.borrow().handles.finals().counts(), (0, 4));
        // The specifier's namespace, its queued entry's alone, gave its
        // charge up at classification (#992); the closure's and the
        // capture's, no specifier's, keep theirs until the drain.
        assert_eq!(shared.borrow().namespaces(), namespaces - 1);
        finalize_after_collection(&shared);
        assert_eq!(text(&fs, "/both").as_deref(), Some("both"));
        assert!(env.upgrade().is_none());
        assert!(closure_weak.upgrade().is_none());
        assert!(spec_weak.upgrade().is_none());
        assert_eq!(shared.borrow().namespaces(), namespaces - 3);
        assert_eq!(shared.borrow().handles.finals().counts(), (0, 0));
    }

    /// Teardown drains every payload, live or queued, once the borrow is
    /// released, and the slab gives its charge back.
    #[test]
    fn teardown_drains_every_payload() {
        let shared: SharedHeap = crate::new_shared_heap();
        let (live, live_env) = lone_capture(&shared);
        let (dead, dead_env) = lone_capture(&shared);
        let closure_env = Rc::new(Environment::with_heap(&shared));
        let closure_weak = Rc::downgrade(&closure_env);
        let spec_env = Rc::new(Environment::with_heap(&shared));
        let spec_weak = Rc::downgrade(&spec_env);
        let namespaces = shared.borrow().namespaces();
        let kept = {
            let mut heap = shared.borrow_mut();
            heap.alloc_continuation(dead);
            let closure = heap.alloc_closure(empty_shape(), closure_env);
            let spec = heap.alloc_environment_specifier(spec_env, false);
            [heap.alloc_continuation(live), closure, spec]
        };
        collect(&mut shared.borrow_mut(), &kept);
        assert_eq!(shared.borrow().host_payload_counts(), (4, 1));
        teardown(&shared);
        assert!(live_env.upgrade().is_none());
        assert!(dead_env.upgrade().is_none());
        assert!(closure_weak.upgrade().is_none(), "a live closure's frame");
        assert!(
            spec_weak.upgrade().is_none(),
            "a live specifier's namespace"
        );
        // Teardown classifies nothing: each namespace gave its charge back
        // at its drop, in teardown's drain, once (#992).
        assert_eq!(shared.borrow().namespaces(), namespaces - 4);
        let heap = shared.borrow();
        assert_eq!(heap.host_payload_counts(), (0, 0));
        assert_eq!(heap.host_payload_bytes(), 0);
        assert_eq!(heap.handles.finals().counts(), (0, 0));
    }

    /// A burst: a million captures die, and a collection and its drain run.
    /// The slab keeps the room the burst's interval spanned, and the next
    /// collection, whose interval registered nothing, gives it all back
    /// (#990).
    #[test]
    fn a_burst_of_dead_payloads_gives_the_slabs_charge_back() {
        let shared: SharedHeap = crate::new_shared_heap();
        let (k, _) = lone_capture(&shared);
        {
            let mut heap = shared.borrow_mut();
            for _ in 0..1_000_000 {
                heap.alloc_continuation(Rc::clone(&k));
            }
        }
        let burst = shared.borrow().host_payload_bytes();
        assert!(burst >= 1_000_000 * 16, "{burst}");
        let external = shared.borrow().external_bytes();
        collect(&mut shared.borrow_mut(), &[]);
        finalize_after_collection(&shared);
        {
            let heap = shared.borrow();
            assert_eq!(heap.host_payload_counts(), (0, 0));
            assert_eq!(
                heap.host_payload_bytes(),
                burst,
                "the interval's room is kept"
            );
            assert_eq!(heap.external_bytes(), external);
        }
        collect(&mut shared.borrow_mut(), &[]);
        finalize_after_collection(&shared);
        let heap = shared.borrow();
        assert_eq!(heap.host_payload_bytes(), 0);
        assert_eq!(heap.external_bytes(), external - burst);
    }

    /// A churn of payloads that die each interval, as a tree-walker loop's
    /// closures do (#990): the first interval grows the slab, and the next
    /// ones find their room kept, so they charge nothing more, and the
    /// collections reclaim what the loop allocated rather than a regrowth
    /// at every interval.
    #[test]
    fn a_churn_of_dead_payloads_charges_the_slabs_growth_once() {
        let shared: SharedHeap = crate::new_shared_heap();
        let env = Rc::new(Environment::with_heap(&shared));
        let interval = |shared: &SharedHeap| {
            {
                let mut heap = shared.borrow_mut();
                for _ in 0..10_000 {
                    heap.alloc_closure(empty_shape(), Rc::clone(&env));
                }
            }
            collect(&mut shared.borrow_mut(), &[]);
            finalize_after_collection(shared);
        };
        interval(&shared);
        let room = shared.borrow().host_payload_bytes();
        assert!(room >= 10_000 * SLOT_BYTES, "{room}");
        let allocated = shared.borrow().bytes_allocated();
        let reclaimed = shared.borrow().bytes_reclaimed();
        for _ in 0..5 {
            interval(&shared);
        }
        let heap = shared.borrow();
        assert_eq!(heap.host_payload_bytes(), room, "the room is kept");
        assert_eq!(
            heap.bytes_allocated() - allocated,
            heap.bytes_reclaimed() - reclaimed,
            "every byte the later intervals allocated was reclaimed"
        );
    }

    /// F4 over a payload whose drop runs out of stack (#725): a capture
    /// whose continuation chain is 300,000 levels deep, as a program's
    /// recursion builds it, dropped by the drain on a test thread's stack.
    /// Its chain goes to `drop_deep`, and the drain allocates nothing on the
    /// heap and reaches no poll.
    #[test]
    fn the_drain_drops_a_recursion_deep_payload_under_f4() {
        let shared: SharedHeap = crate::new_shared_heap();
        let global = Rc::new(Environment::with_heap(&shared));
        let frame = Rc::new(Environment::for_temporaries(Rc::clone(&global)));
        let mut chain = ContEnv::new();
        for _ in 0..300_000 {
            let cont = ContValue::Local {
                param: Rc::from("v"),
                body: Rc::new(CpsExpr::new(CpsExprKind::ContRef("k".into()))),
                env: Rc::clone(&frame),
                cont_env: chain.clone(),
            };
            chain = ContEnv::new().insert(Rc::from("k"), cont);
        }
        let k = capture(Rc::clone(&frame), chain);
        let weak = Rc::downgrade(&k);
        drop(frame);
        shared.borrow_mut().alloc_continuation(k);
        collect(&mut shared.borrow_mut(), &[]);
        assert!(weak.upgrade().is_some(), "the sweep dropped the chain");
        finalize_after_collection(&shared);
        assert!(weak.upgrade().is_none());
        assert_eq!(shared.borrow().host_payload_counts(), (0, 0));
    }
}
