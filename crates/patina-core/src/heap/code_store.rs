//! The `CodeStore`: the bodies of a heap's VM code descriptors (#942;
//! `PRD/GC_PRD.md` §6 and §9.7, the representation 4e.2's spike chose).
//!
//! A descriptor (`HeapObjectData::VmCode`) is a heap object: frames,
//! closures and the machine's roots name it by an ordinary reference, and it
//! holds and traces its constants. Its body — the instructions, the maps,
//! the link table — is a VM type core cannot name, and lives here, one entry
//! a descriptor, as an `Rc<dyn Any>` the VM made. The descriptor holds the
//! number of its entry and the body's address (`CodeEntry`), which the VM
//! reads on every switch of code with no access to this table: the address
//! holds while the entry does.
//!
//! **An entry is let go once.** The store refers to descriptors weakly, as
//! the `PortTable` refers to port objects (`heap/port_table.rs`): each entry
//! keeps the word of its owner, never traced, and the body leaves it by one
//! of two paths, whichever comes first:
//! - the sweep's pass, as it starts and while the mark bits are complete,
//!   frees every entry whose owner is unmarked ([`CodeStore::take_dead`]),
//!   before the object arena's sweep frees, or any allocation reuses, the
//!   owner's slot. Its body is not dropped in the sweep: it moves to a
//!   pending list, which the VM drains after the collection
//!   ([`CodeStore::drain_dead`]), with no heap borrow and no table access
//!   open, so that a body's drop, which may drop a namespace through its
//!   link table, runs where any drop may;
//! - or the VM releases it before its owner dies ([`CodeStore::release`],
//!   through `Heap::release_vm_code`): its eager release of a unit whose
//!   form has finished and that no frame, captured continuation or live
//!   closure can run again (#338), which the 2,000-form tests of
//!   `finished_forms_release_code.rs` require with no collection. The owner
//!   is left holding no entry, and the sweep that frees it later finds
//!   nothing of its here.
//!
//! Either path frees the entry, and the other then finds it free or owned by
//! another descriptor, and takes nothing: no body is let go twice. A check
//! build checks that every dead descriptor the arena sweep freed owns no
//! entry ([`CodeStore::check_swept`]).
//!
//! Until 4e.3 (#943) the VM's code store holds each loaded body by `Rc` as
//! well, and the frames that run it a reference a run (`FrameStack`): a body
//! whose entry is let go lives on until those go, and its address with it,
//! so that a pointer held to it outlives neither.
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
    /// finds a dead descriptor's entry by its mark bit, and a release
    /// checks it was asked by the entry's owner. `DEAD_SLOT` for a free
    /// entry. Compared, never traced: a trace through it would keep every
    /// descriptor alive.
    owners: Vec<TaggedValue>,
    /// The free entries, reused before the list grows. An entry is freed by
    /// the pass, which runs before its owner's slot can be reused, or by a
    /// release, which leaves its owner holding no entry; so no descriptor
    /// names a free entry, or an entry another owns.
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
            Some(index) => {
                entries.bodies[index as usize] = Some(body);
                index
            }
            None => {
                // Below `CodeEntry::RELEASED`'s number, which no entry has.
                let index = u32::try_from(entries.bodies.len())
                    .ok()
                    .filter(|&index| index != u32::MAX)
                    .expect("more than 2^32 - 1 code descriptors");
                entries.bodies.push(Some(body));
                entries.owners.push(TaggedValue::DEAD_SLOT);
                index
            }
        })
    }

    /// Record `owner`, the word of the descriptor naming entry `index`.
    pub(crate) fn set_owner(&self, index: u32, owner: TaggedValue) {
        self.entries
            .with_mut(|entries| entries.owners[index as usize] = owner);
    }

    /// Whether entry `index` holds a `T` at `body` for `owner`: a check
    /// build's test of a descriptor's word, address and body type.
    pub(crate) fn holds<T: Any>(&self, index: u32, owner: TaggedValue, body: usize) -> bool {
        self.entries.with(|entries| {
            entries.owners.get(index as usize) == Some(&owner)
                && entries.bodies[index as usize]
                    .as_ref()
                    .is_some_and(|entry| {
                        Rc::as_ptr(entry) as *const () as usize == body && (**entry).is::<T>()
                    })
        })
    }

    /// The VM's release of entry `index` before its owner dies: the body,
    /// taken out and answered for the caller to drop once the access has
    /// ended, and the entry freed. `None`, and nothing changed, unless
    /// `owner` owns the entry and its body is at `body`.
    pub(crate) fn release(
        &self,
        index: u32,
        owner: TaggedValue,
        body: *const (),
    ) -> Option<Rc<dyn Any>> {
        self.entries.with_mut(|entries| {
            let i = index as usize;
            let held = entries.owners.get(i) == Some(&owner)
                && entries.bodies[i]
                    .as_ref()
                    .is_some_and(|entry| std::ptr::addr_eq(Rc::as_ptr(entry), body));
            if !held {
                return None;
            }
            entries.owners[i] = TaggedValue::DEAD_SLOT;
            entries.free.push(index);
            entries.bodies[i].take()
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

    /// A check build's part of the sweep: no entry is owned by any of
    /// `dead`, the object slots and entries of the descriptors the object
    /// arena's sweep freed, which the pass that starts the sweep, or an
    /// earlier release, made so. A released descriptor names no entry.
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check", test)),
        expect(dead_code, reason = "a check build's part of the sweep")
    )]
    pub(crate) fn check_swept(&self, dead: &[(u32, u32)]) {
        self.entries.with(|entries| {
            for &(object, index) in dead {
                if index == u32::MAX {
                    continue;
                }
                let owner = entries.owners[index as usize];
                if owner != TaggedValue::DEAD_SLOT && owner.heap_index() == object {
                    dead_entry_kept(index);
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
fn dead_entry_kept(index: u32) -> ! {
    panic!(
        "GC check: the descriptor of code entry {index} was freed, and its entry kept: \
         the store's pass did not take it out, and the descriptor's address dangles"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Body(#[allow(dead_code)] u32);

    fn address(body: &Rc<dyn Any>) -> *const () {
        Rc::as_ptr(body) as *const ()
    }

    #[test]
    fn a_dead_owners_body_waits_for_the_drain() {
        let store = CodeStore::new();
        let body: Rc<dyn Any> = Rc::new(Body(1));
        let weak = Rc::downgrade(&body);
        let index = store.insert(body);
        store.set_owner(index, TaggedValue::object(5));
        assert_eq!(store.take_dead(|object| object == 5), 0, "a live owner");
        assert_eq!(store.take_dead(|_| false), 1, "a dead owner");
        assert!(weak.upgrade().is_some(), "the pass dropped nothing");
        assert_eq!(store.counts(), (0, 1));
        let dead = store.drain_dead();
        assert_eq!(dead.len(), 1);
        drop(dead);
        assert!(weak.upgrade().is_none(), "the drain's caller dropped it");
        assert_eq!(store.insert(Rc::new(Body(2))), index, "the entry reused");
    }

    /// A release takes the body once, for its owner alone, and the pass
    /// that finds the owner dead afterwards takes nothing.
    #[test]
    fn a_released_body_leaves_nothing_for_the_pass() {
        let store = CodeStore::new();
        let body: Rc<dyn Any> = Rc::new(Body(1));
        let at = address(&body);
        let index = store.insert(body);
        let owner = TaggedValue::object(5);
        store.set_owner(index, owner);
        assert!(
            store.release(index, TaggedValue::object(6), at).is_none(),
            "not its owner"
        );
        let other: Rc<dyn Any> = Rc::new(Body(9));
        assert!(
            store.release(index, owner, address(&other)).is_none(),
            "not its body"
        );
        let taken = store
            .release(index, owner, at)
            .expect("its owner's release");
        assert_eq!(address(&taken), at);
        assert!(store.release(index, owner, at).is_none(), "taken once");
        assert_eq!(store.take_dead(|_| false), 0, "nothing left for the pass");
        assert_eq!(store.counts(), (0, 0));
        store.check_swept(&[(5, index)]);
    }

    /// The pass first: a release that comes after it finds the entry free,
    /// or owned by the descriptor that took it since, and takes nothing.
    #[test]
    fn a_release_after_the_pass_takes_nothing() {
        let store = CodeStore::new();
        let body: Rc<dyn Any> = Rc::new(Body(1));
        let at = address(&body);
        let index = store.insert(body);
        let owner = TaggedValue::object(5);
        store.set_owner(index, owner);
        assert_eq!(store.take_dead(|_| false), 1);
        assert!(
            store.release(index, owner, at).is_none(),
            "the entry is free"
        );
        let next = store.insert(Rc::new(Body(2)));
        assert_eq!(next, index, "the entry reused");
        store.set_owner(next, TaggedValue::object(7));
        assert!(store.release(index, owner, at).is_none(), "another owns it");
        assert_eq!(store.drain_dead().len(), 1, "the pass's body, once");
    }

    #[test]
    #[should_panic(expected = "GC check: the descriptor of code entry")]
    fn check_swept_refuses_a_kept_entry() {
        let store = CodeStore::new();
        let index = store.insert(Rc::new(Body(1)));
        store.set_owner(index, TaggedValue::object(5));
        store.check_swept(&[(5, index)]);
    }
}
