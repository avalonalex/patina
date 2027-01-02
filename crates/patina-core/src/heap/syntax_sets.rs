//! The scopes of syntax objects (#1640, stage 1 of syntax-case): every set a
//! heap's syntax objects carry, held once, under a [`SetId`].
//!
//! `scope_sets.rs` has the sets of today's identifiers, each whole. These are
//! for the expander that `PRD/macro/SYNTAX_CASE_DESIGN.md` plans
//! (`patina-frontend`'s `expander`), which stands beside the one in use.
//!
//! **A set is its newest scope and the id of the rest.** Code nested `n` deep
//! has `n` ribs on its identifiers, and a set held whole would cost `n` at
//! each level, so the code `n²` (#667). Here a set shares all but its newest
//! scope with the one it was made of: to put the newest scope on is one
//! lookup and one entry, whatever the depth. An end takes its start off as
//! cheaply, since the start is the newest scope then. Any other change walks
//! over the scopes that are newer, and gives the right answer too.
//!
//! **Beside them is the id of its marks alone,** a set of this table as well.
//! A binder is filed with the marks of its identifier (`binders.rs`), so a
//! lookup compares two ids where it would compare two lists, at each scope it
//! comes to.
//!
//! Id 0 is the empty set. Equal sets have one id: an entry is found by its
//! newest scope and the id of its rest.
//!
//! **Liveness.** An entry names two others, and a marking follows them in a
//! loop (`walks.rs`): a chain is as long as the code is deep. A binder keeps
//! the set of its marks too, though that is no use of them
//! ([`BinderTable::release`](super::binders::BinderTable::release)). The sweep
//! frees the rest, and their ids are used again. So an id is good only
//! beneath the context that read it out of an object, as a [`ScopeSetId`] is.
//!
//! In a check build a read of a free entry panics.
//!
//! **Charge** (M3). The entries, the index and the free list are external
//! bytes, as the scope-set table's are.
//!
//! [`ScopeSetId`]: super::scope_sets::ScopeSetId

use std::cmp::Ordering;
use std::mem::size_of;

use rustc_hash::FxHashMap;
use smallvec::SmallVec;

use super::gc::BitSet;
use super::{ExternalBytes, GC_CHECK};
use crate::environment::hash_table_bytes;
use crate::scope::{Scope, ScopeId};

/// What a syntax object holds for its scopes, or for its pending change: the
/// number of an entry of its heap's [`SetTable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct SetId(u32);

impl SetId {
    /// The empty set, which has no entry of its own to free.
    pub(crate) const EMPTY: SetId = SetId(0);

    #[inline]
    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }

    /// The id whose number is `bits`, read back from an object's words.
    #[inline]
    pub(super) fn from_bits(bits: u32) -> Self {
        SetId(bits)
    }

    #[inline]
    pub(super) fn bits(self) -> u32 {
        self.0
    }

    fn at(index: usize) -> Self {
        SetId(u32::try_from(index).expect("more than 2^32 sets of scopes"))
    }
}

/// One set: its newest scope, all the others, and its marks alone.
#[derive(Debug, Clone, Copy)]
struct Entry {
    newest: Scope,
    rest: SetId,
    /// The set's own id where it has marks alone.
    marks: SetId,
}

impl Entry {
    /// A free entry, and the empty set's: its newest scope is no scope.
    const FREE: Entry = Entry {
        newest: Scope::NONE,
        rest: SetId::EMPTY,
        marks: SetId::EMPTY,
    };

    fn is_free(&self) -> bool {
        self.newest.id() == ScopeId::TOP_LEVEL
    }
}

/// The scopes that a change walked over, from the newest: none in all but the
/// rarest.
type Newer = SmallVec<[Scope; 4]>;

/// One heap's sets of scopes. See the [module docs](self).
#[derive(Debug)]
pub(crate) struct SetTable {
    /// Each id's set. Entry 0 is the empty set's.
    sets: Vec<Entry>,
    /// Each set but the empty one, by its newest scope and its rest.
    index: FxHashMap<(ScopeId, SetId), SetId>,
    /// The free entries, the lowest last, which are used first.
    free: Vec<SetId>,
    charged: usize,
    account: ExternalBytes,
    /// The entries read, which is what a step costs (`cx/syntax/tests.rs`).
    #[cfg(test)]
    pub(crate) read: std::cell::Cell<usize>,
}

impl SetTable {
    /// A table of the empty set alone, which charges what it holds beyond it
    /// through `account`.
    pub(crate) fn new(account: ExternalBytes) -> Self {
        Self {
            sets: vec![Entry::FREE],
            index: FxHashMap::default(),
            free: Vec::new(),
            charged: 0,
            account,
            #[cfg(test)]
            read: Default::default(),
        }
    }

    /// The entry of `set`, which is not the empty one.
    #[inline]
    fn entry(&self, set: SetId) -> &Entry {
        #[cfg(test)]
        self.read.set(self.read.get() + 1);
        let entry = &self.sets[set.index()];
        if GC_CHECK && entry.is_free() {
            free_entry_read(set);
        }
        entry
    }

    /// The scopes of `set`, the oldest first.
    #[cfg(test)]
    pub(crate) fn scopes(&self, set: SetId) -> Vec<Scope> {
        let mut scopes: Vec<_> = self.newest_first(set).map(|(_, scope)| scope).collect();
        scopes.reverse();
        scopes
    }

    /// The marks of `set`, a set too.
    #[inline]
    pub(crate) fn marks(&self, set: SetId) -> SetId {
        match set {
            SetId::EMPTY => SetId::EMPTY,
            _ => self.entry(set).marks,
        }
    }

    /// `set`, and then what is left of it as its newest scope goes, and the
    /// next: each that is not empty, with its newest scope.
    #[inline]
    pub(crate) fn newest_first(&self, set: SetId) -> impl Iterator<Item = (SetId, Scope)> {
        let mut at = set;
        std::iter::from_fn(move || {
            (at != SetId::EMPTY).then(|| {
                let Entry { newest, rest, .. } = *self.entry(at);
                (std::mem::replace(&mut at, rest), newest)
            })
        })
    }

    /// `set` with one change made: `scope` is put on, or, if it is an end
    /// whose start is there, that start is taken off.
    #[inline]
    pub(crate) fn with(&mut self, set: SetId, scope: Scope) -> SetId {
        if let Some(start) = scope.takes_off() {
            let (newer, at) = self.split(set, start);
            if at != SetId::EMPTY && self.entry(at).newest.id() == start {
                let rest = self.entry(at).rest;
                return self.put_back(rest, newer);
            }
        }
        let (newer, at) = self.split(set, scope.id());
        if at != SetId::EMPTY && self.entry(at).newest.id() == scope.id() {
            return set;
        }
        let at = self.push(at, scope);
        self.put_back(at, newer)
    }

    /// `set` with every change of `pending` made, the oldest first.
    pub(crate) fn with_all(&mut self, set: SetId, pending: SetId) -> SetId {
        let changes: SmallVec<[Scope; 8]> = self.newest_first(pending).map(|(_, s)| s).collect();
        changes.into_iter().rev().fold(set, |s, c| self.with(s, c))
    }

    /// The scopes of `set` that are newer than `scope`, from the newest, and
    /// the set of the others.
    #[inline]
    fn split(&self, set: SetId, scope: ScopeId) -> (Newer, SetId) {
        let mut newer = Newer::new();
        for (at, newest) in self.newest_first(set) {
            match newest.id().cmp(&scope) {
                Ordering::Greater => newer.push(newest),
                Ordering::Equal | Ordering::Less => return (newer, at),
            }
        }
        (newer, SetId::EMPTY)
    }

    #[inline]
    fn put_back(&mut self, set: SetId, newer: Newer) -> SetId {
        newer.into_iter().rev().fold(set, |s, c| self.push(s, c))
    }

    /// The id of `rest` with `scope`, which is newer than all of it.
    fn push(&mut self, rest: SetId, scope: Scope) -> SetId {
        if let Some(&id) = self.index.get(&(scope.id(), rest)) {
            return id;
        }
        let marks = self.marks(rest);
        // `None` is the new set itself, which has marks alone.
        let marks = match scope.is_mark() {
            false => Some(marks),
            true => (marks != rest).then(|| self.push(marks, scope)),
        };
        let id = match self.free.pop() {
            Some(id) => id,
            None => {
                self.sets.push(Entry::FREE);
                SetId::at(self.sets.len() - 1)
            }
        };
        self.sets[id.index()] = Entry {
            newest: scope,
            rest,
            marks: marks.unwrap_or(id),
        };
        self.index.insert((scope.id(), rest), id);
        self.settle_charge();
        id
    }

    /// A marking that came to the entry numbered `index`: its newest scope,
    /// and the numbers of the two entries it names.
    #[inline]
    pub(super) fn step(&self, index: usize) -> (ScopeId, usize, usize) {
        let Entry {
            newest,
            rest,
            marks,
        } = self.entry(SetId::at(index));
        (newest.id(), rest.index(), marks.index())
    }

    /// The entries made, free ones and the empty set's included: what a
    /// collection's bitmap is sized to.
    pub(crate) fn entries(&self) -> usize {
        self.sets.len()
    }

    /// The sets held, but the empty one.
    pub(crate) fn len(&self) -> usize {
        self.index.len()
    }

    /// Every scope of every set held: each is some set's newest.
    pub(crate) fn held(&self) -> impl Iterator<Item = ScopeId> {
        let sets = self.sets.iter().filter(|entry| !entry.is_free());
        sets.map(|entry| entry.newest.id())
    }

    /// Free every entry that `marked` lacks, and give back the room at the
    /// end.
    pub(crate) fn sweep(&mut self, marked: &BitSet) {
        debug_assert_eq!(self.sets.len(), marked.len(), "a set made while marking");
        for index in 1..self.sets.len() {
            let entry = self.sets[index];
            if !marked.get(index) && !entry.is_free() {
                self.index.remove(&(entry.newest.id(), entry.rest));
                self.sets[index] = Entry::FREE;
            }
        }
        let kept = (1..self.sets.len())
            .rposition(|index| marked.get(index))
            .map_or(1, |last| last + 2);
        self.sets.truncate(kept);
        self.free.clear();
        let free = (1..kept).rev().filter(|&index| !marked.get(index));
        self.free.extend(free.map(SetId::at));
        self.shrink();
        self.settle_charge();
    }

    /// Give back each buffer that holds four times what it uses, and all of
    /// them where no set is left.
    fn shrink(&mut self) {
        let roomy = |capacity: usize, len: usize| capacity > (len * 4).max(64);
        if self.index.is_empty() {
            self.sets.shrink_to_fit();
            self.index = FxHashMap::default();
            self.free = Vec::new();
            return;
        }
        if roomy(self.sets.capacity(), self.sets.len()) {
            self.sets.shrink_to(self.sets.len() * 2);
        }
        if roomy(self.index.capacity(), self.index.len()) {
            self.index.shrink_to(self.index.len() * 2);
        }
        if roomy(self.free.capacity(), self.free.len()) {
            self.free.shrink_to(self.free.len() * 2);
        }
    }

    /// What the table holds beyond the empty set's entry.
    fn bytes(&self) -> usize {
        self.sets.capacity().saturating_sub(1) * size_of::<Entry>()
            + hash_table_bytes::<(ScopeId, SetId), SetId>(self.index.capacity())
            + self.free.capacity() * size_of::<SetId>()
    }

    fn settle_charge(&mut self) {
        let bytes = self.bytes();
        self.account.settle(&mut self.charged, bytes);
    }

    #[cfg(test)]
    pub(crate) fn charged(&self) -> usize {
        self.charged
    }
}

/// A check build's read of a free entry, out of line so that the read stays a
/// load and a branch.
#[cold]
#[inline(never)]
fn free_entry_read(set: SetId) -> ! {
    panic!(
        "the set of scopes {} is free: an object the sweep freed, or an id kept past a collection",
        set.0
    )
}
