//! The finalization registry: the objects whose death the embedder acts on
//! in Rust, after the collection that finds them dead (`PRD/GC_PRD.md`
//! §9.6, §9.9 step 7, §14; 5a.7, #1053).
//!
//! A constructor registers an object with what to finalize when it dies,
//! a [`FinalKind`] and an id the embedder's table answers to. The collector
//! classifies the registry once marking, the ephemeron fixpoint and its
//! break are done, before anything reuses the dead objects' granules: an
//! entry whose object is dead moves to the queue, so it is never classified
//! again once its granules are reused. The embedder drains the queue after
//! the collection returns and before Scheme resumes, never inside it
//! (§14; the `Collector` contract's clause 4), and the drain runs no Scheme
//! and allocates nothing (F4); teardown queues everything (F5).
//!
//! **Young and old.** An entry is young until the first collection after
//! its registration finds its object live, and old after. A major
//! classifies both lists; the minor's rule, young entries only, comes with
//! the first minor (stage 7), which [`CollectionKind`](crate::CollectionKind)
//! does not have yet.
//!
//! **Keys** (Q-W2 (a), the owner's ruling of 2026-12-15 on #1053): an entry's object
//! is a [`Word`], which core's registry holds as an arena word until 5b, and
//! [`FinalRegistry::queue`] takes the kind with the id, since core's ids
//! are unique only per kind. The collector never traces the word: an entry
//! keeps nothing alive.

use crate::word::Word;

/// What an entry finalizes. Its order is the drain's second key, after the
/// id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum FinalKind {
    /// A file port: its drop flushes and closes the file (F2).
    Port,
    /// A code unit whose descriptors died (§9.7).
    CodeUnit,
    /// A host payload, queued by the collector's prune of the payload table
    /// (5a.7's PR 3), never registered.
    HostPayload,
    /// A thread's stacks (§18), which a runtime may queue itself once the
    /// thread terminates.
    Thread,
    /// A foreign object's finalizer (F7).
    Foreign,
}

/// A registered object and what to finalize when it dies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Entry {
    object: Word,
    kind: FinalKind,
    id: u32,
}

/// The entries in each list, for statistics and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FinalCounts {
    /// Registered since the last collection.
    pub young: usize,
    /// Found live by a collection since their registration.
    pub old: usize,
    /// Dead or finished, for the next drain.
    pub queued: usize,
}

/// One heap's objects to finalize (the [module docs](self)).
#[derive(Debug, Default)]
pub struct FinalRegistry {
    young: Vec<Entry>,
    old: Vec<Entry>,
    queued: Vec<(FinalKind, u32)>,
}

impl FinalRegistry {
    /// Register `object`, to be finalized as `kind`'s `id` once a
    /// collection finds it dead. A constructor calls it, once per object.
    pub fn register(&mut self, object: Word, kind: FinalKind, id: u32) {
        self.young.push(Entry { object, kind, id });
    }

    /// Queue `kind`'s `id` for the next drain, where the embedder knows it
    /// is finished without a collection (a terminated thread); the payloads
    /// a collection finds dead come through `queue_found`. A registered entry of the same
    /// kind and id leaves its list, so no later collection queues it again,
    /// and one queued already is not queued twice.
    pub fn queue(&mut self, kind: FinalKind, id: u32) {
        let other = |entry: &Entry| (entry.kind, entry.id) != (kind, id);
        self.young.retain(other);
        self.old.retain(other);
        if !self.queued.contains(&(kind, id)) {
            self.queued.push((kind, id));
        }
    }

    /// Queue the host payloads step 6 found dead, `ids` from the table's
    /// prune, which answers each payload once, the first time it finds its
    /// owner dead, and a payload is never registered: so none is in the
    /// lists or queued already, and the batch skips [`Self::queue`]'s
    /// search, linear in the lists, which thousands of payloads dying in
    /// one major would pay for each. Check builds check both, in linear
    /// time. A collector's prune calls it, and so does an embedder whose
    /// own table it prunes (core's, until 5a.12c).
    pub fn queue_found(&mut self, ids: &[u32]) {
        #[cfg(any(test, debug_assertions, feature = "gc-check"))]
        {
            let payload = |entry: &Entry| entry.kind == FinalKind::HostPayload;
            assert!(
                !self.young.iter().chain(&self.old).any(payload),
                "a host payload registered"
            );
            let mut seen: std::collections::HashSet<u32> = self
                .queued
                .iter()
                .filter(|&&(kind, _)| kind == FinalKind::HostPayload)
                .map(|&(_, id)| id)
                .collect();
            assert!(
                ids.iter().all(|&id| seen.insert(id)),
                "a payload queued twice"
            );
        }
        self.queued
            .extend(ids.iter().map(|&id| (FinalKind::HostPayload, id)));
    }

    /// The queued entries, taken out in id order, then kind order (core's
    /// drain's order, `heap/finalize.rs`).
    pub fn drain(&mut self) -> Vec<(FinalKind, u32)> {
        let mut queued = std::mem::take(&mut self.queued);
        queued.sort_unstable_by_key(|&(kind, id)| (id, kind));
        queued
    }

    /// Teardown (F5): queue every registered entry, then drain.
    pub fn drain_all(&mut self) -> Vec<(FinalKind, u32)> {
        self.queue_all();
        self.drain()
    }

    /// Teardown's first half, for an embedder that queues under one borrow
    /// and drains once it is released (core's `teardown`): queue every
    /// registered entry, leaving none to name an object the teardown frees.
    pub fn queue_all(&mut self) {
        let all = self.young.drain(..).chain(self.old.drain(..));
        self.queued.extend(all.map(|entry| (entry.kind, entry.id)));
    }

    /// The entries queued for the next drain, in the order they were
    /// queued: a collection's classification appends to it, so an embedder
    /// that classifies reads what one queued from the length before it.
    pub fn queued(&self) -> &[(FinalKind, u32)] {
        &self.queued
    }

    /// Every registered entry, young then old: its object, kind and id.
    /// For an embedder's check build, which reads a dead entry's slot once
    /// a collector's classification has queued it (core's, from 5a.12c,
    /// when step 7 runs inside `MarkRegion`'s major).
    #[doc(hidden)]
    pub fn registered(&self) -> impl Iterator<Item = (Word, FinalKind, u32)> + '_ {
        (self.young.iter().chain(&self.old)).map(|entry| (entry.object, entry.kind, entry.id))
    }

    /// How many entries each list holds.
    pub fn counts(&self) -> FinalCounts {
        FinalCounts {
            young: self.young.len(),
            old: self.old.len(),
            queued: self.queued.len(),
        }
    }

    /// A major's classification (§9.9 step 7): every entry whose object
    /// `live` says is dead is queued; a young one found live becomes old.
    /// `live` is asked about each entry's object, kind and id, the last two
    /// for an embedder's check of a dead entry (core's check build reads
    /// the object's slot). Answers how many it queued. A collector calls it
    /// once its marking is complete, and so does an embedder whose own
    /// collector marks (core's, until 5a.12c): a wrong answer queues a live
    /// object's entry or keeps a dead one's, never anything unsound.
    pub fn classify_major(&mut self, mut live: impl FnMut(Word, FinalKind, u32) -> bool) -> u64 {
        let Self { young, old, queued } = self;
        let before = queued.len();
        old.retain(|entry| {
            let keep = live(entry.object, entry.kind, entry.id);
            if !keep {
                queued.push((entry.kind, entry.id));
            }
            keep
        });
        for entry in young.drain(..) {
            if live(entry.object, entry.kind, entry.id) {
                old.push(entry);
            } else {
                queued.push((entry.kind, entry.id));
            }
        }
        (queued.len() - before) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(n: u64) -> Word {
        Word::from_raw(n << 4 | 0b0100)
    }

    #[test]
    fn the_registered_entries_are_listed_young_then_old() {
        let mut registry = FinalRegistry::default();
        registry.register(word(1), FinalKind::Port, 1);
        registry.classify_major(|_, _, _| true);
        registry.register(word(2), FinalKind::Port, 2);
        let listed: Vec<_> = registry.registered().collect();
        assert_eq!(
            listed,
            [(word(2), FinalKind::Port, 2), (word(1), FinalKind::Port, 1)]
        );
    }

    /// A major queues the dead of both lists, and turns the live young old.
    #[test]
    fn a_major_queues_the_dead_and_ages_the_live() {
        let mut r = FinalRegistry::default();
        for n in 0..4 {
            r.register(word(n), FinalKind::Port, n as u32);
        }
        assert_eq!(
            r.counts(),
            FinalCounts {
                young: 4,
                old: 0,
                queued: 0
            }
        );
        let dead = [word(1), word(3)];
        assert_eq!(r.classify_major(|w, _, _| !dead.contains(&w)), 2);
        assert_eq!(
            r.counts(),
            FinalCounts {
                young: 0,
                old: 2,
                queued: 2
            }
        );
        r.register(word(9), FinalKind::Foreign, 9);
        assert_eq!(
            r.counts(),
            FinalCounts {
                young: 1,
                old: 2,
                queued: 2
            }
        );
        // Old entry 0 dies, young 9 lives.
        assert_eq!(r.classify_major(|w, _, _| w != word(0)), 1);
        assert_eq!(
            r.counts(),
            FinalCounts {
                young: 0,
                old: 2,
                queued: 3
            }
        );
        assert_eq!(
            r.drain(),
            [
                (FinalKind::Port, 0),
                (FinalKind::Port, 1),
                (FinalKind::Port, 3)
            ]
        );
        assert_eq!(r.counts().queued, 0);
    }

    /// The drain is in id order, then kind order, whatever order the
    /// entries were queued in.
    #[test]
    fn the_drain_is_in_id_order() {
        let mut r = FinalRegistry::default();
        for (kind, id) in [
            (FinalKind::HostPayload, 7),
            (FinalKind::Port, 7),
            (FinalKind::Thread, 2),
            (FinalKind::Port, 5),
        ] {
            r.queue(kind, id);
        }
        assert_eq!(
            r.drain(),
            [
                (FinalKind::Thread, 2),
                (FinalKind::Port, 5),
                (FinalKind::Port, 7),
                (FinalKind::HostPayload, 7),
            ]
        );
    }

    /// Teardown answers every entry once: registered, aged and queued.
    #[test]
    fn drain_all_answers_every_entry_once() {
        let mut r = FinalRegistry::default();
        for n in 0..3 {
            r.register(word(n), FinalKind::Port, n as u32);
        }
        r.classify_major(|w, _, _| w != word(2));
        r.register(word(5), FinalKind::CodeUnit, 5);
        assert_eq!(
            r.drain_all(),
            [
                (FinalKind::Port, 0),
                (FinalKind::Port, 1),
                (FinalKind::Port, 2),
                (FinalKind::CodeUnit, 5),
            ]
        );
        assert_eq!(r.counts(), FinalCounts::default());
    }

    /// Queuing a registered entry takes it off its list, young or old, so
    /// a later collection that finds its object dead does not queue it
    /// again; it takes only the entry of that kind and id; and queuing
    /// twice queues once.
    #[test]
    fn queuing_a_registered_entry_unregisters_it() {
        let mut r = FinalRegistry::default();
        r.register(word(1), FinalKind::Thread, 1);
        r.register(word(4), FinalKind::Thread, 4);
        r.classify_major(|_, _, _| true);
        assert_eq!(
            r.counts(),
            FinalCounts {
                young: 0,
                old: 2,
                queued: 0
            }
        );
        r.register(word(2), FinalKind::Port, 1);
        r.register(word(3), FinalKind::Thread, 2);
        // Old (Thread, 1) and young (Thread, 2) leave their lists.
        r.queue(FinalKind::Thread, 1);
        r.queue(FinalKind::Thread, 1);
        r.queue(FinalKind::Thread, 2);
        assert_eq!(
            r.counts(),
            FinalCounts {
                young: 1,
                old: 1,
                queued: 2
            }
        );
        assert_eq!(r.classify_major(|_, _, _| false), 2);
        assert_eq!(
            r.drain(),
            [
                (FinalKind::Port, 1),
                (FinalKind::Thread, 1),
                (FinalKind::Thread, 2),
                (FinalKind::Thread, 4),
            ]
        );
    }

    /// The batch path queues what step 6 found as host payloads, after
    /// what is queued already, and checks the table's promise: no id twice,
    /// in the batch or across batches, and no payload registered.
    #[test]
    fn queue_found_appends_payloads_and_refuses_a_second_queuing() {
        let mut finals = FinalRegistry::default();
        finals.queue(FinalKind::Port, 3);
        finals.queue_found(&[3, 1]);
        assert_eq!(
            finals.drain(),
            [
                (FinalKind::HostPayload, 1),
                (FinalKind::Port, 3),
                (FinalKind::HostPayload, 3),
            ]
        );
        let twice = |ids: &'static [u32], earlier: &'static [u32]| {
            std::panic::catch_unwind(move || {
                let mut finals = FinalRegistry::default();
                finals.queue_found(earlier);
                finals.queue_found(ids);
            })
            .is_err()
        };
        assert!(twice(&[2, 2], &[]), "a batch naming an id twice");
        assert!(twice(&[2], &[2]), "an id queued by an earlier batch");
        assert!(!twice(&[2], &[4]));
        let registered = std::panic::catch_unwind(|| {
            let mut finals = FinalRegistry::default();
            finals.register(Word::from_raw(0), FinalKind::HostPayload, 9);
            finals.queue_found(&[1]);
        });
        assert!(registered.is_err(), "a registered payload");
    }
}
