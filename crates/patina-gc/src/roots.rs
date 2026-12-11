//! The root providers registered with a heap (#682, `PRD/GC_PRD.md` §14):
//! every provider that outlives one collection, traced by each collection of
//! the heap beside the state the running machine lends it.
//!
//! A registration lasts as long as its [`RootToken`]. The token holds the
//! set weakly, so a token kept past its heap holds nothing, and a heap kept
//! past its tokens has no providers left.
//!
//! Core's until 5a.3 (#1053), which moved it here generic over the
//! [`ObjectModel`], with the provider trait it holds
//! ([`RootProvider`]); core names it through aliases
//! for its model (`patina_core::RootSet`, `patina_core::RootToken`).

use std::fmt;
use std::rc::{Rc, Weak};

use crate::layout::ObjectModel;
use crate::table::HeapTable;
use crate::visit::RootProvider;

/// The providers registered with one heap. Each collection traces a copy of
/// the list taken as it starts, so a token dropped while one runs, by a
/// payload the sweep drops, takes its provider out of the next collection,
/// not out of this one.
///
/// A table the heap keeps in Rust, behind [`HeapTable`] (#687): a provider's
/// own code — its `ready`, its drop — runs after the access ends.
pub struct RootSet<M: ObjectModel> {
    state: HeapTable<Providers<M>>,
}

struct Providers<M: ObjectModel> {
    /// Each registered provider, with its registration's id.
    list: Vec<(u64, Rc<dyn RootProvider<M>>)>,
    /// The id the next registration takes.
    next_id: u64,
}

// Written by hand, as `Providers`' is: a derive would bound `M: Default`,
// which a model need not be (core's `CoreModel` is an empty enum).
impl<M: ObjectModel> Default for RootSet<M> {
    fn default() -> Self {
        Self {
            state: HeapTable::default(),
        }
    }
}

impl<M: ObjectModel> Default for Providers<M> {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            next_id: 0,
        }
    }
}

impl<M: ObjectModel> RootSet<M> {
    /// Register `provider`: every collection of this heap traces it until
    /// the token returned is dropped.
    pub fn register(self: &Rc<Self>, provider: Box<dyn RootProvider<M>>) -> RootToken<M> {
        let provider = Rc::from(provider);
        let id = self.state.with_mut(|state| {
            let id = state.next_id;
            state.next_id += 1;
            state.list.push((id, provider));
            id
        });
        RootToken {
            set: Rc::downgrade(self),
            id,
        }
    }

    /// Whether every registered provider can report its roots now
    /// ([`RootProvider::ready`]). Each is asked outside the table's access,
    /// one at a time, rather than through a copy of the list: a safe point
    /// asks at every poll while a collection waits.
    ///
    /// The embedder's collector's (core's safe points); hidden, since
    /// nothing else asks.
    #[doc(hidden)]
    pub fn ready(&self) -> bool {
        let mut index = 0;
        while let Some(provider) = self
            .state
            .with(|state| state.list.get(index).map(|(_, p)| Rc::clone(p)))
        {
            if !provider.ready() {
                return false;
            }
            index += 1;
        }
        true
    }

    /// How many providers are registered now: a test's way to see that a
    /// registration lasted no longer than it should (a compilation's literal
    /// pool, #705).
    pub fn registered(&self) -> usize {
        self.state.with(|state| state.list.len())
    }

    /// The providers registered now, for one collection: the embedder's
    /// collector's (core's), hidden, as [`Self::ready`] is.
    #[doc(hidden)]
    pub fn snapshot(&self) -> Vec<Rc<dyn RootProvider<M>>> {
        self.state
            .with(|state| state.list.iter().map(|(_, p)| Rc::clone(p)).collect())
    }

    fn unregister(&self, id: u64) {
        let removed = self.state.with_mut(|state| {
            let position = state.list.iter().position(|&(i, _)| i == id);
            position.map(|position| state.list.remove(position))
        });
        // Dropped after the access ends: a provider's drop may unregister
        // another.
        drop(removed);
    }
}

impl<M: ObjectModel> fmt::Debug for RootSet<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let registered = self.state.with(|state| state.list.len());
        write!(f, "RootSet({registered} registered)")
    }
}

/// A provider's registration with a heap's [`RootSet`]. Dropping it
/// unregisters the provider.
#[must_use = "dropping the token unregisters its provider at once"]
pub struct RootToken<M: ObjectModel> {
    set: Weak<RootSet<M>>,
    id: u64,
}

impl<M: ObjectModel> Drop for RootToken<M> {
    fn drop(&mut self) {
        if let Some(set) = self.set.upgrade() {
            set.unregister(self.id);
        }
    }
}

impl<M: ObjectModel> fmt::Debug for RootToken<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RootToken({})", self.id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::HostId;
    use crate::slot::HeapSlot;
    use crate::test_model::TestModel;
    use crate::visit::{RootPass, SlotVisitor};
    use crate::word::{Address, Word};
    use std::cell::Cell;

    /// Records the words it is shown pinned.
    #[derive(Default)]
    struct Pins {
        words: Vec<Word>,
        walks: (),
    }

    // SAFETY: test-only. It stores into no slot, answers its own walk state,
    // and lends no heap.
    unsafe impl SlotVisitor<TestModel> for Pins {
        fn slot(&mut self, _: &HeapSlot) {
            unreachable!("the providers here report no slot")
        }
        fn pinned(&mut self, word: Word) {
            self.words.push(word);
        }
        fn host(&mut self, _: HostId) {
            unreachable!("no host payload is reported here")
        }
        fn ephemeron(&mut self, _: Address, _: &HeapSlot, _: &HeapSlot) {
            unreachable!("no ephemeron is reported here")
        }
        fn walks(&mut self) -> &mut () {
            &mut self.walks
        }
    }

    /// A provider that pins its word, records the pass it was traced for,
    /// and is ready as its cell says.
    struct Rec {
        word: Word,
        pass: Rc<Cell<Option<RootPass>>>,
        ready: Rc<Cell<bool>>,
    }

    impl Rec {
        fn new(word: u64) -> Self {
            Self {
                word: Word::from_raw(word),
                pass: Rc::default(),
                ready: Rc::new(Cell::new(true)),
            }
        }
    }

    // SAFETY: test-only. It reports the one value it holds, pinned, and
    // keeps nothing of the visitor.
    unsafe impl RootProvider<TestModel> for Rec {
        fn trace_roots(&self, pass: RootPass, visitor: &mut dyn SlotVisitor<TestModel>) {
            self.pass.set(Some(pass));
            visitor.pinned(self.word);
        }
        fn ready(&self) -> bool {
            self.ready.get()
        }
    }

    /// A provider that holds another's registration, so its drop
    /// unregisters that one.
    struct HoldsToken {
        _held: RootToken<TestModel>,
    }

    // SAFETY: test-only. It holds no value, so reports none, and keeps
    // nothing of the visitor.
    unsafe impl RootProvider<TestModel> for HoldsToken {
        fn trace_roots(&self, _pass: RootPass, _visitor: &mut dyn SlotVisitor<TestModel>) {}
    }

    /// The set's snapshot is every provider registered, in order, and each
    /// is traced for the pass its collector gives it.
    #[test]
    fn a_registered_provider_is_traced_with_the_pass_given() {
        let set: Rc<RootSet<TestModel>> = Rc::default();
        let (first, second) = (Rec::new(0x11), Rec::new(0x22));
        let (first_pass, second_pass) = (Rc::clone(&first.pass), Rc::clone(&second.pass));
        let _first = set.register(Box::new(first));
        let _second = set.register(Box::new(second));
        assert_eq!(set.registered(), 2);
        let mut visitor = Pins::default();
        let snapshot = set.snapshot();
        assert_eq!(snapshot.len(), 2);
        snapshot[0].trace_roots(RootPass::Minor, &mut visitor);
        snapshot[1].trace_roots(RootPass::Major, &mut visitor);
        assert_eq!(visitor.words, [Word::from_raw(0x11), Word::from_raw(0x22)]);
        assert_eq!(first_pass.get(), Some(RootPass::Minor));
        assert_eq!(second_pass.get(), Some(RootPass::Major));
    }

    /// The set is ready only while every provider registered is: one that
    /// is not, wherever it is in the list, holds a collection back.
    #[test]
    fn not_ready_while_any_registered_provider_is_not() {
        let set: Rc<RootSet<TestModel>> = Rc::default();
        assert!(set.ready(), "an empty set is ready");
        let (first, last) = (Rec::new(1), Rec::new(2));
        let (first_ready, last_ready) = (Rc::clone(&first.ready), Rc::clone(&last.ready));
        let _first = set.register(Box::new(first));
        let _last = set.register(Box::new(last));
        assert!(set.ready());
        last_ready.set(false);
        assert!(!set.ready(), "the last provider is not ready");
        last_ready.set(true);
        first_ready.set(false);
        assert!(!set.ready(), "the first provider is not ready");
        first_ready.set(true);
        assert!(set.ready());
    }

    /// Dropping a token takes its provider, and only its provider, out of
    /// the set, and drops it.
    #[test]
    fn a_dropped_token_unregisters() {
        let set: Rc<RootSet<TestModel>> = Rc::default();
        let kept = Rec::new(1);
        let dropped = Rec::new(2);
        let dropped_pass = Rc::clone(&dropped.pass);
        let _kept = set.register(Box::new(kept));
        let token = set.register(Box::new(dropped));
        assert_eq!(set.registered(), 2);
        assert_eq!(Rc::strong_count(&dropped_pass), 2);
        drop(token);
        assert_eq!(set.registered(), 1);
        assert_eq!(
            Rc::strong_count(&dropped_pass),
            1,
            "the provider was dropped"
        );
        let mut visitor = Pins::default();
        for provider in set.snapshot() {
            provider.trace_roots(RootPass::Major, &mut visitor);
        }
        assert_eq!(visitor.words, [Word::from_raw(1)]);
        assert_eq!(format!("{set:?}"), "RootSet(1 registered)");
    }

    /// A token kept past its set holds nothing, and drops harmlessly; the
    /// set took its providers with it.
    #[test]
    fn a_token_that_outlives_its_set_drops_harmlessly() {
        let set: Rc<RootSet<TestModel>> = Rc::default();
        let provider = Rec::new(1);
        let pass = Rc::clone(&provider.pass);
        let token = set.register(Box::new(provider));
        assert_eq!(format!("{token:?}"), "RootToken(0)");
        drop(set);
        assert_eq!(Rc::strong_count(&pass), 1, "the set dropped its provider");
        drop(token);
    }

    /// A provider whose drop unregisters another is dropped after the
    /// set's access ends: inside it, the second unregistration would be a
    /// nested access, which panics.
    #[test]
    fn a_provider_unregistered_from_a_drop_is_dropped_after_the_access() {
        let set: Rc<RootSet<TestModel>> = Rc::default();
        let inner = set.register(Box::new(Rec::new(1)));
        let outer = set.register(Box::new(HoldsToken { _held: inner }));
        assert_eq!(set.registered(), 2);
        drop(outer);
        assert_eq!(
            set.registered(),
            0,
            "both went, the second by the first's drop"
        );
    }
}
