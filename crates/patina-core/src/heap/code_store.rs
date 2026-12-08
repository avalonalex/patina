//! The `CodeStore`: the bodies of a heap's VM code descriptors (#942;
//! `PRD/GC_PRD.md` §6 and §9.7, the representation 4e.2's spike chose).
//!
//! A descriptor (`HeapObjectData::VmCode`) is a heap object: frames,
//! closures and the machine's roots name it by an ordinary reference, and it
//! holds and traces its constants and its unit's link table. Its body — the
//! instructions, the maps — is a VM type core cannot name, and lives here,
//! one entry a descriptor, as the `Box<dyn Any>` the VM made, which the
//! entry owns. The descriptor holds the number of its entry and the body's
//! address (`CodeEntry`), which the VM reads on every switch of code with
//! no access to this table: the address holds while the entry does.
//!
//! **The entry holds the box as the pointer `Box::into_raw` made,** and
//! every address the descriptor, the VM's slots and its caches keep derives
//! from that pointer: no `Box` exists while the entry holds the body, so no
//! move of one retags it and invalidates the addresses read through on the
//! hot path (Stacked Borrows' rule for a `Box`, which is unique). The box
//! is rebuilt only where the body leaves the entry, by a release, the
//! sweep's pass or the store's own drop.
//!
//! **An entry is let go once,** and its body with it (#943). The store
//! refers to descriptors weakly, as the `PortTable` refers to port objects
//! (`heap/port_table.rs`): each entry keeps the word of its owner, never
//! traced, and the body leaves it by one of two paths, whichever comes
//! first:
//! - the sweep's pass, as it starts and while the mark bits are complete,
//!   frees every entry whose owner is unmarked ([`CodeStore::take_dead`]),
//!   before the object arena's sweep frees, or any allocation reuses, the
//!   owner's slot. Its body is not dropped in the sweep: it moves to a
//!   pending list with the unit it belongs to, and so do the link tables of
//!   the descriptors the object arena's sweep frees ([`CodeStore::defer`]);
//!   the VM drains the list after the collection ([`CodeStore::drain_dead`]),
//!   with no heap borrow and no table access open, so that a body's or a
//!   table's drop, which may drop a namespace, runs where any drop may. That
//!   list is the code-release hook (decision D10 on #782): the units of the
//!   freed descriptors, which the VM lets go of in `after_collection`;
//! - or the VM releases it before its owner dies ([`CodeStore::release`],
//!   through `Heap::release_vm_code`): its eager release of a unit whose
//!   form has finished and that never escaped (#338, PRD §9.7), which the
//!   2,000-form tests of `finished_forms_release_code.rs` require with no
//!   collection. The owner is left holding no entry, and the sweep that
//!   frees it later finds nothing of its here.
//!
//! Either path frees the entry, and the other then finds it free or owned by
//! another descriptor, and takes nothing: no body is let go twice. A check
//! build checks that every dead descriptor the arena sweep freed owns no
//! entry ([`CodeStore::check_swept`]).
//!
//! The heap keeps one store for its life, on its `HandleTable`, by `Rc`;
//! teardown carries it over to the handle table it starts, and its sweep,
//! which marks nothing, moves every body to the pending list, which
//! `heap::teardown` drains once the heap's borrow is released.

use std::any::Any;
use std::ptr::NonNull;
use std::rc::Rc;

use super::table::HeapTable;
use crate::link_table::LinkTable;
use crate::tagged_value::TaggedValue;

/// One heap's VM code bodies. See the [module docs](self).
pub(crate) struct CodeStore {
    entries: HeapTable<Entries>,
}

/// What the collections since the last drain let go of (#943): the code
/// release hook's buffer, which the VM drains after each collection
/// (`Heap::take_dead_vm_code`).
#[derive(Default)]
pub struct DeadCode {
    /// The unit of each descriptor found dead, the number the VM gave it
    /// (`Heap::alloc_vm_code`'s `unit`), and its body, for the VM to let go
    /// of and drop.
    pub bodies: Vec<(u64, Box<dyn Any>)>,
    /// The link tables of the descriptors the object arena's sweep freed,
    /// to drop with the bodies.
    pub links: Vec<Rc<LinkTable>>,
}

impl DeadCode {
    /// Whether the collections let go of nothing.
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty() && self.links.is_empty()
    }
}

#[derive(Default)]
struct Entries {
    /// Each descriptor's body, as the pointer `Box::into_raw` made of its
    /// box, which the entry owns, and the free entries between them.
    bodies: Vec<Option<NonNull<dyn Any>>>,
    /// The word each entry's descriptor was allocated as: the sweep's pass
    /// finds a dead descriptor's entry by its mark bit, and a release
    /// checks it was asked by the entry's owner. `DEAD_SLOT` for a free
    /// entry. Compared, never traced: a trace through it would keep every
    /// descriptor alive.
    owners: Vec<TaggedValue>,
    /// The unit each entry's descriptor belongs to, which the sweep's pass
    /// records for the VM with the body it moves to the pending list.
    units: Vec<u64>,
    /// The free entries, reused before the list grows. An entry is freed by
    /// the pass, which runs before its owner's slot can be reused, or by a
    /// release, which leaves its owner holding no entry; so no descriptor
    /// names a free entry, or an entry another owns.
    free: Vec<u32>,
    /// What the collections since the last drain found dead, for the VM to
    /// let go of after the collection.
    pending: DeadCode,
}

/// The address of a body: the data pointer of its box.
#[inline(always)]
pub(crate) fn body_address(body: &dyn Any) -> *const () {
    body as *const dyn Any as *const ()
}

impl Entries {
    /// The body entry `index` holds, borrowed for a test of its address or
    /// type.
    fn body(&self, index: usize) -> Option<&dyn Any> {
        // SAFETY: an entry's pointer came from `Box::into_raw` and is owned
        // by the entry until it is taken out; only shared references are
        // made through it while it is held.
        self.bodies[index].map(|body| unsafe { &*body.as_ptr() })
    }

    /// Take the body out of entry `index`, as the box it was.
    fn take(&mut self, index: usize) -> Option<Box<dyn Any>> {
        // SAFETY: the pointer came from `Box::into_raw`, and the entry, its
        // one owner, gives it up here: no other box of it exists.
        self.bodies[index]
            .take()
            .map(|body| unsafe { Box::from_raw(body.as_ptr()) })
    }
}

impl Drop for Entries {
    /// A store dropped with entries held (a heap dropped without
    /// teardown, a test's store) drops their bodies, as a `Box` would.
    fn drop(&mut self) {
        for index in 0..self.bodies.len() {
            drop(self.take(index));
        }
    }
}

impl CodeStore {
    pub(crate) fn new() -> Rc<Self> {
        Rc::new(Self {
            entries: HeapTable::new(Entries::default()),
        })
    }

    /// An entry for `body`, of the unit `unit`, which the descriptor about
    /// to be allocated names; its owner is recorded by [`Self::set_owner`]
    /// once it is. Answers the entry's number and the body's address, taken
    /// from the pointer the entry holds, which the descriptor keeps.
    pub(crate) fn insert(&self, body: Box<dyn Any>, unit: u64) -> (u32, *const ()) {
        // SAFETY: `Box::into_raw` never answers null.
        let body = unsafe { NonNull::new_unchecked(Box::into_raw(body)) };
        let address = body.as_ptr() as *const ();
        let index = self.entries.with_mut(|entries| match entries.free.pop() {
            Some(index) => {
                entries.bodies[index as usize] = Some(body);
                entries.units[index as usize] = unit;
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
                entries.units.push(unit);
                index
            }
        });
        (index, address)
    }

    /// Record `owner`, the word of the descriptor naming entry `index`.
    pub(crate) fn set_owner(&self, index: u32, owner: TaggedValue) {
        self.entries
            .with_mut(|entries| entries.owners[index as usize] = owner);
    }

    /// Whether entry `index` holds a `T` at `body` for `owner`: a check
    /// build's test of a descriptor's word, address and body type.
    pub(crate) fn holds<T: Any>(&self, index: u32, owner: TaggedValue, body: *const ()) -> bool {
        self.entries.with(|entries| {
            entries.owners.get(index as usize) == Some(&owner)
                && entries.body(index as usize).is_some_and(|entry| {
                    std::ptr::addr_eq(body_address(entry), body) && entry.is::<T>()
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
    ) -> Option<Box<dyn Any>> {
        self.entries.with_mut(|entries| {
            let i = index as usize;
            let held = entries.owners.get(i) == Some(&owner)
                && entries
                    .body(i)
                    .is_some_and(|entry| std::ptr::addr_eq(body_address(entry), body));
            if !held {
                return None;
            }
            entries.owners[i] = TaggedValue::DEAD_SLOT;
            entries.free.push(index);
            entries.take(i)
        })
    }

    /// The sweep's pass, as it starts, while the mark bits are complete:
    /// free every entry whose owner `live` says is dead, asked the owner's
    /// word (5a.0.7, #1053), and move its body to the pending list with its
    /// unit. Nothing is dropped here. Answers how many entries it freed.
    pub(crate) fn take_dead(&self, mut live: impl FnMut(TaggedValue) -> bool) -> usize {
        self.entries.with_mut(|entries| {
            let before = entries.pending.bodies.len();
            for index in 0..entries.bodies.len() {
                if entries.bodies[index].is_some() && !live(entries.owners[index]) {
                    let unit = entries.units[index];
                    let body = entries.take(index);
                    entries.pending.bodies.extend(body.map(|body| (unit, body)));
                    entries.free.push(index as u32);
                    entries.owners[index] = TaggedValue::DEAD_SLOT;
                }
            }
            entries.pending.bodies.len() - before
        })
    }

    /// Put `links`, the link tables of the descriptors the object arena's
    /// sweep freed, on the pending list, so that none drops in the sweep.
    pub(crate) fn defer(&self, links: Vec<Rc<LinkTable>>) {
        if links.is_empty() {
            return;
        }
        self.entries
            .with_mut(|entries| entries.pending.links.extend(links));
    }

    /// What the collections since the last drain found dead, taken out for
    /// the caller to let go of, and drop once the access has ended.
    pub(crate) fn drain_dead(&self) -> DeadCode {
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
                entries.pending.bodies.len(),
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

    fn address(body: &dyn Any) -> *const () {
        body_address(body)
    }

    /// A body, and a test of whether it has been dropped.
    fn body(n: u32) -> (Box<dyn Any>, Rc<()>) {
        let alive = Rc::new(());
        struct Watched(#[allow(dead_code)] Body, #[allow(dead_code)] Rc<()>);
        let watched: Box<dyn Any> = Box::new(Watched(Body(n), Rc::clone(&alive)));
        (watched, alive)
    }

    #[test]
    fn a_dead_owners_body_waits_for_the_drain_with_its_unit() {
        let store = CodeStore::new();
        let (body, alive) = body(1);
        let (index, _) = store.insert(body, 41);
        store.set_owner(index, TaggedValue::test_word(TaggedValue::object, 5));
        assert_eq!(
            store.take_dead(|object| object == TaggedValue::test_word(TaggedValue::object, 5)),
            0,
            "a live owner"
        );
        assert_eq!(store.take_dead(|_| false), 1, "a dead owner");
        assert_eq!(Rc::strong_count(&alive), 2, "the pass dropped nothing");
        assert_eq!(store.counts(), (0, 1));
        store.defer(vec![LinkTable::empty()]);
        let dead = store.drain_dead();
        assert_eq!(dead.bodies.len(), 1);
        assert_eq!(dead.bodies[0].0, 41, "the hook reports the unit");
        assert_eq!(dead.links.len(), 1, "and the deferred link table");
        drop(dead);
        assert_eq!(Rc::strong_count(&alive), 1, "the drain's caller dropped it");
        assert!(store.drain_dead().is_empty());
        assert_eq!(
            store.insert(Box::new(Body(2)), 42).0,
            index,
            "the entry reused"
        );
    }

    /// A release takes the body once, for its owner alone, and the pass
    /// that finds the owner dead afterwards takes nothing.
    #[test]
    fn a_released_body_leaves_nothing_for_the_pass() {
        let store = CodeStore::new();
        let (index, at) = store.insert(Box::new(Body(1)), 0);
        let owner = TaggedValue::test_word(TaggedValue::object, 5);
        store.set_owner(index, owner);
        assert!(
            store
                .release(index, TaggedValue::test_word(TaggedValue::object, 6), at)
                .is_none(),
            "not its owner"
        );
        let other: Box<dyn Any> = Box::new(Body(9));
        assert!(
            store.release(index, owner, address(&*other)).is_none(),
            "not its body"
        );
        let taken = store
            .release(index, owner, at)
            .expect("its owner's release");
        assert_eq!(address(&*taken), at);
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
        let (index, at) = store.insert(Box::new(Body(1)), 0);
        let owner = TaggedValue::test_word(TaggedValue::object, 5);
        store.set_owner(index, owner);
        assert_eq!(store.take_dead(|_| false), 1);
        assert!(
            store.release(index, owner, at).is_none(),
            "the entry is free"
        );
        let (next, _) = store.insert(Box::new(Body(2)), 0);
        assert_eq!(next, index, "the entry reused");
        store.set_owner(next, TaggedValue::test_word(TaggedValue::object, 7));
        assert!(store.release(index, owner, at).is_none(), "another owns it");
        assert_eq!(store.drain_dead().bodies.len(), 1, "the pass's body, once");
    }

    #[test]
    #[should_panic(expected = "GC check: the descriptor of code entry")]
    fn check_swept_refuses_a_kept_entry() {
        let store = CodeStore::new();
        let (index, _) = store.insert(Box::new(Body(1)), 0);
        store.set_owner(index, TaggedValue::test_word(TaggedValue::object, 5));
        store.check_swept(&[(5, index)]);
    }
}
