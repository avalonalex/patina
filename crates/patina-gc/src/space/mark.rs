//! What the marker reads an object by (GC stage 5a.6, #1053; `PRD/GC_PRD.md`
//! §9): the extent a word names in the small-object or non-moving space
//! (5c.1, #1055), validated once
//! against the block table, the metadata and the layout table, before any
//! of the object's words is traced.
//!
//! **What validation promises** (decision 3 of 5a.6's plan on #1053). A word
//! a root provider or a drain shows the marker may name an object an earlier
//! collection freed (`Collector`'s "Why `collect` is safe"): its block may be
//! free, or reused, and its header and length any bits. [`Regions::object_at`]
//! answers an extent only where it lies inside one block of the small-object
//! space, with a header the table knows where the tag has one, and reads only
//! through [`Regions`]' checked accessors. So the marker never reads or
//! writes outside the block a word names. It cannot tell a stale word that
//! lands on a granule of a block in use from a live one: such a word passes,
//! and its extent may be marked, which is the case the collector contract's
//! clauses 8 and 10 leave out (a heap whose every collection was lent its
//! complete roots). K5's start bitmap and 5a.9's verifier are its detectors.

use crate::layout::{
    GRANULE, HeaderRule, KindId, LayoutTable, ReferentLength, Tag, TagDispatch, TailLength,
};
use crate::meta::HASH_MOVED;
use crate::space::blocks::{BLOCK, BlockIndex, Regions, SMALL_MAX, space_id};
use crate::space::los::LARGE_PAGE;
#[cfg(any(debug_assertions, feature = "gc-check"))]
use crate::word::GC_POISON;
use crate::word::{Address, Word};

/// The low byte of every header (§5's immediates, §6).
pub(crate) const HEADER_LOW: u64 = 0x81;

/// Why [`Regions::locate`] refused a word (5c.1, #1055).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// Its address is in an immortal block: live, never marked or traced.
    Immortal,
    /// Any other word validation refuses: the foreign space's to answer.
    Other,
}

/// An object of the small-object space, as validation found it: where it
/// starts, how many granules it covers, its kind and its block, and its
/// start granule's metadata byte as validation read it. The extent lies
/// inside the block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ObjSpan {
    /// Its first byte, on a granule.
    pub(crate) start: Address,
    /// Its granules, its size over 16, at least 1 and at most 2048; or
    /// [`ObjSpan::LARGE`] for a large object, whose extent
    /// [`Regions::granules_of`] reads (5d.1, #1056): a span stays 16 B,
    /// which the marker's stack holds.
    pub(crate) granules: u16,
    /// Its kind in the table it was validated against.
    pub(crate) kind: KindId,
    /// The block it lies in.
    pub(crate) block: BlockIndex,
    /// Its start granule's metadata byte, read once by validation (for
    /// `HASH_MOVED`) and again by nothing: the marker marks the span at
    /// once, from this byte and this block (`Spaces::mark_span`; Q-B1 (b)
    /// on #1053, the one lever of (a) that costs no check). A span kept
    /// across a mark, or a write to the byte, holds a stale one.
    pub(crate) meta: u8,
}

impl ObjSpan {
    /// [`Self::granules`] of a large object, which a small one's never is.
    pub(crate) const LARGE: u16 = 0;

    /// Whether it is a large object's.
    #[inline(always)]
    pub(crate) fn is_large(&self) -> bool {
        self.granules == Self::LARGE
    }
}

/// A value word read from the object at `start`, at `at`: in check builds,
/// refused where it is [`GC_POISON`], which only the poisoning sweep writes
/// (5b.1, #1054; `PRD/GC_PRD.md` §16), so that the object holding it is one
/// a stale reference reached. Release builds read it unchecked.
#[inline(always)]
#[track_caller]
pub(crate) fn checked_value(word: Word, at: Address, start: Address) -> Word {
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    assert!(
        word != GC_POISON,
        "the marker read GC_POISON at {at:?}, in the object at {start:?}: a stale reference \
         reached granules the poisoning sweep freed (5b.1)"
    );
    #[cfg(not(any(debug_assertions, feature = "gc-check")))]
    let _ = (at, start);
    word
}

impl Regions {
    /// In check builds, panic where `word`, a reference whose validation
    /// refused it, names a granule of the data whose word 0 is
    /// [`GC_POISON`]: a stale reference to an object the poisoning sweep
    /// freed, which a headered kind's poisoned header makes validation
    /// refuse rather than read (5b.1, #1054). Any other refusal is left to
    /// its caller, which counts it.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[track_caller]
    pub fn refuse_poisoned_target(&self, word: Word) {
        let start = Address::of_word(word);
        if self.block_of(start).is_some() {
            assert!(
                self.slot(start).load() != GC_POISON,
                "a reference {word:?} to {start:?}, whose word 0 is GC_POISON: a stale reference \
                 to granules the poisoning sweep freed (5b.1)"
            );
            // Nothing references the inside of an object, and a run that
            // starts here was validated: so the object `word` was made for
            // is gone, and another's run covers its first page (5d.1).
            let block = self.block_of(start).expect("a block, found above");
            assert!(
                self.entry(block).space() != space_id::LOS,
                "a reference {word:?} to {start:?}, a page of the large-object space at which \
                 validation found no object: a stale reference to a freed run (5d.1)"
            );
        }
    }

    /// In check builds, panic where `word`, a reference that validation
    /// admitted as the object at `start`, carries a stamp that is not its
    /// granule's ([`Self::stale_stamp`]) while the granule's word 0 is not
    /// [`GC_POISON`]: a stale reference to a granule that holds another
    /// object now, which validation cannot tell from a live one (5b.1 PR 3,
    /// #1054; ruling T2-1 (a) on #1052). A stale reference to granules the
    /// poisoning sweep filled is left to the poison's detectors, which name
    /// what it reached.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[track_caller]
    pub(crate) fn refuse_stale_stamp(&self, word: Word, start: Address) {
        if let Some(granule) = self.stale_stamp(word) {
            assert!(
                self.slot(start).load() == GC_POISON,
                "the marker followed a stale reference {word:?}: its stamp {} is not its \
                 granule's {granule}, and the granule holds another object now (5b.1)",
                word.raw() >> crate::word::STAMP_SHIFT
            );
        }
    }

    /// The object `word` names in the small-object space, validated against
    /// `table`; `None` where it is no reference, or none this check admits.
    /// In order:
    ///
    /// 1. `table` has a kind on the word's tag, read through its tag map
    ///    ([`LayoutTable::with_tag_map`]): no other word with bit 2 clear;
    /// 2. its address is in a block of the data whose entry says the
    ///    small-object or the non-moving space (an unclaimed block's entry
    ///    is zero, no space; an immortal block's object is refused, as
    ///    [`Self::locate`] says);
    /// 3. on a headered tag, word 0's low byte is a header's, and its type
    ///    code names a kind of `table` on that tag;
    /// 4. the size: a tailless kind's fixed size, whatever its header's 48
    ///    bits hold (an identifier's payload), a tailed kind's for the
    ///    length those bits hold, or a headerless tailed kind's for the
    ///    length its word 0's referent holds, the referent validated by
    ///    steps 1 to 3 (`Self::referent_length`; 5c.4, #1055); 16 more
    ///    where the start granule's `HASH_MOVED` is set (§14's `size`);
    /// 5. the extent ends inside the block.
    ///
    /// Step 2 is the one range check: the entry, word 0 and the metadata
    /// byte are read after it without another (`entry_of`, `slot_in_data`,
    /// `meta_in_data`; 5b.5 on #1054, where the repeated checks cost a
    /// third of marking a pair).
    #[inline(always)]
    pub(crate) fn object_at(&self, table: &LayoutTable, word: Word) -> Option<ObjSpan> {
        self.locate(table, word).ok()
    }

    /// [`Self::object_at`], with what a refusal found: [`Refusal::Immortal`]
    /// where the word's address is in an immortal block (5c.1, #1055), an
    /// object no major marks, traces or frees, so live whatever reaches it
    /// and never stale, nothing there being freed; [`Refusal::Other`] for
    /// any other word, the foreign space's to answer for. The block's
    /// space is read once, by the check `object_at` makes: a second lookup
    /// of each refused word cost ctakdeep 2.9% of its instructions while
    /// core's arena words of tag 7 were refused tens of thousands of times a
    /// collection, until 5d.6 moved the last of their objects (#1056).
    #[inline(always)]
    pub(crate) fn locate(&self, table: &LayoutTable, word: Word) -> Result<ObjSpan, Refusal> {
        let headerless = match table.dispatch_word(word) {
            TagDispatch::Unused => return Err(Refusal::Other),
            TagDispatch::Kind(id) => Some(id),
            TagDispatch::ByHeaderType => None,
        };
        let start = Address::of_word(word);
        let Some(block) = self.block_of(start) else {
            return Err(Refusal::Other);
        };
        // SAFETY: `block_of` answered the block, below the carve's count.
        let space = unsafe { self.entry_of(block) }.space();
        if !space_id::is_swept(space) {
            return match space {
                space_id::IMMORTAL => Err(Refusal::Immortal),
                space_id::LOS => self
                    .large_at(table, word, headerless, start, block)
                    .ok_or(Refusal::Other),
                _ => Err(Refusal::Other),
            };
        }
        self.validate(table, word, headerless, start, block)
            .ok_or(Refusal::Other)
    }

    /// The large object `word` names at `start`, in `block`, a block of the
    /// large-object space (5d.1, #1056): [`Self::object_at`]'s steps 3 to 5
    /// for a run. A run starts at `start`, by the block's entry; the kind is
    /// the tag's or the header's; and the size it gives is one the
    /// allocator would have given the run's pages to, over 8 KiB and
    /// ending in its last page. So the extent, which the marker scans to,
    /// lies inside the run, whatever word 0 holds. The span's `granules` is
    /// [`ObjSpan::LARGE`].
    #[cold]
    #[inline(never)]
    fn large_at(
        &self,
        table: &LayoutTable,
        word: Word,
        headerless: Option<KindId>,
        start: Address,
        block: BlockIndex,
    ) -> Option<ObjSpan> {
        let pages = self.run_pages(start, block)?;
        let (kind, length) = self.kind_at(table, word, headerless, start)?;
        let size = self.size_at(table, kind, length, start)?;
        if size <= SMALL_MAX || size.div_ceil(LARGE_PAGE) != pages as usize {
            return None;
        }
        Some(ObjSpan {
            start,
            granules: ObjSpan::LARGE,
            kind,
            block,
            meta: self.meta(start).load(),
        })
    }

    /// The granules of the object at `span`, a large one's read again from
    /// what validation sized it by: its header, which nothing writes once
    /// the object is made, or its referent's length.
    ///
    /// # Panics
    ///
    /// Where a large object's size no longer reads: its span is stale.
    #[inline(always)]
    pub(crate) fn granules_of(&self, table: &LayoutTable, span: &ObjSpan) -> u32 {
        if span.is_large() {
            self.large_granules(table, span)
        } else {
            u32::from(span.granules)
        }
    }

    #[cold]
    #[inline(never)]
    fn large_granules(&self, table: &LayoutTable, span: &ObjSpan) -> u32 {
        let length = match table.kind(span.kind).header {
            HeaderRule::Typed { .. } => self.slot(span.start).load().raw() >> 16,
            HeaderRule::Headerless => 0,
        };
        let size = self
            .size_at(table, span.kind, length, span.start)
            .expect("a large object's span outlived its size");
        (size / GRANULE) as u32
    }

    /// The kind and first byte of the object `word` names in a swept space,
    /// validated by [`Self::object_at`]'s five steps against `table`, or
    /// `None` where they refuse it: for an embedder's safe accessor of a
    /// kind it lays out in the blocks, which takes any word and reads the
    /// object's words only once this has found them (core's code
    /// descriptors, 5c.3, #1055). The pointer is the reservation's, so a
    /// read through it keeps the reservation's provenance.
    #[inline(always)]
    pub fn object_start(
        &self,
        table: &LayoutTable,
        word: Word,
    ) -> Option<(KindId, std::ptr::NonNull<u8>)> {
        let span = self.object_at(table, word)?;
        // SAFETY: `object_at` found the object in a block of the data.
        Some((span.kind, unsafe { self.ptr_in_data(span.start) }))
    }

    /// Whether `word` names a granule of an immortal block (5c.1, #1055),
    /// asked where no table is at hand; the marker asks [`Self::locate`].
    /// Core's reference walks ask it too, which the tests hold the marker
    /// to (5c.5).
    #[inline]
    pub fn is_immortal(&self, word: Word) -> bool {
        self.block_of(Address::of_word(word))
            .is_some_and(|block| self.entry(block).space() == space_id::IMMORTAL)
    }

    /// [`Self::object_at`] for an immortal block's object (5c.1, #1055),
    /// validated by the same steps: the verifier walks what an immortal
    /// object holds, to check that it is nothing mortal (M1).
    pub(crate) fn immortal_at(&self, table: &LayoutTable, word: Word) -> Option<ObjSpan> {
        let headerless = match table.dispatch_word(word) {
            TagDispatch::Unused => return None,
            TagDispatch::Kind(id) => Some(id),
            TagDispatch::ByHeaderType => None,
        };
        let start = Address::of_word(word);
        let block = self.block_of(start)?;
        if self.entry(block).space() != space_id::IMMORTAL {
            return None;
        }
        self.validate(table, word, headerless, start, block)
    }

    /// Steps 3 to 5 of [`Self::object_at`], for `word`'s object at `start`
    /// in `block`, a block of the data: its kind, where `headerless` is
    /// none, from its header.
    #[inline(always)]
    fn validate(
        &self,
        table: &LayoutTable,
        word: Word,
        headerless: Option<KindId>,
        start: Address,
        block: BlockIndex,
    ) -> Option<ObjSpan> {
        let (kind, length) = self.kind_at(table, word, headerless, start)?;
        self.span_of(table, kind, length, start, block)
    }

    /// Step 3 of [`Self::object_at`]: the kind of `word`'s object at
    /// `start`, in a block of the data, with its header's 48 bits, 0 for a
    /// headerless one.
    #[inline(always)]
    fn kind_at(
        &self,
        table: &LayoutTable,
        word: Word,
        headerless: Option<KindId>,
        start: Address,
    ) -> Option<(KindId, u64)> {
        if let Some(id) = headerless {
            return Some((id, 0));
        }
        // SAFETY: `start` is in a block of the data (step 2), and
        // 16-aligned, as every address `of_word` answers.
        let header = unsafe { self.slot_in_data(start) }.load().raw();
        if header & 0xFF != HEADER_LOW {
            return None;
        }
        // A headered tag has bit 2 set, a mapped one too
        // (`LayoutTable::with_tag_map`).
        let tag = Tag::new((word.raw() & 0xF) as u8);
        let id = table.kind_of(tag, Some((header >> 8) as u8))?;
        Some((id, header >> 16))
    }

    /// Step 4 of [`Self::object_at`], but for a moved hash's granule: the
    /// size of an object of `kind` at `start`, in a block of the data, whose
    /// header's 48 bits are `length`.
    #[inline(always)]
    fn size_at(
        &self,
        table: &LayoutTable,
        kind: KindId,
        length: u64,
        start: Address,
    ) -> Option<usize> {
        let layout = table.kind(kind);
        match (layout.header, layout.tail) {
            // A tailless kind's 48 bits are a payload of its own, never a
            // length (`HeaderRule::Typed`).
            (_, None) => layout.size_for(0),
            (HeaderRule::Typed { .. }, Some(_)) => layout.size_for(length as usize),
            // A headerless kind's tail is as long as its referent says
            // (5c.4, #1055); `LayoutTable::new` refuses any other.
            (HeaderRule::Headerless, Some(tail)) => match tail.length {
                TailLength::Referent(rule) => {
                    layout.size_for(self.referent_length(table, rule, start)? as usize)
                }
                TailLength::Header => None,
            },
        }
    }

    /// Steps 4 and 5 of [`Self::object_at`]: the extent of an object of
    /// `kind` at `start` in `block` whose header's 48 bits are `length`
    /// (0 for a headerless kind), where it ends inside the block. The
    /// marker's rescan, which reads a kind from word 0 and has no tag,
    /// validates with it too.
    #[inline(always)]
    pub(crate) fn span_of(
        &self,
        table: &LayoutTable,
        kind: KindId,
        length: u64,
        start: Address,
        block: BlockIndex,
    ) -> Option<ObjSpan> {
        let size = self.size_at(table, kind, length, start)?;
        // SAFETY: `start` is in `block`, a block of the data, which both
        // callers have found: `object_at` by `block_of`, a rescan by
        // walking the block.
        let meta = unsafe { self.meta_in_data(start) }.load();
        let size = if meta & HASH_MOVED != 0 {
            size + GRANULE
        } else {
            size
        };
        // A granule at a granule's address ends inside its block: a pair
        // needs no more (5b.5, #1054).
        if size > GRANULE && size > self.room_from(start) {
            return None;
        }
        Some(ObjSpan {
            start,
            granules: (size / GRANULE) as u16,
            kind,
            block,
            meta,
        })
    }

    /// The tail length the headerless object at `start`, in a block of the
    /// data, takes from the object its word 0 references, by `rule` (5c.4,
    /// #1055): a VM closure's free variables, which its descriptor counts.
    /// The referent is validated as [`Self::object_at`] validates a word,
    /// by steps 1 to 3 (a kind on its tag, an address in a block of a swept
    /// space, a header whose type code names `rule.of` on that tag), with
    /// its fixed words inside its block, since one of them is all this
    /// reads; an immortal one is read too, live and never freed. `None`
    /// where it refuses the referent, and in a check build a panic where
    /// the referent's granule holds [`GC_POISON`], as for any stale
    /// reference the marker meets.
    ///
    /// A live object's referent is always readable: the marker reaches the
    /// object before it marks the referent, but a sweep frees only what the
    /// marking before it left unmarked, and the object, which reaches its
    /// referent, was marked then too.
    #[inline]
    fn referent_length(
        &self,
        table: &LayoutTable,
        rule: ReferentLength,
        start: Address,
    ) -> Option<u64> {
        // SAFETY: `start` is in a block of the data, `span_of`'s callers'
        // contract, and on a granule.
        let word = unsafe { self.slot_in_data(start) }.load();
        let length = self
            .referent_word(table, rule, word)
            .map(|w| rule.length_in(w));
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        if length.is_none() {
            self.refuse_poisoned_target(word);
        }
        length
    }

    /// The word of the referent `word` names that `rule` reads, validated
    /// as [`Self::referent_length`] says.
    #[inline]
    fn referent_word(&self, table: &LayoutTable, rule: ReferentLength, word: Word) -> Option<Word> {
        if !matches!(table.dispatch_word(word), TagDispatch::ByHeaderType) {
            return None;
        }
        let at = Address::of_word(word);
        let block = self.block_of(at)?;
        // SAFETY: `block_of` answered the block, below the carve's count.
        let space = unsafe { self.entry_of(block) }.space();
        if !space_id::is_swept(space) && space != space_id::IMMORTAL {
            return None;
        }
        // SAFETY: `at` is in `block`, a block of the data, and 16-aligned,
        // as every address `of_word` answers.
        let header = unsafe { self.slot_in_data(at) }.load().raw();
        if header & 0xFF != HEADER_LOW {
            return None;
        }
        // A header-dispatched tag has bit 2 set (`LayoutTable::new`,
        // `with_tag_map`).
        let tag = Tag::new((word.raw() & 0xF) as u8);
        if table.kind_of(tag, Some((header >> 8) as u8))? != rule.of {
            return None;
        }
        // The referent's fixed words inside its block; the word read is one
        // of them (`LayoutTable::new`).
        if table.kind(rule.of).fixed as usize > BLOCK - (at.get() - self.block_addr(block).get()) {
            return None;
        }
        let word_at = Address::new(at.get() + rule.offset as usize);
        // SAFETY: a fixed word of the referent, inside its block, checked
        // above.
        Some(unsafe { self.slot_in_data(word_at) }.load())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ObjectModel;
    use crate::reservation::Reservation;
    use crate::space::blocks::{GRANULES_PER_BLOCK, block_state};
    use crate::space::sos::{BumpBuffer, LocalAllocator, Spaces};
    use crate::test_model::{
        Bytes, Cell, CodeDesc, Pair, Str, TABLE, TestModel, Vector, init_headered, init_pair,
    };
    use crate::vm::VecBacked;
    use std::ptr::NonNull;

    fn spaces() -> Spaces {
        let size = 2 << 20;
        let reservation = Reservation::new_in(Box::new(VecBacked), size, size).unwrap();
        Spaces::new(reservation).unwrap()
    }

    fn at(p: NonNull<u8>) -> Address {
        Address::new(p.addr().get())
    }

    /// The word of a reference with `tag` to `p`.
    fn reference(p: NonNull<u8>, tag: u8) -> Word {
        Word::from_raw(p.addr().get() as u64 | tag as u64)
    }

    fn span(regions: &Regions, word: Word) -> Option<ObjSpan> {
        regions.object_at(<TestModel as ObjectModel>::LAYOUT, word)
    }

    #[test]
    fn each_kind_s_extent_is_its_size_over_16() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let regions = spaces.regions();
        let pair = spaces.alloc_small(&buf, &l, 16);
        // SAFETY: 16 new bytes of the spaces' data, unread.
        unsafe { init_pair(pair, Word::from_raw(0), Word::from_raw(0)) };
        let got = span(regions, reference(pair, 0b0100)).unwrap();
        assert_eq!(
            (got.start, got.granules, got.kind),
            (at(pair), 1, Pair::LAYOUT.id)
        );
        assert_eq!(got.block, regions.block_of(at(pair)).unwrap());
        for (kind, tag, len, granules) in [
            (Vector::LAYOUT, 0b0110, 3, 2),
            (Vector::LAYOUT, 0b0110, 0, 1),
            (Str::LAYOUT, 0b1100, 5, 2),
            (Bytes::LAYOUT, 0b1110, 9, 2),
            (Cell::LAYOUT, 0b1111, 0, 1),
            (CodeDesc::LAYOUT, 0b1111, 4, 5),
        ] {
            let bytes = kind.size_for(len).unwrap();
            let p = spaces.alloc_small(&buf, &l, bytes);
            // SAFETY: `bytes` new bytes of the spaces' data, unread.
            unsafe { init_headered(p, kind.id, len) };
            let got = span(regions, reference(p, tag)).unwrap();
            assert_eq!(
                (got.granules, got.kind),
                (granules, kind.id),
                "{}",
                kind.name
            );
        }
    }

    #[test]
    fn a_tailless_kind_s_header_payload_is_not_a_length() {
        // A cell whose header carries 48 bits of payload, as an identifier's
        // scope-set id would: still one granule.
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let p = spaces.alloc_small(&buf, &l, 16);
        // SAFETY: 16 new bytes of the spaces' data, unread.
        unsafe { init_headered(p, Cell::LAYOUT.id, 0) };
        let header = Cell::LAYOUT.header_word(0xBEEF_CAFE).unwrap();
        spaces.regions().slot(at(p)).store(header);
        let got = span(spaces.regions(), reference(p, 0b1111)).unwrap();
        assert_eq!((got.granules, got.kind), (1, Cell::LAYOUT.id));
    }

    #[test]
    fn hash_moved_adds_a_granule() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let p = spaces.alloc_small(&buf, &l, 32);
        // SAFETY: 32 new bytes of the spaces' data, unread.
        unsafe { init_pair(p, Word::from_raw(0), Word::from_raw(0)) };
        spaces.regions().meta(at(p)).fetch_or(HASH_MOVED);
        assert_eq!(
            span(spaces.regions(), reference(p, 0b0100))
                .unwrap()
                .granules,
            2
        );
    }

    #[test]
    fn forged_words_are_refused() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let regions = spaces.regions();
        let v = spaces.alloc_small(&buf, &l, 32);
        // SAFETY: 32 new bytes of the spaces' data, unread.
        unsafe { init_headered(v, Vector::LAYOUT.id, 3) };
        assert!(span(regions, reference(v, 0b0110)).is_some());
        // An immediate: bit 2 clear.
        assert_eq!(
            span(regions, Word::from_raw(at(v).get() as u64 | 0b0011)),
            None
        );
        // A tag no kind has: the procedure's.
        assert_eq!(span(regions, reference(v, 0b0101)), None);
        // Outside the data, below and past it.
        let below = Word::from_raw((regions.data_base().get() - 64) as u64 | 0b0100);
        assert_eq!(span(regions, below), None);
        let past = regions.data_base().get() + regions.blocks() as usize * BLOCK;
        assert_eq!(span(regions, Word::from_raw(past as u64 | 0b0100)), None);
        // An unclaimed block, whose entry is zero.
        let unclaimed = regions
            .block_addr(BlockIndex::new(regions.blocks() - 1))
            .get();
        assert_eq!(
            span(regions, Word::from_raw(unclaimed as u64 | 0b0100)),
            None
        );
        // A block on the free list.
        let block = regions.block_of(at(v)).unwrap();
        regions.entry(block).set_space(space_id::NONE);
        assert_eq!(span(regions, reference(v, 0b0110)), None);
        regions.entry(block).set_space(space_id::SOS);
        let header = |raw: u64| regions.slot(at(v)).store(Word::from_raw(raw));
        // A word 0 that is no header.
        header(3 << 16 | 1 << 8 | 0x80);
        assert_eq!(span(regions, reference(v, 0b0110)), None);
        // A code no kind has, and a code of a kind on another tag.
        header(3 << 16 | 200 << 8 | 0x81);
        assert_eq!(span(regions, reference(v, 0b0110)), None);
        let cell_code = 43;
        header(cell_code << 8 | 0x81);
        assert_eq!(span(regions, reference(v, 0b0110)), None);
        // A length past the block.
        header((GRANULES_PER_BLOCK as u64 * 2) << 16 | 1 << 8 | 0x81);
        assert_eq!(span(regions, reference(v, 0b0110)), None);
        // A length past what a header holds.
        header(u64::MAX << 16 | 1 << 8 | 0x81);
        assert_eq!(span(regions, reference(v, 0b0110)), None);
    }

    #[test]
    fn an_extent_reaching_the_block_s_end_passes_and_one_past_it_is_refused() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let regions = spaces.regions();
        // Four 8 KiB objects fill an overflow block; the last ends at its end.
        let objects: Vec<_> = (0..4).map(|_| spaces.alloc_slow(&buf, &l, 8192)).collect();
        let len = (8192 - 8) / 8;
        for &p in &objects {
            // SAFETY: 8 KiB new bytes of the spaces' data, unread.
            unsafe { init_headered(p, Vector::LAYOUT.id, len) };
        }
        let last = objects[3];
        assert_eq!(
            span(regions, reference(last, 0b0110)).unwrap().granules,
            512
        );
        // A forged HASH_MOVED takes it one granule past.
        regions.meta(at(last)).fetch_or(HASH_MOVED);
        assert_eq!(span(regions, reference(last, 0b0110)), None);
        assert_eq!(
            regions.entry(regions.block_of(at(last)).unwrap()).state(),
            block_state::SOS_ACTIVE
        );
    }

    #[test]
    fn random_words_never_panic_and_never_name_a_span_outside_their_block() {
        let spaces = spaces();
        let (buf, l) = (BumpBuffer::default(), LocalAllocator::default());
        let regions = spaces.regions();
        // A claimed block of garbage: every word and metadata byte random.
        let first = spaces.alloc_small(&buf, &l, 16);
        let block = regions.block_of(at(first)).unwrap();
        let base = regions.block_addr(block).get();
        let mut lcg: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            lcg = lcg
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            lcg
        };
        for k in 0..BLOCK / 8 {
            regions
                .slot(Address::new(base + 8 * k))
                .store(Word::from_raw(next()));
        }
        // Half the granules start with a real header, of every
        // headered code, its length small, about a block or any 48 bits,
        // so that checks 3 to 5 are reached, not only a pair's.
        let codes = [1u64, 40, 41, 42, 43, 44, 45, 46, 47];
        for g in 0..GRANULES_PER_BLOCK {
            let r = next();
            if r % 2 != 0 {
                continue;
            }
            let length = match (r >> 2) % 4 {
                0 => (r >> 8) % 8,
                1 => (r >> 8) % 64,
                2 => (r >> 8) % (2 * BLOCK as u64),
                _ => r >> 16,
            };
            let code = codes[((r >> 32) % codes.len() as u64) as usize];
            regions
                .slot(Address::new(base + g * GRANULE))
                .store(Word::from_raw(length << 16 | code << 8 | 0x81));
        }
        for meta in regions.block_meta(block) {
            meta.store(next() as u8);
        }
        let data = regions.data_base().get() as u64;
        let span_bytes = 4 * BLOCK as u64;
        let rounds = if cfg!(miri) { 2_000 } else { 200_000 };
        let mut found = 0;
        let (mut tailed, mut tailless_headered) = (0, 0);
        for k in 0..rounds {
            // A third on the claimed block, a third near it, a third
            // anywhere.
            let r = next();
            let word = match k % 3 {
                0 => Word::from_raw((base as u64 + r % BLOCK as u64) & !0xF | (r >> 60)),
                1 => Word::from_raw(data.wrapping_add(r % span_bytes) & !0xF | (r >> 60)),
                _ => Word::from_raw(r),
            };
            if let Some(s) = span(regions, word) {
                found += 1;
                assert_eq!(regions.block_of(s.start), Some(s.block));
                let end = s.start.get() + s.granules as usize * GRANULE;
                assert!(s.granules >= 1);
                assert!(end <= regions.block_addr(s.block).get() + BLOCK, "{word:?}");
                let layout = TABLE.kind(s.kind);
                match (layout.tail, layout.header) {
                    (Some(_), _) => tailed += 1,
                    (None, HeaderRule::Typed { .. }) => tailless_headered += 1,
                    _ => {}
                }
            }
        }
        assert!(found > 0, "some garbage passes, as decision 3 says it may");
        assert!(
            tailed > 0 && tailless_headered > 0,
            "{tailed} {tailless_headered}"
        );
    }

    #[test]
    fn a_type_code_names_its_kind_whatever_the_tag() {
        let table = <TestModel as ObjectModel>::LAYOUT;
        assert_eq!(table.kind_by_type_code(1), Some(Vector::LAYOUT.id));
        assert_eq!(table.kind_by_type_code(43), Some(Cell::LAYOUT.id));
        assert_eq!(table.kind_by_type_code(0), None);
        assert_eq!(table.kind_by_type_code(255), None);
        assert_eq!(TABLE, *table);
    }
}
