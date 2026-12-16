//! The collector's side of host payloads (`PRD/GC_PRD.md` §9.5, §14; 5a.7's
//! PR 3, #1053): what the marker asks of the embedder's payload table, so
//! that a payload's edges are traced inside step 2's one fixpoint, beside
//! the ephemerons, and a payload whose owner died is queued at step 6.
//!
//! [`HostTable`] is the model's ([`ObjectModel::Hosts`], Q-W1 (b) on #1053,
//! the owner's ruling of 2026-12-15), and the embedder lends one to a
//! collection through the [`WeakRegistry`](crate::WeakRegistry), which
//! borrows it: core keeps its table in an `Rc` that every tree-walker call
//! reads. A model with no payloads names `()`, which holds none. A marking
//! that meets a host payload with no table lent reports itself incomplete.
//! The contract's form is 4f's typed slab in the embedder, behind
//! `host(id)` (T2-4 (b) on #1052, reaffirmed as Q4).

use crate::host::HostId;
use crate::layout::ObjectModel;
use crate::visit::SlotVisitor;
use crate::word::Word;

/// The embedder's payload table, as the collector reads it.
///
/// A table answers for the entries it holds and has not queued: a word that
/// names an entry queued for its drain, or no entry, decodes to nothing, so
/// a payload is never traced between its queuing and its drop (core's
/// `HostPayloadTable`, `heap/host_payloads.rs`).
///
/// **A payload is reached only through its owner.** An id comes to the
/// marker from its owner object, by the object's host field or its trace's
/// [`SlotVisitor::host`], never from another payload's trace, since step 6
/// judges a payload by its owner's mark alone: a payload another reached
/// would be traced at step 2 and queued at step 6 (core's `check_owner`
/// refuses the shape, and the marker asserts it in check and test builds).
/// So every id the marker sees is current, and it keeps each payload once
/// by its slot.
///
/// # Safety
///
/// The collector frees what no edge reaches, so a table must answer truly:
/// `trace` reports every value the payload holds, and `id_of` answers the
/// payload of each word that names a live one. A payload whose edges go
/// unreported is a use after free once the collection sweeps.
pub unsafe trait HostTable<M: ObjectModel> {
    /// The payload a host field's `word` names, where it names one the
    /// table holds and has not queued.
    fn id_of(&self, word: Word) -> Option<HostId>;

    /// Report the values the payload `id` names holds to `visitor`, as a
    /// root provider reports its own: one held in the heap as a slot, one
    /// held by copy as pinned; never a payload's id. A stale id, or one of
    /// a queued entry, is an embedder's bug, which a check build's table
    /// refuses where it is used.
    fn trace(&self, id: HostId, visitor: &mut dyn SlotVisitor<M>);

    /// Queue each payload whose owner `live` answers dead, for the
    /// embedder's drain, and answer their slots (§9.9's step 6). A payload
    /// queued already is not queued again.
    fn prune(&mut self, live: &mut dyn FnMut(Word) -> bool) -> Vec<u32>;
}

// SAFETY: it holds no payload, so it has no edge to report, and names none.
unsafe impl<M: ObjectModel> HostTable<M> for () {
    fn id_of(&self, _: Word) -> Option<HostId> {
        None
    }

    fn trace(&self, id: HostId, _: &mut dyn SlotVisitor<M>) {
        unreachable!("traced {id:?} in a model with no payload table")
    }

    fn prune(&mut self, _: &mut dyn FnMut(Word) -> bool) -> Vec<u32> {
        Vec::new()
    }
}

/// A payload table for the tests: each payload holds words, reported as
/// pinned, and counts its traces; a field names a payload by fixnum `slot`.
/// `TestModel`'s [`ObjectModel::Hosts`], so public with it.
#[cfg(any(test, feature = "test-model"))]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the tests' table: only the crate's tests read it")
)]
pub mod test_table {
    use super::*;
    use crate::host::Generation;

    /// One payload.
    #[derive(Debug)]
    pub(crate) struct Payload {
        /// The heap object whose host field names it.
        pub(crate) owner: Word,
        /// What it holds.
        pub(crate) words: Vec<Word>,
        generation: Generation,
        queued: bool,
        /// How many times it was traced.
        pub(crate) traces: std::cell::Cell<u32>,
    }

    impl Payload {
        /// Mark it queued, as a prune would.
        pub(crate) fn queue_for_test(&mut self) {
            self.queued = true;
        }
    }

    /// The table.
    #[derive(Debug, Default)]
    pub struct TestHosts {
        pub(crate) entries: Vec<Option<Payload>>,
        next: Generation,
        /// Payloads the drain dropped.
        pub(crate) dropped: usize,
    }

    impl TestHosts {
        /// A payload owned by `owner` holding `words`: its id, and the word
        /// a host field names it by.
        pub(crate) fn add(&mut self, owner: Word, words: Vec<Word>) -> (HostId, Word) {
            let index = self.entries.len() as u32;
            let generation = self.next.advance();
            self.entries.push(Some(Payload {
                owner,
                words,
                generation,
                queued: false,
                traces: std::cell::Cell::new(0),
            }));
            (HostId::from_parts(index, generation), Self::word(index))
        }

        /// The word a host field names slot `index` by: fixnum `index`.
        pub(crate) fn word(index: u32) -> Word {
            Word::from_raw(u64::from(index) << 3)
        }

        /// The payload in slot `index`.
        pub(crate) fn get(&self, index: u32) -> &Payload {
            self.entries[index as usize].as_ref().expect("a payload")
        }

        /// The payload in slot `index`, to change.
        pub(crate) fn get_mut(&mut self, index: u32) -> &mut Payload {
            self.entries[index as usize].as_mut().expect("a payload")
        }

        /// Whether slot `index` is queued.
        pub(crate) fn queued(&self, index: u32) -> bool {
            self.get(index).queued
        }

        /// The embedder's drain: drop the queued payloads of `indices`.
        pub(crate) fn drain(&mut self, indices: &[u32]) {
            for &i in indices {
                let entry = self.entries[i as usize].take().expect("a queued payload");
                assert!(entry.queued, "drained a payload that was not queued");
                self.dropped += 1;
            }
        }

        /// How many times slot `index` was traced.
        pub(crate) fn traces(&self, index: u32) -> u32 {
            self.get(index).traces.get()
        }
    }

    // SAFETY: test-only. `trace` reports every word a payload holds, and
    // `id_of` answers each slot it holds and has not queued.
    unsafe impl<M: ObjectModel> HostTable<M> for TestHosts {
        fn id_of(&self, word: Word) -> Option<HostId> {
            if word.raw() & 0b111 != 0 {
                return None;
            }
            let index = u32::try_from(word.raw() >> 3).ok()?;
            let entry = self.entries.get(index as usize)?.as_ref()?;
            (!entry.queued).then(|| HostId::from_parts(index, entry.generation))
        }

        fn trace(&self, id: HostId, visitor: &mut dyn SlotVisitor<M>) {
            // As a check build's table: a stale or queued id panics.
            let Some(Some(entry)) = self.entries.get(id.index() as usize) else {
                panic!("traced the id of no payload: {id:?}");
            };
            assert!(
                !entry.queued && entry.generation == id.generation(),
                "traced a queued payload, or a stale id: {id:?}"
            );
            entry.traces.set(entry.traces.get() + 1);
            for &word in &entry.words {
                visitor.pinned(word);
            }
        }

        fn prune(&mut self, live: &mut dyn FnMut(Word) -> bool) -> Vec<u32> {
            let mut queued = Vec::new();
            for (i, entry) in self.entries.iter_mut().enumerate() {
                if let Some(entry) = entry
                    && !entry.queued
                    && !live(entry.owner)
                {
                    entry.queued = true;
                    queued.push(i as u32);
                }
            }
            queued
        }
    }
}
