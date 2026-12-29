//! The store buffer of the write barrier (`PRD/GC_PRD.md` §10; GC stage 7a,
//! #1492), on a heap whose policy is generational.
//!
//! An object that a major marked is old. Marking it arms its granules: each
//! one's metadata byte takes [`LOG`]. The first store of a heap value into
//! an armed granule logs the granule here and disarms it, so a granule is
//! logged once between two collections however often it is written. What an
//! old object holds that is younger than it is thus in a logged granule, and
//! a collection of the young objects (7b) can read those granules in place of
//! every old object.
//!
//! No young collection runs yet. Each major drops the log and arms again what
//! it marks, so that the barrier's cost can be measured alone (K2), and the
//! verifier can hold it to the log ([`Spaces::unlogged_stores`]).

use crate::layout::{FieldRole, GRANULE, LayoutTable, TailRole};
use crate::meta::{LOG, STATE};
use crate::mutator::Mutator;
use crate::slot::HeapSlot;
use crate::space::mark::ObjSpan;
use crate::space::sos::Spaces;
use crate::word::{Address, Word};

/// The most granules a log holds. Past it the log is dropped, and what the
/// barrier would have said is lost until a major derives it again. 7b sets a
/// limit under it, from the pause a young collection may take, at which one
/// is posted.
pub(crate) const LOG_LIMIT: usize = if cfg!(test) { 64 } else { 128 << 10 };

/// One carrier's log: the granules logged since the last collection.
#[derive(Debug, Default)]
pub(crate) struct StoreLog {
    granules: Vec<usize>,
    /// Whether it filled up and was dropped since the last collection.
    dropped: bool,
}

impl StoreLog {
    fn push(&mut self, granule: usize) {
        if self.dropped {
            return;
        }
        if self.granules.len() == LOG_LIMIT {
            self.dropped = true;
            self.granules = Vec::new();
            return;
        }
        self.granules.push(granule);
    }

    /// Forget what was logged, as a major starts.
    pub(crate) fn restart(&mut self) {
        self.granules.clear();
        self.dropped = false;
    }
}

/// A store the barrier missed ([`Spaces::unlogged_stores`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnloggedStore {
    /// The old object's start.
    pub object: Address,
    /// The word of it that holds a young object, in no logged granule.
    pub at: Address,
    /// The young object's reference.
    pub word: Word,
}

impl Spaces {
    /// Log the store that `mutator` is about to make into `slot`, a word of the
    /// data, if its granule is armed. For a heap value, on a generational heap: any other
    /// store needs no log.
    ///
    /// # Panics
    ///
    /// If `slot` is not in the data, or `mutator` is not bound to these spaces.
    #[inline(always)]
    pub fn log_store(&self, mutator: &Mutator, slot: &HeapSlot) {
        let at = Address::new(std::ptr::from_ref(slot).addr());
        if self.regions().checked_meta(at).load() & LOG != 0 {
            self.log_granule(mutator, at);
        }
    }

    #[cold]
    #[inline(never)]
    fn log_granule(&self, mutator: &Mutator, at: Address) {
        self.regions().meta(at).fetch_and(!LOG);
        let granule = at.get() & !(GRANULE - 1);
        self.local(mutator).1.log.with(|log| log.push(granule));
    }

    /// Arm the `granules` granules of the object just marked at `start`.
    #[inline(never)]
    pub(crate) fn arm(&self, start: Address, granules: u32) {
        for meta in self.regions().metas(start, granules) {
            meta.fetch_or(LOG);
        }
    }

    /// Clear the metadata of the `granules` granules at `start`, whose large
    /// object is dead: what [`Self::arm`] left in them would have the barrier
    /// log stores into the young object that takes its place.
    pub(crate) fn disarm_large(&self, start: Address, granules: u32) {
        for meta in self.regions().metas(start, granules) {
            meta.store(0);
        }
    }

    /// Hand `f` each word of the old object that `word` names which holds a
    /// young object and is in no granule of `logged`: a store the barrier
    /// missed. Nothing where `word` names no object of the swept spaces, or a
    /// young one, or one made old and not marked yet, which a young
    /// collection scans whole.
    pub fn unlogged_stores(
        &self,
        table: &LayoutTable,
        word: Word,
        logged: &dyn Fn(Address) -> bool,
        f: &mut dyn FnMut(UnloggedStore),
    ) {
        let regions = self.regions();
        let epoch = self.epoch().get();
        let old = |span: &ObjSpan| regions.meta(span.start).load() & STATE == epoch;
        let Some(span) = regions.object_at(table, word).filter(old) else {
            return;
        };
        let mut check = |offset: usize| {
            let at = Address::new(span.start.get() + offset);
            let held = regions.slot(at).load();
            let young = table.names_block_object(held)
                && regions.object_at(table, held).is_some_and(|o| !old(&o));
            if young && !logged(Address::new(at.get() & !(GRANULE - 1))) {
                f(UnloggedStore {
                    object: span.start,
                    at,
                    word: held,
                });
            }
        };
        let kind = table.kind(span.kind);
        for field in kind.fields {
            if matches!(
                field.role,
                FieldRole::Value | FieldRole::EphemeronKey | FieldRole::EphemeronDatum
            ) {
                check(field.offset as usize);
            }
        }
        if let Some(tail) = kind.tail
            && tail.role == TailRole::Values
        {
            let end = regions.granules_of(table, &span) as usize * GRANULE;
            for offset in (tail.offset as usize..end).step_by(8) {
                check(offset);
            }
        }
    }

    /// The granules `mutator` has logged since the last collection, or
    /// `None` where the log filled up and was dropped.
    pub fn logged_granules(&self, mutator: &Mutator) -> Option<Vec<Address>> {
        self.local(mutator).1.log.with(|log| {
            let granules = || log.granules.iter().map(|&g| Address::new(g)).collect();
            (!log.dropped).then(granules)
        })
    }
}
