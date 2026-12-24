//! Ephemerons in the collector's blocks (SRFI 124; `PRD/GC_PRD.md` §6 and
//! §9.5; GC stage 5c.10, #1055).
//!
//! **The object** is 32 B, headered under `111` as the kinds of
//! `heap/block_objects.rs` are: its key, its datum, and a link, the
//! collector's own word, fixnum 0 outside a collection. It goes to the
//! pairs' lane, since a program keeps its ephemerons in the lists and tables
//! it keeps.
//!
//! **The collector resolves it** (`patina-gc`'s marker): an ephemeron whose
//! key is unmarked waits on the key, on a chain through its link where the
//! key is in the blocks too, and the key's mark traces its datum. One still
//! waiting when marking ends is *broken*: the marker writes
//! [`BWP`](patina_gc::BWP) into its key and datum, through the slots, and
//! nothing else writes one after it is made. No program sees that word:
//! [`Heap::ephemeron_state`] is the one read of the pair.
//!
//! **An interned symbol's reference is strong** (ruling 8 on #782): a
//! program can make the key again from its name, and would find the
//! ephemeron broken. The marker asks the model, by the key's header
//! ([`holds_key`], `ObjectModel::holds_key`).

use super::Heap;
use super::block_objects::{EPHEMERON, HEADER_CODE, LONG_SYMBOL, Lane, SECOND, SYMBOL, kind_bytes};
use super::layouts::Ephemeron;
use super::symbols::LONE;
use crate::tagged_value::TaggedValue;
use patina_gc::Word;

pub(crate) const EPHEMERON_BYTES: usize = kind_bytes(&Ephemeron::LAYOUT);

// The words `alloc_words` writes are the kind's, in order.
const _: () = {
    assert!(std::mem::offset_of!(Ephemeron, key) == 8 && EPHEMERON_BYTES == 32);
    assert!(std::mem::offset_of!(Ephemeron, datum) == SECOND);
    assert!(std::mem::offset_of!(Ephemeron, link) == 24);
};

/// The link outside a collection.
const AT_REST: u64 = 0;

/// Whether an ephemeron holds its key as an ordinary field, by the key's
/// header: an interned symbol's, of a short name or of a long one.
pub(super) fn holds_key(header: Word) -> bool {
    let header = header.raw();
    match header & HEADER_CODE {
        SYMBOL => true,
        LONG_SYMBOL => header >> 16 != LONE,
        _ => false,
    }
}

impl Heap {
    /// Allocate an ephemeron holding `key` and `datum`.
    ///
    /// The collector traces the key weakly: the pair survives only while the
    /// key is reachable by some other path, and the datum is kept alive only
    /// for as long as the key is. When the key becomes unreachable the pair is
    /// *broken* — both fields are cleared, so the datum cannot keep anything
    /// alive through a dead key.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_ephemeron(&mut self, key: TaggedValue, datum: TaggedValue) -> TaggedValue {
        super::check_storable(key, "ephemeron");
        super::check_storable(datum, "ephemeron");
        let words = [EPHEMERON, key.raw(), datum.raw(), AT_REST];
        let ephemeron = self.alloc_words(words, Lane::Pairs);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            ephemeron,
            crate::census::imp::V_EPHEMERON,
            EPHEMERON_BYTES,
            EPHEMERON_BYTES,
        );
        ephemeron
    }

    /// What `tv` is, as an ephemeron, in one lookup.
    ///
    /// Outer `None`: not an ephemeron at all. Inner `None`: an ephemeron the
    /// collector has broken. `Some(Some((key, datum)))`: a whole one.
    ///
    /// Two levels rather than SRFI 124's `#f`/`#f` because a caller has to be
    /// able to tell a broken pair from one whose key legitimately *is* `#f`,
    /// and because answering `ephemeron-broken?` should not cost a second
    /// walk of the object.
    #[inline]
    pub fn ephemeron_state(&self, tv: TaggedValue) -> Option<Option<(TaggedValue, TaggedValue)>> {
        let (_, key) = self.headered_as(tv, EPHEMERON)?;
        let key = Self::read_object_word(tv, key);
        if key == TaggedValue::BWP {
            return Some(None);
        }
        let datum = Self::read_object_word(tv, self.second_slot(tv));
        Some(Some((key, datum)))
    }

    /// Whether `tv` is an ephemeron, broken or not.
    #[inline]
    pub fn is_ephemeron(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, EPHEMERON).is_some()
    }

    /// Whether an ephemeron whose key is `key` holds it as an ordinary
    /// field ([`holds_key`]): for the reference marking, which does not ask
    /// the model as the collector's marker does.
    #[cfg(test)]
    pub(super) fn is_strong_key(&self, key: TaggedValue) -> bool {
        self.headered(key)
            .is_some_and(|(header, _)| holds_key(Word::from_raw(header)))
    }

    /// Break the ephemeron `tv`, as the collector's marker breaks one: for
    /// the reference marking, once its fixpoint has finished and before the
    /// sweep frees the key.
    #[cfg(test)]
    pub(super) fn break_ephemeron(&mut self, tv: TaggedValue) {
        let (_, key) = self
            .headered_as(tv, EPHEMERON)
            .expect("an ephemeron, recorded while it was traced");
        key.store(patina_gc::BWP);
        self.second_slot(tv).store(patina_gc::BWP);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::HeapObjectType;
    use crate::heap::trace_sentinels::collect_from;

    /// An ephemeron's words read back, `#f` as its key among them, and what
    /// a broken one answers, which is told from a whole one keyed by `#f`.
    #[test]
    fn an_ephemeron_reads_back_and_a_broken_one_holds_nothing() {
        let mut heap = Heap::new();
        let datum = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let whole = heap.alloc_ephemeron(TaggedValue::FALSE, datum);
        let dead = heap.alloc_pair(TaggedValue::fixnum(2), TaggedValue::NULL);
        let broken = heap.alloc_ephemeron(dead, datum);
        for e in [whole, broken] {
            assert!(e.is_object() && heap.is_ephemeron(e));
            assert_eq!(heap.get_object_type(e), HeapObjectType::Ephemeron);
            assert_eq!(heap.type_name(e), "ephemeron");
        }
        assert_eq!(heap.ephemeron_state(broken), Some(Some((dead, datum))));
        collect_from(&mut heap, &[whole, broken]);
        assert_eq!(
            heap.ephemeron_state(whole),
            Some(Some((TaggedValue::FALSE, datum)))
        );
        assert_eq!(heap.ephemeron_state(broken), Some(None));
        // Broken for good: another collection finds nothing to resolve.
        collect_from(&mut heap, &[whole, broken]);
        assert_eq!(heap.ephemeron_state(broken), Some(None));
        assert_eq!(heap.ephemeron_state(datum), None);
        assert_eq!(heap.ephemeron_state(TaggedValue::BWP), None);
    }

    /// Several ephemerons on one key, which chain through their links, for
    /// a key in the blocks and for one still in an arena: all kept while the
    /// key is, all broken with it, their links at rest after each.
    #[test]
    fn ephemerons_sharing_a_key_break_together() {
        let mut heap = Heap::new();
        let keys = [
            heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL),
            heap.alloc_string("key".to_owned()),
        ];
        let made: Vec<_> = (0..6)
            .map(|i| heap.alloc_ephemeron(keys[i % 2], TaggedValue::fixnum(i as i64)))
            .collect();
        let link = |heap: &Heap, e: TaggedValue| {
            let start = patina_gc::Address::of_word(e.to_word()).get();
            (heap.regions())
                .word_slot(patina_gc::Address::new(start + 24))
                .load()
        };
        for kept in [true, false] {
            let mut roots = made.clone();
            if kept {
                // After the ephemerons, so that each waits on its key.
                roots.splice(0..0, keys);
            }
            collect_from(&mut heap, &roots);
            for &e in &made {
                assert_eq!(heap.ephemeron_state(e).unwrap().is_some(), kept);
                assert_eq!(link(&heap, e).raw(), AT_REST);
            }
        }
    }
}
