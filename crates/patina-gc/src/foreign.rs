//! A space the marker does not own (5a.12c's groundwork, #1053): the
//! embedder's objects outside the blocks, which `MarkRegion` marks and
//! traces through [`ForeignSpace`] while they last. In production these
//! are core's four arenas, from the switch (5a.12c) until #1057 deletes
//! them and this trait with them.
//!
//! The marker asks the blocks first: a word they validate is theirs, and
//! any other reference goes to the foreign space, whose answer of `None`
//! refuses it. A reference is the model's (`ObjectModel::is_reference`):
//! bit 2 set, or a tag the model names in `ObjectModel::FOREIGN_TAGS`, as
//! core names its arena pair's `011`. A foreign object is marked when it is reached, queued, and
//! traced through the space with the marker as its visitor, so what it
//! reaches is marked wherever it lives. Its ephemerons are the marker's to
//! resolve, by the word of their key, in the same fixpoint as the blocks'
//! (`PendingKeys`): the space only answers what one holds and breaks one
//! when told.
//!
//! **Departures from #1053's sketch of six methods.** The marker keeps a
//! queue of foreign words of its own, unbounded as core's worklist is
//! today, so the space needs no overflow rescan (the sketch's third
//! method); and it adds two, [`ForeignSpace::ephemeron`] and
//! [`ForeignSpace::break_ephemeron`], since an arena ephemeron has no
//! slots to lend through `SlotVisitor::ephemeron`.
//!
//! `#[doc(hidden)]` and outside the contract that stage 6 freezes: no
//! embedder but core implements it, and nothing in the `Collector` contract
//! names it (#1053's risk on the trait's width).

use crate::layout::ObjectModel;
use crate::visit::SlotVisitor;
use crate::word::Word;

/// The embedder's objects outside the blocks, as the marker reaches them
/// during one major.
///
/// # Safety
///
/// The marker frees nothing on its say-so, but breaks what it says is an
/// unreached ephemeron, and the embedder's sweep frees what it left
/// unmarked. So an implementation:
///
/// 1. answers [`Self::mark`] `Some(true)` exactly once for each object it
///    holds that a marking reaches, the first time, and `Some(false)` for
///    one it has marked since, and answers `None` only for a word that
///    names none of its objects;
/// 2. reports to the visitor, from [`Self::trace`], every value the object
///    holds that keeps another alive, except an ephemeron's key and datum,
///    which [`Self::ephemeron`] answers instead and [`Self::trace`] does
///    not report;
/// 3. answers [`Self::is_marked`] as its marks stand, for its own objects
///    alone;
/// 4. frees, at [`Self::sweep`], only objects no mark reached this major.
#[doc(hidden)]
pub unsafe trait ForeignSpace<M: ObjectModel> {
    /// Mark the object `word` names: `Some(true)` where this marked it,
    /// `Some(false)` where it was marked already, `None` where the word
    /// names no object of this space.
    fn mark(&mut self, word: Word) -> Option<bool>;

    /// Whether the object `word` names is marked: `None` where the word
    /// names no object of this space.
    fn is_marked(&self, word: Word) -> Option<bool>;

    /// The ephemeron `word` names, which this space marked: `Some` of its
    /// key and datum, or `Some(None)` where it is broken already; `None`
    /// where it is no ephemeron, and is traced instead.
    fn ephemeron(&self, word: Word) -> Option<Option<(Word, Word)>>;

    /// Report what the object `word` names holds to `visitor` (clause 2):
    /// one this space marked, which is no ephemeron.
    fn trace(&mut self, word: Word, visitor: &mut dyn SlotVisitor<M>);

    /// Break the ephemeron `word` names, whose key no mark reached: what it
    /// answers afterwards is `Some(None)`.
    fn break_ephemeron(&mut self, word: Word);

    /// Free what no mark reached, inside the pause, and clear the marks
    /// for the next major (§9.9's step 9 for this space).
    fn sweep(&mut self);

    /// The bytes of what the last [`Self::sweep`] kept, for L.
    fn live_bytes(&self) -> u64;
}

#[cfg(test)]
pub(crate) mod test_space {
    //! A foreign space for the tests: objects in a vector, each named by a
    //! word of the given tag at an address no reservation holds.

    use super::ForeignSpace;
    use crate::layout::ObjectModel;
    use crate::visit::SlotVisitor;
    use crate::word::Word;

    /// Where the foreign words start: past any reservation a test makes.
    const BASE: u64 = 0x7f00_0000_0000;

    /// An object of the space.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub(crate) enum Object {
        /// Values, each traced.
        Node(Vec<Word>),
        /// An ephemeron's key and datum, or `None` once broken.
        Ephemeron(Option<(Word, Word)>),
    }

    /// The space: its objects, their marks, and which were freed.
    #[derive(Default)]
    pub(crate) struct TestForeign {
        pub(crate) objects: Vec<Object>,
        pub(crate) marks: Vec<bool>,
        pub(crate) freed: Vec<bool>,
        /// The marks the last sweep cleared, by index.
        pub(crate) survived: Vec<bool>,
        /// What `trace` was asked to trace, in order.
        pub(crate) traced: Vec<usize>,
        live: u64,
    }

    impl TestForeign {
        /// A new object, and its word, of tag `tag`.
        pub(crate) fn add(&mut self, object: Object, tag: u64) -> Word {
            self.objects.push(object);
            self.marks.push(false);
            self.freed.push(false);
            self.survived.push(false);
            Word::from_raw((BASE + 16 * (self.objects.len() as u64 - 1)) | tag)
        }

        /// The index `word` names, where it names a live object.
        pub(crate) fn index(&self, word: Word) -> Option<usize> {
            let raw = word.raw() & !15;
            if raw < BASE {
                return None;
            }
            let i = ((raw - BASE) / 16) as usize;
            (i < self.objects.len() && !self.freed[i]).then_some(i)
        }

        /// Replace what object `word` names holds.
        pub(crate) fn set(&mut self, word: Word, object: Object) {
            let i = self.index(word).expect("a live foreign object");
            self.objects[i] = object;
        }
    }

    // SAFETY: test-only; it keeps its marks as the clauses ask, reports
    // every value a node holds, and frees only the unmarked at its sweep.
    unsafe impl<M: ObjectModel> ForeignSpace<M> for TestForeign {
        fn mark(&mut self, word: Word) -> Option<bool> {
            let i = self.index(word)?;
            Some(!std::mem::replace(&mut self.marks[i], true))
        }

        fn is_marked(&self, word: Word) -> Option<bool> {
            Some(self.marks[self.index(word)?])
        }

        fn ephemeron(&self, word: Word) -> Option<Option<(Word, Word)>> {
            match &self.objects[self.index(word)?] {
                Object::Ephemeron(pair) => Some(*pair),
                Object::Node(_) => None,
            }
        }

        fn trace(&mut self, word: Word, visitor: &mut dyn SlotVisitor<M>) {
            let i = self.index(word).expect("a live foreign object");
            assert!(self.marks[i], "traced before it was marked");
            self.traced.push(i);
            let Object::Node(values) = &self.objects[i] else {
                panic!("an ephemeron traced");
            };
            for &value in &values.clone() {
                visitor.pinned(value);
            }
        }

        fn break_ephemeron(&mut self, word: Word) {
            let i = self.index(word).expect("a live foreign object");
            assert!(matches!(self.objects[i], Object::Ephemeron(Some(_))));
            self.objects[i] = Object::Ephemeron(None);
        }

        fn sweep(&mut self) {
            self.live = 0;
            for i in 0..self.objects.len() {
                if self.freed[i] {
                    continue;
                }
                self.survived[i] = self.marks[i];
                if self.marks[i] {
                    self.live += 16;
                } else {
                    self.freed[i] = true;
                }
                self.marks[i] = false;
            }
        }

        fn live_bytes(&self) -> u64 {
            self.live
        }
    }
}
