//! The collector's side of host payloads (`PRD/GC_PRD.md` §9.5, §14; 5a.7's
//! PR 3, #1053): what the marker asks of the embedder's payload table, so
//! that a payload's edges are traced inside step 2's one fixpoint, beside
//! the ephemerons, and a payload whose owner died is queued at step 6.
//!
//! [`HostEdges`] is crate-private until the public contract's form is ruled
//! (Q4, Q-W1 and T2-B on #1053, 5a.7's PR 4): `MarkRegion::major` lends
//! none, so a marking that meets a host payload reports itself incomplete,
//! and only tests lend one, through `MarkRegion::major_with_hosts`.

use crate::host::HostId;
use crate::layout::ObjectModel;
use crate::visit::SlotVisitor;
use crate::word::Word;

/// The embedder's payload table, as the marker reads it.
///
/// A table answers for the entries it holds and has not queued: an id of an
/// entry queued for its drain, or of no entry, decodes to nothing and is
/// traced as nothing, so a payload is never traced between its queuing and
/// its drop (core's `HostPayloadTable`, `heap/host_payloads.rs`).
pub(crate) trait HostEdges<M: ObjectModel> {
    /// The payload a host field's `word` names, where it names one the
    /// table holds and has not queued.
    fn id_of(&self, word: Word) -> Option<HostId>;

    /// Report the edges of the payload `id` names to `visitor`, as a root
    /// provider reports its values: a value it holds in the heap as a slot,
    /// one it holds by copy as pinned, another payload by its id.
    fn trace(&self, id: HostId, visitor: &mut dyn SlotVisitor<M>);

    /// Queue each payload whose owner `live` answers dead, for the
    /// embedder's drain, and answer their slots (§9.9's step 6). A payload
    /// queued already is not queued again.
    fn prune(&mut self, live: &mut dyn FnMut(Word) -> bool) -> Vec<u32>;
}

/// A payload table for the tests: each payload holds words, reported as
/// pinned, and counts its traces; a field names a payload by fixnum `slot`.
#[cfg(test)]
pub(crate) mod test_table {
    use super::*;
    use crate::host::Generation;

    /// One payload.
    #[derive(Debug)]
    pub(crate) struct Payload {
        /// The heap object whose host field names it.
        pub(crate) owner: Word,
        /// What it holds.
        pub(crate) words: Vec<Word>,
        /// Another payload it holds, by id.
        pub(crate) payloads: Vec<HostId>,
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
    pub(crate) struct TestHosts {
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
                payloads: Vec::new(),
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

    impl<M: ObjectModel> HostEdges<M> for TestHosts {
        fn id_of(&self, word: Word) -> Option<HostId> {
            if word.raw() & 0b111 != 0 {
                return None;
            }
            let index = u32::try_from(word.raw() >> 3).ok()?;
            let entry = self.entries.get(index as usize)?.as_ref()?;
            (!entry.queued).then(|| HostId::from_parts(index, entry.generation))
        }

        fn trace(&self, id: HostId, visitor: &mut dyn SlotVisitor<M>) {
            let Some(Some(entry)) = self.entries.get(id.index() as usize) else {
                return;
            };
            if entry.queued || entry.generation != id.generation() {
                return;
            }
            entry.traces.set(entry.traces.get() + 1);
            for &word in &entry.words {
                visitor.pinned(word);
            }
            for &id in &entry.payloads {
                visitor.host(id);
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
