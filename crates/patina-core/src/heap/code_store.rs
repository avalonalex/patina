//! The `CodeStore`: the bodies of a heap's VM code descriptors (#942's spike,
//! representation (ii); `PRD/GC_PRD.md` §6 and §9.7).
//!
//! A descriptor (`HeapObjectData::VmCode`) is a heap object: frames,
//! closures and the machine's roots name it by an ordinary reference, and it
//! holds and traces its constants. Its body — the instructions, the maps,
//! the link table — is a VM type core cannot name, and lives here, one entry
//! a descriptor, as an `Rc<dyn Any>` the VM made. The descriptor holds the
//! number of its entry and the body's address, which the VM reads on every
//! switch of code with no access to this table: the address holds while the
//! entry does.
//!
//! The store refers to descriptors weakly, as the `PortTable` refers to port
//! objects (`heap/port_table.rs`): each entry keeps the word of its owner,
//! and the sweep's pass, as it starts and while the mark bits are complete,
//! frees every entry whose owner is unmarked ([`CodeStore::take_dead`]) —
//! before the object arena's sweep frees, or any allocation reuses, the
//! owner's slot. A freed entry's body is not dropped in the sweep: it moves
//! to a pending list, which the VM drains after the collection
//! ([`CodeStore::drain_dead`]), with no heap borrow and no table access
//! open, so that a body's drop, which may drop a namespace through its link
//! table, runs where any drop may. A check build checks that every dead
//! descriptor the arena sweep freed had its entry taken out
//! ([`CodeStore::check_swept`]).
//!
//! The heap keeps one store for its life, on its `HandleTable`, by `Rc`;
//! teardown carries it over to the handle table it starts, and its sweep,
//! which marks nothing, moves every body to the pending list, which
//! `heap::teardown` drains once the heap's borrow is released.

use std::any::Any;
use std::rc::Rc;

use super::table::HeapTable;
use crate::tagged_value::TaggedValue;

/// One heap's VM code bodies. See the [module docs](self).
pub(crate) struct CodeStore {
    entries: HeapTable<Entries>,
}

#[derive(Default)]
struct Entries {
    /// Each descriptor's body, and the free entries between them.
    bodies: Vec<Option<Rc<dyn Any>>>,
    /// The word each entry's descriptor was allocated as: the sweep's pass
    /// finds a dead descriptor's entry by its mark bit. `DEAD_SLOT` for a
    /// free entry. Compared by its bits, never traced: a trace through it
    /// would keep every descriptor alive.
    owners: Vec<TaggedValue>,
    /// The free entries, reused before the list grows. An entry is freed
    /// only by the pass, which runs before the owner's slot can be reused,
    /// so no live descriptor names a free entry.
    free: Vec<u32>,
    /// The bodies of the descriptors the collections since the last drain
    /// found dead, for the VM to drop after the collection.
    pending: Vec<Rc<dyn Any>>,
}

impl CodeStore {
    pub(crate) fn new() -> Rc<Self> {
        Rc::new(Self {
            entries: HeapTable::new(Entries::default()),
        })
    }

    /// An entry for `body`, which the descriptor about to be allocated
    /// names; its owner is recorded by [`Self::set_owner`] once it is.
    pub(crate) fn insert(&self, body: Rc<dyn Any>) -> u32 {
        self.entries.with_mut(|entries| match entries.free.pop() {
            Some(slot) => {
                entries.bodies[slot as usize] = Some(body);
                slot
            }
            None => {
                let slot =
                    u32::try_from(entries.bodies.len()).expect("more than 2^32 code descriptors");
                entries.bodies.push(Some(body));
                entries.owners.push(TaggedValue::DEAD_SLOT);
                slot
            }
        })
    }

    /// Record `owner`, the word of the descriptor naming entry `slot`.
    pub(crate) fn set_owner(&self, slot: u32, owner: TaggedValue) {
        self.entries
            .with_mut(|entries| entries.owners[slot as usize] = owner);
    }

    /// Whether entry `slot` holds a `T` at `body` for `owner`: a check
    /// build's test of a descriptor's word, address and body type.
    pub(crate) fn holds<T: Any>(&self, slot: u32, owner: TaggedValue, body: usize) -> bool {
        self.entries.with(|entries| {
            entries.owners.get(slot as usize) == Some(&owner)
                && entries.bodies[slot as usize].as_ref().is_some_and(|entry| {
                    Rc::as_ptr(entry) as *const () as usize == body && (**entry).is::<T>()
                })
        })
    }

    /// The sweep's pass, as it starts, while the mark bits are complete:
    /// free every entry whose owner `live` says is dead, asked the owner's
    /// object slot index, and move its body to the pending list. Nothing is
    /// dropped here. Answers how many entries it freed.
    pub(crate) fn take_dead(&self, mut live: impl FnMut(u32) -> bool) -> usize {
        self.entries.with_mut(|entries| {
            let Entries {
                bodies,
                owners,
                free,
                pending,
            } = entries;
            let before = pending.len();
            for (index, (body, owner)) in bodies.iter_mut().zip(owners.iter_mut()).enumerate() {
                if body.is_some() && !live(owner.heap_index()) {
                    pending.extend(body.take());
                    free.push(index as u32);
                    *owner = TaggedValue::DEAD_SLOT;
                }
            }
            pending.len() - before
        })
    }

    /// The bodies of the descriptors found dead since the last drain, taken
    /// out for the caller to drop once the access has ended.
    pub(crate) fn drain_dead(&self) -> Vec<Rc<dyn Any>> {
        self.entries
            .with_mut(|entries| std::mem::take(&mut entries.pending))
    }

    /// A check build's part of the sweep: each of `slots`, the entries of
    /// the descriptors the object arena's sweep freed, is free already,
    /// which the pass that starts the sweep made it.
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check", test)),
        expect(dead_code, reason = "a check build's part of the sweep")
    )]
    pub(crate) fn check_swept(&self, slots: &[u32]) {
        self.entries.with(|entries| {
            for &slot in slots {
                if entries.bodies[slot as usize].is_some() {
                    dead_entry_kept(slot);
                }
            }
        })
    }

    /// The entries in use, and the bodies waiting for a drain.
    pub(crate) fn counts(&self) -> (usize, usize) {
        self.entries.with(|entries| {
            (
                entries.bodies.len() - entries.free.len(),
                entries.pending.len(),
            )
        })
    }
}

#[cold]
#[inline(never)]
fn dead_entry_kept(slot: u32) -> ! {
    panic!(
        "GC check: the descriptor of code entry {slot} was freed, and its entry kept: \
         the store's pass did not take it out, and the descriptor's address dangles"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Body(#[allow(dead_code)] u32);

    #[test]
    fn a_dead_owners_body_waits_for_the_drain() {
        let store = CodeStore::new();
        let body: Rc<dyn Any> = Rc::new(Body(1));
        let weak = Rc::downgrade(&body);
        let slot = store.insert(body);
        store.set_owner(slot, TaggedValue::object(5));
        assert_eq!(store.take_dead(|object| object == 5), 0, "a live owner");
        assert_eq!(store.take_dead(|_| false), 1, "a dead owner");
        assert!(weak.upgrade().is_some(), "the pass dropped nothing");
        assert_eq!(store.counts(), (0, 1));
        let dead = store.drain_dead();
        assert_eq!(dead.len(), 1);
        drop(dead);
        assert!(weak.upgrade().is_none(), "the drain's caller dropped it");
        assert_eq!(store.insert(Rc::new(Body(2))), slot, "the entry reused");
    }

    #[test]
    #[should_panic(expected = "GC check: the descriptor of code entry")]
    fn check_swept_refuses_a_kept_entry() {
        let store = CodeStore::new();
        let slot = store.insert(Rc::new(Body(1)));
        store.set_owner(slot, TaggedValue::object(5));
        store.check_swept(&[slot]);
    }
}
