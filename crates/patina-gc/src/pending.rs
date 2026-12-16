//! Ephemerons waiting on their keys, by the key's word (5a.12b, #1053,
//! #609): the pending set for a key that has no metadata byte to hold
//! `KEYHINT`, an arena object's until #1057.
//!
//! A marker that meets an ephemeron whose key is not marked yet parks it
//! here, under the key's word ([`PendingKeys::park`]). When it marks an
//! object it wakes that object's waiters ([`PendingKeys::wake`]), which
//! join a queue it resolves inside the same fixpoint
//! ([`PendingKeys::next_woken`]): each ephemeron is looked at once when
//! met and once when woken, in whichever order the program built the
//! chain, where a round-based fixpoint rescans the whole pending set each
//! round, n rounds on a chain built against its marking order. What no
//! mark woke has a dead key ([`PendingKeys::take_unwoken`]).
//!
//! This departs from PRD §9.5's mechanism, the `KEYHINT` bit and a chain
//! through the ephemerons' link words, which the marker uses for its own
//! space (`space/marker.rs`). A key whose word the space refuses has no
//! byte for the bit, and an arena ephemeron no link word; the map takes
//! both, at a hash probe per object marked while a key waits. `KEYHINT`
//! replaces it in production at #1057.

use crate::word::Word;
use rustc_hash::FxHashMap;

/// The end of a chain of waiters.
const END: u32 = u32::MAX;

/// What a marking parked and woke ([`PendingKeys::counts`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PendingCounts {
    /// Ephemerons parked to wait on a key.
    pub parked: u64,
    /// Keys whose waiters a mark woke: one per key, however many wait.
    pub keys_woken: u64,
    /// Ephemerons [`PendingKeys::next_woken`] answered.
    pub woken: u64,
}

/// The waiters of each key not marked yet, for one marking.
///
/// A key is any word the marker can test: two words name the same key
/// when they are the same word. Each key's waiters are a chain through a
/// side table, newest first, so parking allocates nothing per key beyond
/// the map's entry.
#[derive(Debug, Default)]
pub struct PendingKeys {
    /// Each waiting key's word, with the newest waiter's index in
    /// `waiters`.
    heads: FxHashMap<u64, u32>,
    /// Every waiter parked this marking, with the index of the one parked
    /// on the same key before it, or [`END`].
    waiters: Vec<(Word, u32)>,
    /// The chains a mark woke, each at the waiter [`Self::next_woken`]
    /// answers next.
    woken: Vec<u32>,
    counts: PendingCounts,
}

impl PendingKeys {
    /// No key waits: what a marker asks before each [`Self::wake`], so that
    /// a heap with no ephemeron pending pays a load and a branch per object
    /// it marks, and no probe.
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.heads.is_empty()
    }

    /// Park `waiter` until `key` is marked. The marker parks an ephemeron
    /// once, when it first meets it, and only while its key is unmarked.
    pub fn park(&mut self, key: Word, waiter: Word) {
        let at = u32::try_from(self.waiters.len()).expect("fewer than 2³² waiters a marking");
        let next = self.heads.insert(key.raw(), at).unwrap_or(END);
        self.waiters.push((waiter, next));
        self.counts.parked += 1;
    }

    /// `key` was marked: its waiters, if any, join the queue
    /// [`Self::next_woken`] answers, and it waits no more.
    #[inline]
    pub fn wake(&mut self, key: Word) {
        if let Some(head) = self.heads.remove(&key.raw()) {
            self.woken.push(head);
            self.counts.keys_woken += 1;
        }
    }

    /// The next waiter whose key a mark woke, or `None` when every woken
    /// chain is resolved. A marker traces its datum, which may mark another
    /// key and wake more, so it asks again until this answers `None` and
    /// its other work is done too.
    #[inline]
    pub fn next_woken(&mut self) -> Option<Word> {
        let at = self.woken.pop()?;
        let (waiter, next) = self.waiters[at as usize];
        if next != END {
            self.woken.push(next);
        }
        self.counts.woken += 1;
        Some(waiter)
    }

    /// The waiters no mark woke, each with the key it waits on, whose keys
    /// are dead, once the fixpoint is over: the ephemerons to break. Leaves
    /// the set empty for the next marking.
    ///
    /// # Panics
    ///
    /// If a woken chain is unresolved: its waiters' keys are live, and
    /// breaking them would be the unsound direction.
    pub fn take_unwoken(&mut self) -> Vec<(Word, Word)> {
        assert!(
            self.woken.is_empty(),
            "the fixpoint left woken ephemerons unresolved"
        );
        let mut dead = Vec::new();
        for (key, head) in self.heads.drain() {
            let mut at = head;
            while at != END {
                let (waiter, next) = self.waiters[at as usize];
                dead.push((Word::from_raw(key), waiter));
                at = next;
            }
        }
        self.waiters.clear();
        dead
    }

    /// Give up a marking that ends early (a panic, or a marker dropped
    /// before its break): the keys still waited on, and every waiter
    /// parked this marking, woken or not, for the marker to put at rest.
    /// Never panics. Leaves the set empty.
    pub fn abandon(&mut self) -> (Vec<Word>, Vec<Word>) {
        let keys = self
            .heads
            .drain()
            .map(|(key, _)| Word::from_raw(key))
            .collect();
        let waiters = self.waiters.drain(..).map(|(waiter, _)| waiter).collect();
        self.woken.clear();
        (keys, waiters)
    }

    /// What this marking parked and woke.
    pub fn counts(&self) -> PendingCounts {
        self.counts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(n: u64) -> Word {
        Word::from_raw(n)
    }

    fn drain(keys: &mut PendingKeys) -> Vec<u64> {
        std::iter::from_fn(|| keys.next_woken())
            .map(Word::raw)
            .collect()
    }

    /// A key's waiters wake together, once, when it is marked; another
    /// key's stay, and are what is left to break.
    #[test]
    fn a_key_wakes_its_waiters_and_only_its_own() {
        let mut keys = PendingKeys::default();
        assert!(keys.is_empty());
        keys.park(w(0x10), w(1));
        keys.park(w(0x20), w(2));
        keys.park(w(0x10), w(3));
        assert!(!keys.is_empty());
        keys.wake(w(0x10));
        let mut woken = drain(&mut keys);
        woken.sort_unstable();
        assert_eq!(woken, [1, 3]);
        keys.wake(w(0x10));
        assert_eq!(drain(&mut keys), [] as [u64; 0], "a key wakes once");
        keys.wake(w(0x30));
        assert_eq!(drain(&mut keys), [] as [u64; 0], "no waiter, nothing");
        assert_eq!(keys.take_unwoken(), [(w(0x20), w(2))]);
        assert!(keys.is_empty());
        assert_eq!(
            keys.counts(),
            PendingCounts {
                parked: 3,
                keys_woken: 1,
                woken: 2,
            }
        );
    }

    /// A waiter woken may wake another key before its chain is done: both
    /// chains are resolved, and every waiter is answered once.
    #[test]
    fn chains_woken_while_another_resolves_are_all_answered() {
        let mut keys = PendingKeys::default();
        for i in 0..4 {
            keys.park(w(0x10), w(i));
            keys.park(w(0x20), w(10 + i));
        }
        keys.wake(w(0x10));
        let mut answered = Vec::new();
        while let Some(waiter) = keys.next_woken() {
            if waiter.raw() == 2 {
                keys.wake(w(0x20));
            }
            answered.push(waiter.raw());
        }
        answered.sort_unstable();
        assert_eq!(answered, [0, 1, 2, 3, 10, 11, 12, 13]);
        assert!(keys.take_unwoken().is_empty());
    }

    /// A marking given up early answers what waits and what was parked, and
    /// leaves nothing behind, whatever was woken.
    #[test]
    fn an_abandoned_marking_answers_everything_parked() {
        let mut keys = PendingKeys::default();
        keys.park(w(0x10), w(1));
        keys.park(w(0x20), w(2));
        keys.wake(w(0x10));
        let (waiting, mut parked) = keys.abandon();
        parked.sort_unstable_by_key(|w| w.raw());
        assert_eq!(waiting, [w(0x20)]);
        assert_eq!(parked, [w(1), w(2)]);
        assert!(keys.is_empty());
        assert_eq!(keys.next_woken(), None);
    }

    /// Breaking while a woken chain waits to be resolved is refused.
    #[test]
    #[should_panic(expected = "unresolved")]
    fn an_unresolved_woken_chain_is_not_broken() {
        let mut keys = PendingKeys::default();
        keys.park(w(0x10), w(1));
        keys.wake(w(0x10));
        keys.take_unwoken();
    }
}
