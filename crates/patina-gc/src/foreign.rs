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
/// 2. shows the visitor, from [`Self::trace`], every value the object
///    holds that keeps another alive, except an ephemeron's key and datum,
///    which [`Self::ephemeron`] answers instead and [`Self::trace`] does
///    not show: as a report, or through [`ForeignVisitor::child`], and
///    where that answers `false`, by marking it as [`Self::mark`] would and
///    handing it to [`ForeignVisitor::foreign_marked`] where that marked
///    it, or reporting it where the word names none of its objects; it
///    may hand it to [`ForeignVisitor::foreign_marked_leaf`] instead only
///    where the object is no ephemeron and its trace would show nothing;
/// 3. answers [`Self::is_marked`] as its marks stand, for its own objects
///    alone;
/// 4. frees, at [`Self::sweep`], only objects no mark reached this major;
/// 5. answers [`Self::heap`] with `None`, or the heap whose objects the
///    marking's words name, borrowed for at least the major: what the
///    marker answers for [`SlotVisitor::heap`] while the space is not lent
///    out to its own trace, the root providers' pass among it.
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
    /// one this space marked, which is no ephemeron. Generic over the
    /// visitor, as the marker is over the space, so that a space's trace
    /// and the marker's mark of each child inline into one loop with no
    /// dynamic call per edge (the study on #1053, 2026-12-15).
    fn trace<V: ForeignVisitor<M> + ?Sized>(&mut self, word: Word, visitor: &mut V);

    /// Break the ephemeron `word` names, whose key no mark reached: what it
    /// answers afterwards is `Some(None)`.
    fn break_ephemeron(&mut self, word: Word);

    /// Free what no mark reached, inside the pause, and clear the marks
    /// for the next major (§9.9's step 9 for this space).
    fn sweep(&mut self);

    /// The bytes of what the last [`Self::sweep`] kept, for L.
    fn live_bytes(&self) -> u64;

    /// The heap being marked (clause 5), which the marker lends a root
    /// provider that must read an object to know what to report: core's
    /// VM reads each frame's code descriptor for its register maps (#943).
    /// `None` by default, and then a provider reports conservatively.
    #[inline]
    fn heap(&self) -> Option<&M::Heap> {
        None
    }
}

/// What a foreign space's trace is shown: the marker, as a visitor, with
/// a cheaper path for the values the object holds. Without it each value
/// went to the marker as a report, which, the space being lent out, the
/// marker kept until the trace returned and then handed back to the space
/// to mark: two passes through the marker per edge, the most of the cost
/// that made `MarkRegion` over core's arenas about 5x core's own marking
/// (the study on #1053, 2026-12-15). With it the space marks its own
/// children in its own marks during the trace, and the marker sees each
/// once.
///
/// # Safety
///
/// An implementation is a [`SlotVisitor`] under that trait's clauses, and:
///
/// 1. [`Self::child`] answers `false` only for a reference the marker's own
///    spaces refuse, and otherwise marks what the word names as a report
///    would, and answers `true`;
/// 2. [`Self::foreign_marked`] traces, in the same marking, the object of
///    the lent space the word names.
#[doc(hidden)]
pub unsafe trait ForeignVisitor<M: ObjectModel>: SlotVisitor<M> {
    /// A value the object being traced holds: marked as a report marks it,
    /// and `true`, where it is an immediate or the marker's own spaces hold
    /// it, the immortal space included (5c.1, #1055); `false` where they refuse it, for the space to mark if it is one
    /// of its objects (and then [`Self::foreign_marked`]), or report as a
    /// pinned value if it is not.
    fn child(&mut self, word: Word) -> bool;

    /// An object of the lent space, which the space marked just now in its
    /// trace: queued to be traced in turn, and its waiters woken.
    fn foreign_marked(&mut self, word: Word);

    /// An object of the lent space, which the space marked just now in its
    /// trace, that is no ephemeron and holds nothing to trace (clause 2 of
    /// [`ForeignSpace`]): its waiters woken, and not queued, since tracing
    /// it would show nothing. Core's strings, which are most of what the
    /// arenas' trace marks that it need not queue (5a.12c's budget, #1053).
    #[inline]
    fn foreign_marked_leaf(&mut self, word: Word) {
        self.foreign_marked(word);
    }
}

/// The space of a marking lent none: no value of it exists, so a marker
/// over it never calls it.
pub(crate) enum NoForeign {}

// SAFETY: no value of it exists, so none of its methods can run.
unsafe impl<M: ObjectModel> ForeignSpace<M> for NoForeign {
    fn mark(&mut self, _: Word) -> Option<bool> {
        match *self {}
    }

    fn is_marked(&self, _: Word) -> Option<bool> {
        match *self {}
    }

    fn ephemeron(&self, _: Word) -> Option<Option<(Word, Word)>> {
        match *self {}
    }

    fn trace<V: ForeignVisitor<M> + ?Sized>(&mut self, _: Word, _: &mut V) {
        match *self {}
    }

    fn break_ephemeron(&mut self, _: Word) {
        match *self {}
    }

    fn sweep(&mut self) {
        match *self {}
    }

    fn live_bytes(&self) -> u64 {
        match *self {}
    }
}

#[cfg(test)]
pub(crate) mod test_space {
    //! A foreign space for the tests: objects in a vector, each named by a
    //! word of the given tag at an address no reservation holds.

    use super::{ForeignSpace, ForeignVisitor};
    use crate::layout::ObjectModel;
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
        /// The words `mark` was asked that name none of its objects.
        pub(crate) not_ours: u64,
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
            let Some(i) = self.index(word) else {
                self.not_ours += 1;
                return None;
            };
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

        /// An even node's values go through [`ForeignVisitor::child`], marked
        /// here where they are this space's; an odd node's are reported
        /// pinned, for the marker to hand back once the trace returns, so
        /// that both paths are run by every test.
        fn trace<V: ForeignVisitor<M> + ?Sized>(&mut self, word: Word, visitor: &mut V) {
            let i = self.index(word).expect("a live foreign object");
            assert!(self.marks[i], "traced before it was marked");
            self.traced.push(i);
            let Object::Node(values) = &self.objects[i] else {
                panic!("an ephemeron traced");
            };
            for &value in &values.clone() {
                if i % 2 == 1 || visitor.child(value) {
                    if i % 2 == 1 {
                        visitor.pinned(value);
                    }
                    continue;
                }
                match ForeignSpace::<M>::mark(self, value) {
                    Some(true) => visitor.foreign_marked(value),
                    Some(false) => {}
                    None => visitor.pinned(value),
                }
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
