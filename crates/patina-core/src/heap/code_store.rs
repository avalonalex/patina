//! The `CodeStore`: the bodies and link tables of a heap's VM code
//! descriptors (#942; `PRD/GC_PRD.md` §6 and §9.7, the representation
//! 4e.2's spike chose).
//!
//! A descriptor is a `T_CODE` object in the non-moving space since 5c.3
//! (#1055, `heap/block_code.rs`): frames, closures and the machine's roots
//! name it by an ordinary reference, and it holds its constants inline and
//! traces them. What it cannot hold, it names here, one entry a
//! descriptor: its body — the instructions, the maps, a VM type core
//! cannot name — as the `Box<dyn Any>` the VM made; its unit's link table,
//! an `Rc` the unit's members share (O3 (a) on #1055: no raw pointer on the
//! body, and no `Rc` in the object); and, for a descriptor too large for
//! the non-moving space, its constants. The descriptor keeps the addresses
//! of all three in raw words, which the VM reads on every switch of code
//! with no access to this table: each holds while the entry does. Its host
//! field names the entry ([`CodeStore::id_of`]), so marking the descriptor
//! traces the entry's link table and constants ([`CodeStore::trace`]).
//!
//! **The entry holds the box as the pointer `Box::into_raw` made,** and
//! every address the descriptor, the VM's slots and its caches keep derives
//! from that pointer: no `Box` exists while the entry holds the body, so no
//! move of one retags it and invalidates the addresses read through on the
//! hot path (Stacked Borrows' rule for a `Box`, which is unique). The box
//! is rebuilt only where the body leaves the entry, by a release, the
//! epilogue's pass or the store's own drop. Constants held here are kept
//! the same way.
//!
//! **An entry is let go once,** and its body and table with it (#943). The
//! store refers to descriptors weakly, as the `PortTable` refers to port
//! objects (`heap/port_table.rs`): each entry keeps the word of its owner,
//! never traced, and the body leaves it by one of two paths, whichever
//! comes first:
//! - a major's step 8, while its marks are complete, frees every entry
//!   whose owner is unmarked ([`CodeStore::take_dead`]), before the
//!   non-moving space's sweep frees, or any allocation reuses, the owner's
//!   granules. Its body and link table are not dropped then: they move to a
//!   pending list with the unit they belong to; the VM drains the list
//!   after the collection ([`CodeStore::drain_dead`]), with no heap borrow
//!   and no table access open, so that a body's or a table's drop, which
//!   may drop a namespace, runs where any drop may. That list is the
//!   code-release hook (decision D10 on #782): the units of the freed
//!   descriptors, which the VM lets go of in `after_collection`. It is
//!   also the link table's cycle route (5c.3): a table goes when its last
//!   descriptor's entry does;
//! - or the VM releases it before its owner dies ([`CodeStore::release`],
//!   through `Heap::release_vm_code`): its eager release of a unit whose
//!   form has finished and that never escaped (#338, PRD §9.7), which the
//!   2,000-form tests of `finished_forms_release_code.rs` require with no
//!   collection. The owner is left naming no entry, and the step 8 that
//!   finds it dead later finds nothing of its here.
//!
//! Either path frees the entry, and the other then finds it free or owned by
//! another descriptor, and takes nothing: no body is let go twice.
//!
//! The heap keeps one store for its life, on its `HandleTable`, by `Rc`;
//! teardown carries it over to the handle table it starts, and its sweep,
//! which marks nothing, moves every body to the pending list, which
//! `heap::teardown` drains once the heap's borrow is released.

use std::any::Any;
use std::ptr::NonNull;
use std::rc::Rc;

use super::account::CodeCharge;
use super::table::HeapTable;
use crate::link_table::LinkTable;
use crate::tagged_value::TaggedValue;
use patina_gc::{Generation, HostId, Word};

/// What an entry leaves when it is freed: its body, and its link table
/// unless a release took it already.
type FreedEntry = (Box<dyn Any>, Option<Rc<LinkTable>>);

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
    /// The link tables of the descriptors found dead, to drop with the
    /// bodies.
    pub links: Vec<Rc<LinkTable>>,
}

impl DeadCode {
    /// Whether the collections let go of nothing.
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty() && self.links.is_empty()
    }
}

/// What marking reads of an entry ([`CodeStore::traced`]): its link table,
/// the constants it holds for its descriptor, and its descriptor's bytes.
pub(crate) struct Traced {
    pub(crate) links: Option<Rc<LinkTable>>,
    pub(crate) constants: Option<NonNull<[TaggedValue]>>,
    pub(crate) bytes: usize,
}

/// What [`CodeStore::insert`] answers: the new entry's number and its id
/// for the descriptor's host field, and the addresses the descriptor keeps
/// in its raw words, each taken from the pointer the entry holds.
pub(crate) struct Inserted {
    pub(crate) index: u32,
    pub(crate) id: HostId,
    pub(crate) body: *const (),
    pub(crate) links: *const LinkTable,
    /// The constants the entry holds, or null where the descriptor holds
    /// its own.
    pub(crate) constants: *const TaggedValue,
}

/// The bit of an id's index that says the entry is the code store's, not
/// the host payload table's (5c.5, #1055): the host fields of both tables'
/// owners are in the blocks, and the marker hands `CorePayloads::id_of` a
/// field's word alone. No table reaches 2³¹ entries. The store's ids carry
/// it, not the payload table's, whose reads are the tree-walker's calls.
pub(crate) const CODE_ID: u32 = 1 << 31;

/// The entry `id`, one of the store's, numbers.
pub(crate) fn entry_index(id: HostId) -> u32 {
    debug_assert!(id.index() & CODE_ID != 0, "{id:?} is a host payload's");
    id.index() & !CODE_ID
}

#[derive(Default)]
struct Entries {
    /// Each descriptor's body, as the pointer `Box::into_raw` made of its
    /// box, which the entry owns, and the free entries between them.
    bodies: Vec<Option<NonNull<dyn Any>>>,
    /// The word each entry's descriptor was allocated as: step 8 finds a
    /// dead descriptor's entry by its mark, and a release checks it was
    /// asked by the entry's owner. `DEAD_SLOT` for a free entry. Compared,
    /// never traced: a trace through it would keep every descriptor alive.
    owners: Vec<TaggedValue>,
    /// The unit each entry's descriptor belongs to, which step 8 records
    /// for the VM with the body it moves to the pending list.
    units: Vec<u64>,
    /// Each entry's unit's link table, which the unit's descriptors share
    /// (#943), traced from each by [`CodeStore::trace`]; `None` for a free
    /// entry.
    links: Vec<Option<Rc<LinkTable>>>,
    /// The constants of a descriptor too large for the non-moving space,
    /// as the pointer `Box::into_raw` made of their box, which the entry
    /// owns; `None` where the descriptor holds its own.
    spilled: Vec<Option<NonNull<[TaggedValue]>>>,
    /// The bytes each entry's descriptor was charged: its granules, and
    /// the constants the entry holds for it, which marking counts live
    /// for each descriptor it reaches, and a sweep frees for each it freed.
    bytes: Vec<usize>,
    /// What each entry's body is charged as external bytes (#1354), given
    /// back as the entry is freed: at step 8 for a dead descriptor's, so
    /// before the sweep settles L; `None` for a free entry.
    charges: Vec<Option<CodeCharge>>,
    /// The bytes of the descriptors freed since the last sweep read them:
    /// those step 8 found dead, and those the VM released, whose
    /// granules the non-moving space's sweep frees
    /// ([`CodeStore::take_swept_bytes`]).
    swept: usize,
    /// The registration each entry holds, which its id carries in a check
    /// build, so that a stale id is refused ([`CodeStore::id_of`]):
    /// nothing in a release build.
    generations: Vec<Generation>,
    /// The generation the next registration takes.
    next_generation: Generation,
    /// The free entries, reused before the list grows. An entry is freed by
    /// step 8, which runs before its owner's granules can be reused, or by
    /// a release, which leaves its owner naming no entry; so no descriptor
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

    /// Free entry `index`: its body, as the box it was, and its link table,
    /// taken out for the caller; its constants dropped, which are words
    /// and drop nothing; its owner forgotten and the entry on the free
    /// list. `None` for a free entry.
    fn free_entry(&mut self, index: usize) -> Option<FreedEntry> {
        let body = self.bodies[index].take()?;
        self.swept += self.bytes[index];
        self.charges[index] = None;
        if let Some(constants) = self.spilled[index].take() {
            // SAFETY: the pointer came from `Box::into_raw`, and the entry,
            // its one owner, gives it up here: no other box of it exists.
            drop(unsafe { Box::from_raw(constants.as_ptr()) });
        }
        self.owners[index] = TaggedValue::DEAD_SLOT;
        self.free.push(index as u32);
        // SAFETY: as above, for the body's box.
        let body = unsafe { Box::from_raw(body.as_ptr()) };
        Some((body, self.links[index].take()))
    }

    /// The entry `id` names, where it is held under `id`'s registration.
    fn held(&self, id: HostId) -> Option<usize> {
        if id.index() & CODE_ID == 0 {
            return None;
        }
        let index = entry_index(id) as usize;
        (self.bodies.get(index)?.is_some() && self.generations[index] == id.generation())
            .then_some(index)
    }
}

impl Drop for Entries {
    /// A store dropped with entries held (a heap dropped without
    /// teardown, a test's store) drops their bodies, as a `Box` would.
    fn drop(&mut self) {
        for index in 0..self.bodies.len() {
            drop(self.free_entry(index));
        }
    }
}

impl CodeStore {
    pub(crate) fn new() -> Rc<Self> {
        Rc::new(Self {
            entries: HeapTable::new(Entries::default()),
        })
    }

    /// An entry for `body`, of the unit `unit`, with its unit's link table
    /// `links` and, for a descriptor too large to hold them, its
    /// `constants`, which the descriptor about to be allocated names; its
    /// owner is recorded by [`Self::set_owner`] once it is. `bytes` is the
    /// descriptor's, and `charge` the body's.
    pub(crate) fn insert(
        &self,
        body: Box<dyn Any>,
        unit: u64,
        links: Rc<LinkTable>,
        constants: Option<Box<[TaggedValue]>>,
        bytes: usize,
        charge: CodeCharge,
    ) -> Inserted {
        // SAFETY: `Box::into_raw` never answers null.
        let body = unsafe { NonNull::new_unchecked(Box::into_raw(body)) };
        // SAFETY: as above.
        let constants =
            constants.map(|constants| unsafe { NonNull::new_unchecked(Box::into_raw(constants)) });
        let links_address = Rc::as_ptr(&links);
        let (index, id) = self.entries.with_mut(|entries| {
            let generation = entries.next_generation.advance();
            let index = match entries.free.pop() {
                Some(index) => {
                    let i = index as usize;
                    entries.bodies[i] = Some(body);
                    entries.units[i] = unit;
                    entries.links[i] = Some(links);
                    entries.spilled[i] = constants;
                    entries.bytes[i] = bytes;
                    entries.charges[i] = Some(charge);
                    entries.generations[i] = generation;
                    index
                }
                None => {
                    let index = u32::try_from(entries.bodies.len())
                        .expect("more than 2^32 code descriptors");
                    entries.bodies.push(Some(body));
                    entries.owners.push(TaggedValue::DEAD_SLOT);
                    entries.units.push(unit);
                    entries.links.push(Some(links));
                    entries.spilled.push(constants);
                    entries.bytes.push(bytes);
                    entries.charges.push(Some(charge));
                    entries.generations.push(generation);
                    index
                }
            };
            debug_assert!(index & CODE_ID == 0, "2^31 code entries");
            (index, HostId::from_parts(index | CODE_ID, generation))
        });
        Inserted {
            index,
            id,
            body: body.as_ptr() as *const (),
            links: links_address,
            constants: constants.map_or(std::ptr::null(), |constants| {
                constants.as_ptr() as *const TaggedValue
            }),
        }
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

    /// The link table of entry `index`, if it is held for `owner`: a count
    /// of it, for the VM's cold paths.
    pub(crate) fn links(&self, index: u32, owner: TaggedValue) -> Option<Rc<LinkTable>> {
        self.entries.with(|entries| {
            let i = index as usize;
            (entries.owners.get(i) == Some(&owner))
                .then(|| entries.links[i].clone())
                .flatten()
        })
    }

    /// Whether entry `id` is held under its registration, for `owner`:
    /// a descriptor's own test that the word it was read through is the
    /// descriptor its host word's entry was made for.
    pub(crate) fn owns(&self, id: HostId, owner: TaggedValue) -> bool {
        self.entries
            .with(|entries| entries.held(id).is_some_and(|i| entries.owners[i] == owner))
    }

    /// The VM's release of entry `index` before its owner dies: the body
    /// and the link table, taken out and answered for the caller to drop
    /// once the access has ended, and the entry freed. `None`, and nothing
    /// changed, unless `owner` owns the entry and its body is at `body`.
    pub(crate) fn release(
        &self,
        index: u32,
        owner: TaggedValue,
        body: *const (),
    ) -> Option<FreedEntry> {
        self.entries.with_mut(|entries| {
            let i = index as usize;
            let held = entries.owners.get(i) == Some(&owner)
                && entries
                    .body(i)
                    .is_some_and(|entry| std::ptr::addr_eq(body_address(entry), body));
            if !held {
                return None;
            }
            entries.free_entry(i)
        })
    }

    /// Step 8, while the marks are complete: free every entry whose owner
    /// `live` says is dead, asked the owner's word (5a.0.7, #1053), and
    /// move its body, with its unit, and its link table to the pending
    /// list. Nothing is dropped here but out-of-line constants, which are
    /// words. Answers the dead owners' words, for the caller to mark each
    /// descriptor as naming no entry (`Heap::forget_dead_descriptors`).
    pub(crate) fn take_dead(&self, mut live: impl FnMut(TaggedValue) -> bool) -> Vec<TaggedValue> {
        self.entries.with_mut(|entries| {
            let mut dead = Vec::new();
            for index in 0..entries.bodies.len() {
                if entries.bodies[index].is_some() && !live(entries.owners[index]) {
                    dead.push(entries.owners[index]);
                    let unit = entries.units[index];
                    if let Some((body, links)) = entries.free_entry(index) {
                        entries.pending.bodies.push((unit, body));
                        entries.pending.links.extend(links);
                    }
                }
            }
            dead
        })
    }

    /// What the collections since the last drain found dead, taken out for
    /// the caller to let go of, and drop once the access has ended.
    pub(crate) fn drain_dead(&self) -> DeadCode {
        self.entries
            .with_mut(|entries| std::mem::take(&mut entries.pending))
    }

    /// The entry a descriptor's host field `word` names: the id
    /// [`Self::insert`] answered, where its entry is held under that
    /// registration. `None` for any other word: a free entry's, a stale
    /// registration's in a check build, or a released or dead descriptor's
    /// word, which no entry has (`heap/block_code.rs`).
    pub(crate) fn id_of(&self, word: Word) -> Option<HostId> {
        let id = HostId::from_word(word)?;
        self.entries
            .with(|entries| entries.held(id).is_some())
            .then_some(id)
    }

    /// What entry `id` holds that marking must see: its link table and the
    /// constants it holds for its descriptor, if it holds any, cloned and
    /// read out under the table's access, which ends before the caller
    /// traces them. The constants' address holds while the entry does,
    /// which no marking frees.
    pub(crate) fn traced(&self, id: HostId) -> Traced {
        self.entries.with(|entries| match entries.held(id) {
            Some(index) => Traced {
                links: entries.links[index].clone(),
                constants: entries.spilled[index],
                bytes: entries.bytes[index],
            },
            None => stale_entry(id),
        })
    }

    /// The bytes of the descriptors freed since the last call: what step 8
    /// found dead, and what the VM released, whose granules the non-moving
    /// space's sweep frees. The sweep's figure of what it freed, which a
    /// collection reads once.
    pub(crate) fn take_swept_bytes(&self) -> usize {
        self.entries
            .with_mut(|entries| std::mem::take(&mut entries.swept))
    }

    /// The bytes the descriptors charged that no sweep has freed: those
    /// whose entries are held, and those freed since the last sweep read
    /// them ([`Self::take_swept_bytes`]), for the byte account's test.
    #[cfg(test)]
    pub(crate) fn occupied_bytes(&self) -> usize {
        self.entries.with(|entries| {
            let held: usize = (0..entries.bodies.len())
                .filter(|&i| entries.bodies[i].is_some())
                .map(|i| entries.bytes[i])
                .sum();
            held + entries.swept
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
#[track_caller]
fn stale_entry(id: HostId) -> ! {
    panic!(
        "code entry {id:?} traced, but it is free or another registration's: a descriptor's host \
         field outlived its entry (#943)"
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

    /// An entry for `body` of `unit`, with an empty link table, holding no
    /// constants, charged 64 bytes.
    fn insert(store: &CodeStore, body: Box<dyn Any>, unit: u64) -> Inserted {
        store.insert(body, unit, LinkTable::empty(), None, 64, charge())
    }

    /// A body's charge, to a heap of its own: these tests have none.
    fn charge() -> CodeCharge {
        CodeCharge::new(&crate::heap::new_shared_heap().borrow(), 8)
    }

    #[test]
    fn a_dead_owners_body_waits_for_the_drain_with_its_unit_and_table() {
        let store = CodeStore::new();
        let (body, alive) = body(1);
        let links = LinkTable::empty();
        let entry = store.insert(body, 41, Rc::clone(&links), None, 64, charge());
        let owner = TaggedValue::test_object(5);
        store.set_owner(entry.index, owner);
        assert!(
            store.take_dead(|object| object == owner).is_empty(),
            "a live owner"
        );
        assert_eq!(store.take_dead(|_| false), [owner], "a dead owner");
        assert_eq!(Rc::strong_count(&alive), 2, "the pass dropped nothing");
        assert_eq!(Rc::strong_count(&links), 2, "nor the table");
        assert_eq!(store.counts(), (0, 1));
        assert_eq!(store.take_swept_bytes(), 64, "the sweep's figure");
        assert_eq!(store.take_swept_bytes(), 0, "read once");
        let dead = store.drain_dead();
        assert_eq!(dead.bodies.len(), 1);
        assert_eq!(dead.bodies[0].0, 41, "the hook reports the unit");
        assert_eq!(dead.links.len(), 1, "and the link table");
        drop(dead);
        assert_eq!(Rc::strong_count(&alive), 1, "the drain's caller dropped it");
        assert_eq!(Rc::strong_count(&links), 1, "and the table");
        assert!(store.drain_dead().is_empty());
        assert_eq!(
            insert(&store, Box::new(Body(2)), 42).index,
            entry.index,
            "the entry reused"
        );
    }

    /// A release takes the body and the table once, for its owner alone,
    /// and the pass that finds the owner dead afterwards takes nothing.
    #[test]
    fn a_released_body_leaves_nothing_for_the_pass() {
        let store = CodeStore::new();
        let entry = insert(&store, Box::new(Body(1)), 0);
        let owner = TaggedValue::test_object(5);
        store.set_owner(entry.index, owner);
        let at = entry.body;
        assert!(
            store
                .release(entry.index, TaggedValue::test_object(6), at)
                .is_none(),
            "not its owner"
        );
        let other: Box<dyn Any> = Box::new(Body(9));
        assert!(
            store
                .release(entry.index, owner, address(&*other))
                .is_none(),
            "not its body"
        );
        let (taken, links) = store
            .release(entry.index, owner, at)
            .expect("its owner's release");
        assert_eq!(address(&*taken), at);
        assert!(links.is_some(), "the table with it");
        assert!(
            store.release(entry.index, owner, at).is_none(),
            "taken once"
        );
        assert!(
            store.take_dead(|_| false).is_empty(),
            "nothing left for the pass"
        );
        assert_eq!(store.counts(), (0, 0));
        assert_eq!(
            store.take_swept_bytes(),
            64,
            "a release frees its descriptor too"
        );
    }

    /// The pass first: a release that comes after it finds the entry free,
    /// or owned by the descriptor that took it since, and takes nothing.
    #[test]
    fn a_release_after_the_pass_takes_nothing() {
        let store = CodeStore::new();
        let entry = insert(&store, Box::new(Body(1)), 0);
        let owner = TaggedValue::test_object(5);
        store.set_owner(entry.index, owner);
        assert_eq!(store.take_dead(|_| false).len(), 1);
        assert!(
            store.release(entry.index, owner, entry.body).is_none(),
            "the entry is free"
        );
        let next = insert(&store, Box::new(Body(2)), 0);
        assert_eq!(next.index, entry.index, "the entry reused");
        store.set_owner(next.index, TaggedValue::test_object(7));
        assert!(
            store.release(entry.index, owner, entry.body).is_none(),
            "another owns it"
        );
        assert_eq!(store.drain_dead().bodies.len(), 1, "the pass's body, once");
    }

    /// A descriptor's host word names its entry while the entry is held,
    /// and nothing once it is freed; a check build refuses an id of an
    /// earlier registration of a reused entry, as the payload table does.
    #[test]
    fn an_entry_is_named_by_its_id_while_held() {
        let store = CodeStore::new();
        let entry = insert(&store, Box::new(Body(1)), 0);
        store.set_owner(entry.index, TaggedValue::test_object(5));
        let word = entry.id.to_word();
        assert_eq!(store.id_of(word), Some(entry.id));
        assert_eq!(store.id_of(Word::from_raw(0xF0 | 1)), None, "no fixnum");
        assert_eq!(store.take_dead(|_| false).len(), 1);
        assert_eq!(store.id_of(word), None, "a freed entry");
        let next = insert(&store, Box::new(Body(2)), 0);
        assert_eq!(next.index, entry.index);
        assert_eq!(store.id_of(next.id.to_word()), Some(next.id));
        assert_eq!(
            store.id_of(word).is_none(),
            patina_gc::GC_CHECK,
            "the old registration's id, in a check build"
        );
    }

    /// Constants held out of line are the entry's, traced from it, at the
    /// address the entry answered, and dropped with it.
    #[test]
    fn out_of_line_constants_are_the_entrys() {
        let store = CodeStore::new();
        let constants: Box<[TaggedValue]> = (0..3).map(TaggedValue::fixnum).collect();
        let entry = store.insert(
            Box::new(Body(1)),
            0,
            LinkTable::empty(),
            Some(constants),
            88,
            charge(),
        );
        store.set_owner(entry.index, TaggedValue::test_object(5));
        let traced = store.traced(entry.id);
        let held = traced.constants.expect("held out of line");
        assert!(std::ptr::addr_eq(held.as_ptr(), entry.constants));
        // SAFETY: the entry holds them until it is freed, below.
        assert_eq!(unsafe { held.as_ref() }[2], TaggedValue::fixnum(2));
        assert_eq!(traced.bytes, 88);
        assert!(traced.links.is_some());
        drop(traced);
        assert_eq!(store.take_dead(|_| false).len(), 1);
    }
}
