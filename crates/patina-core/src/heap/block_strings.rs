//! Strings in the collector's blocks (GC stage 5d.3, #1056; `PRD/GC_PRD.md`
//! §6): a header, which counts the characters, then the characters, each a
//! UTF-32 unit of four bytes (decision D1a (a) on #1056), in the heap's
//! small-object space, or, over its 8 KiB, 2,046 characters, in a run of the
//! large-object space's pages. Every string is here since 5d.3, which deleted
//! the string arena and its free list. So `string-ref` and `string-set!` take
//! one step, whatever the character.
//!
//! **The word.** The object's address with the tag `101`, and in a check
//! build its granule's stamp in bits 48–63, as a pair's
//! (`heap/block_pairs.rs`). Only the allocation makes one. Its low four bits
//! read `0101`, §5's final procedure tag, which core's layout table maps to
//! the string's `1100` until 5f (`heap/layouts.rs`).
//!
//! **A unit is a character.** Every unit of a string is a `char`'s bits: the
//! constructors and the stores take a `char` or copy another string's units,
//! and nothing else writes one. So a release build reads a unit back as a
//! `char` unchecked, and a check build refuses one that is none.
//!
//! `heap/block_units.rs` says what is a bytevector's too: what an accessor
//! checks, how a string is made and charged, and that none lends a slice. So
//! a reader takes one character, an owned copy, or a [`StringChars`], on a
//! context a [`Chars`]. The one exception is the deprecated
//! [`Cx::get_string_chars`](crate::Cx::get_string_chars), a promised method,
//! which keeps the heap borrowed as its slice is held, and goes at 5e. Core
//! counts its strings as it counts its vectors, kept by a major and made
//! since.

use super::block_objects::{HEADER_CODE, Lane};
use super::block_pairs::another_kind;
use super::block_units::{
    Extent, check_header, copy_units, past_the_end, start_of, unit_array_bytes, unit_array_header,
    units_equal, write_run,
};
use super::layouts::Str;
use super::{GC_CHECK, Heap};
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, UnitSlot, Word};
use std::cell::Ref;
use std::cmp::Ordering;
use std::ops::Range;

/// A string's tag: `101`, the transitional tag map's (`PRD/GC_PRD.md` §5).
const STRING_TAG: u64 = 0b101;

/// What a panic calls one.
const WHAT: &str = "string";

/// The bytes a string of `len` characters takes: §6's `8 + 4n`, rounded up
/// to a granule. What it is charged at its allocation, and what L counts it
/// by.
///
/// # Panics
///
/// For more characters than an address space holds.
#[inline]
pub const fn string_bytes(len: usize) -> usize {
    unit_array_bytes(&Str::LAYOUT, len)
}

const _: () = {
    assert!(string_bytes(0) == 16 && string_bytes(2) == 16 && string_bytes(3) == 32);
    assert!(size_of::<char>() == size_of::<u32>() && align_of::<char>() == align_of::<u32>());
};

/// The panic of a unit that is no character, in a check build.
#[cold]
#[inline(never)]
#[track_caller]
fn no_character(unit: u32) -> ! {
    panic!("a string holds {unit:#x}, no character: something else wrote its words")
}

/// The character `unit`, one of a string's, holds.
#[inline(always)]
#[track_caller]
fn read_char(unit: &UnitSlot<u32>) -> char {
    let unit = unit.get();
    if GC_CHECK {
        return char::from_u32(unit).unwrap_or_else(|| no_character(unit));
    }
    // SAFETY: a unit of a string the allocation made, which only this module
    // writes, each time with a `char`'s bits or another string's unit (the
    // module's comment).
    unsafe { char::from_u32_unchecked(unit) }
}

/// A string's characters, read in place: what [`Heap::string_chars`]
/// answers. It borrows the heap, and each character is read as it is asked
/// for.
///
/// It is no slice of characters, nor can one be had from it (the gate rule
/// of 5d.3, #1056), since `string-set!` writes them in place.
///
/// ```
/// use patina_core::Heap;
///
/// let mut heap = Heap::new();
/// let string = heap.alloc_str("λx");
/// let chars = heap.string_chars(string);
/// assert_eq!((chars.len(), chars.at(0)), (2, 'λ'));
/// assert_eq!(chars.to_utf8(), "λx");
/// ```
///
/// ```compile_fail,E0308
/// use patina_core::Heap;
///
/// let mut heap = Heap::new();
/// let string = heap.alloc_str("λx");
/// let chars: &[char] = &heap.string_chars(string);
/// ```
///
/// Two of them compare as their characters do, in order.
#[derive(Clone, Copy)]
pub struct StringChars<'h> {
    units: &'h [UnitSlot<u32>],
}

impl<'h> StringChars<'h> {
    /// How many characters there are.
    #[inline]
    pub fn len(self) -> usize {
        self.units.len()
    }

    /// Whether there are none.
    #[inline]
    pub fn is_empty(self) -> bool {
        self.units.is_empty()
    }

    /// Character `index`, or `None` past the end.
    #[inline]
    pub fn get(self, index: usize) -> Option<char> {
        self.units.get(index).map(read_char)
    }

    /// Character `index`. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn at(self, index: usize) -> char {
        read_char(&self.units[index])
    }

    /// The characters `range`, read in place. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn range(self, range: Range<usize>) -> StringChars<'h> {
        StringChars {
            units: &self.units[range],
        }
    }

    /// Each character, in order.
    #[inline]
    pub fn iter(self) -> impl DoubleEndedIterator<Item = char> + ExactSizeIterator + Clone + 'h {
        self.units.iter().map(read_char)
    }

    /// The characters, copied out.
    pub fn to_vec(self) -> Vec<char> {
        self.iter().collect()
    }

    /// The characters, copied out as UTF-8: for I/O, a file's path, a name.
    pub fn to_utf8(self) -> String {
        self.iter().collect()
    }
}

impl PartialEq for StringChars<'_> {
    fn eq(&self, other: &Self) -> bool {
        units_equal(self.units, other.units)
    }
}

impl Eq for StringChars<'_> {}

impl PartialOrd for StringChars<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for StringChars<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.iter().cmp(other.iter())
    }
}

impl std::fmt::Debug for StringChars<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.to_utf8())
    }
}

/// A string's characters on a context: what
/// [`Cx::string_chars`](crate::Cx::string_chars) answers. It borrows the
/// context, so nothing allocates or stores while it is held.
pub struct Chars<'c> {
    units: Ref<'c, [UnitSlot<u32>]>,
}

impl<'c> Chars<'c> {
    /// The characters of `string`, a word of the heap `heap` borrows. Panics
    /// if it is no string.
    #[inline]
    #[track_caller]
    pub(super) fn new(heap: Ref<'c, Heap>, string: TaggedValue) -> Self {
        assert!(string.is_string(), "the characters of a non-string");
        Self {
            units: Ref::map(heap, |heap| heap.string_chars(string).units),
        }
    }

    /// The characters, as the heap's own view of them, which compares.
    #[inline]
    pub fn view(&self) -> StringChars<'_> {
        StringChars { units: &self.units }
    }

    /// The characters as a slice, under the same borrow of the heap: the
    /// deprecated [`Cx::get_string_chars`](crate::Cx::get_string_chars)'s,
    /// until stage 5e.
    pub(super) fn into_slice(self) -> Ref<'c, [char]> {
        if GC_CHECK {
            // Each read, for the refusal of what is no character.
            self.view().iter().for_each(drop);
        }
        Ref::map(self.units, |units| {
            // SAFETY: a `UnitSlot<u32>` is `repr(transparent)` over a cell of
            // a `u32`'s size and alignment, which are `char`'s, and each unit
            // is a `char`'s bits (the module's comment). No unit is written
            // while the slice is held: the `Ref` it is answered in holds the
            // heap's `RefCell` borrowed, and a store takes `&mut Heap` (until
            // stage 5e, which removes this).
            unsafe { &*(std::ptr::from_ref(units) as *const [char]) }
        })
    }

    /// How many characters there are.
    #[inline]
    pub fn len(&self) -> usize {
        self.view().len()
    }

    /// Whether there are none.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.view().is_empty()
    }

    /// Character `index`, or `None` past the end.
    #[inline]
    pub fn get(&self, index: usize) -> Option<char> {
        self.view().get(index)
    }

    /// Character `index`. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn at(&self, index: usize) -> char {
        self.view().at(index)
    }

    /// Each character, in order.
    #[inline]
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = char> + ExactSizeIterator + Clone {
        self.view().iter()
    }

    /// The characters, copied out: for a caller that allocates as it reads
    /// them.
    pub fn to_vec(&self) -> Vec<char> {
        self.view().to_vec()
    }

    /// The characters, copied out as UTF-8.
    pub fn to_utf8(&self) -> String {
        self.view().to_utf8()
    }
}

impl Heap {
    /// [`Self::alloc_str`] of text built for it.
    pub fn alloc_string(&mut self, s: String) -> TaggedValue {
        self.alloc_str(&s)
    }

    /// Allocate a string of the characters of `s`.
    pub fn alloc_str(&mut self, s: &str) -> TaggedValue {
        let len = s.chars().count();
        let units = self.take_units::<u32>(&Str::LAYOUT, len, Lane::Pairs);
        for (i, ch) in s.chars().enumerate() {
            // SAFETY: character `i` of the `len` that `take_units` took,
            // which are as many as `s` has.
            unsafe { units.add(i).write(ch as u32) };
        }
        // SAFETY: `take_units`', its `len` characters written above.
        unsafe { self.string_made(units) }
    }

    /// Allocate a string of `chars`.
    pub fn alloc_string_chars(&mut self, chars: impl AsRef<[char]>) -> TaggedValue {
        let chars = chars.as_ref();
        self.alloc_string_with(chars.len(), |i| chars[i])
    }

    /// Allocate a string of `len` characters, each `fill`.
    pub fn alloc_string_fill(&mut self, len: usize, fill: char) -> TaggedValue {
        self.alloc_string_with(len, |_| fill)
    }

    /// Allocate a string of the `len` characters `ch` answers for each
    /// index, in order.
    pub fn alloc_string_with(
        &mut self,
        len: usize,
        mut ch: impl FnMut(usize) -> char,
    ) -> TaggedValue {
        let units = self.take_units::<u32>(&Str::LAYOUT, len, Lane::Pairs);
        for i in 0..len {
            // SAFETY: character `i` of the `len` that `take_units` took.
            unsafe { units.add(i).write(ch(i) as u32) };
        }
        // SAFETY: `take_units`', its `len` characters written above.
        unsafe { self.string_made(units) }
    }

    /// Allocate a string of the characters `range` of the string `source`:
    /// `string-copy` and `substring`, each read from its place and written
    /// once.
    ///
    /// # Panics
    ///
    /// Where the range passes the end of `source`.
    #[track_caller]
    pub fn string_copy(&mut self, source: TaggedValue, range: Range<usize>) -> TaggedValue {
        let extent = self.string_extent(source);
        let units = self.take_units::<u32>(&Str::LAYOUT, range.len(), Lane::Pairs);
        // SAFETY: `take_units`', of as many characters as the run has, all
        // written here, each another string's unit.
        unsafe {
            write_run(units, 0, self.units_in(WHAT, extent, range));
            self.string_made(units)
        }
    }

    /// Allocate a string of the characters of `sources`, one string's after
    /// another's: `string-append`, each read from its place and written
    /// once.
    #[track_caller]
    pub fn string_append(&mut self, sources: &[TaggedValue]) -> TaggedValue {
        // A sum past `usize` saturates, and `take_units` refuses it.
        let lengths = sources.iter().map(|&source| self.string_char_len(source));
        let len = lengths.fold(0, usize::saturating_add);
        let units = self.take_units::<u32>(&Str::LAYOUT, len, Lane::Pairs);
        let mut at = 0;
        for &source in sources {
            let run = self.string_chars(source).units;
            // SAFETY: `take_units`', of as many characters as the sources
            // have together, whose lengths nothing changes under this
            // `&mut self`; `at` counts the sources' before this one.
            unsafe { write_run(units, at, run) };
            at += run.len();
        }
        // SAFETY: `take_units`', every source's characters written above.
        unsafe { self.string_made(units) }
    }

    /// The word of the string whose characters are at `units`.
    ///
    /// # Safety
    ///
    /// `units` is [`Self::take_units`]' answer on this heap for the string's
    /// layout, with no collection since, and each of its characters has been
    /// written with a `char`'s bits.
    #[inline(always)]
    unsafe fn string_made(&mut self, units: *mut u32) -> TaggedValue {
        self.strings_since_gc += 1;
        let word = Word::from_raw(start_of(units).addr().get() as u64 | STRING_TAG);
        // SAFETY: the word names the string just made in this heap's spaces
        // (this function's contract), stamped as its granule is.
        let string = unsafe { TaggedValue::from_word(self.regions().stamped(word)) };
        #[cfg(feature = "gc-census")]
        self.census_alloc(string);
        string
    }

    /// The length of the string `ptr`, and its first character's address:
    /// its address checked to be in the data in every build, and its stamp
    /// in a check build.
    ///
    /// # Panics
    ///
    /// In a check build, where `ptr` is stale; in every build, where it is
    /// no string, or its address is outside the data.
    #[inline(always)]
    #[track_caller]
    fn string_extent(&self, ptr: TaggedValue) -> Extent {
        if !ptr.is_string() {
            another_kind(WHAT, ptr);
        }
        let regions = self.regions();
        let word = ptr.to_word();
        regions.check_stamp(word);
        let (header, _) = regions.granule_slots_of(word);
        let header = header.load();
        check_header(WHAT, header);
        debug_assert_eq!(
            header.raw() & HEADER_CODE,
            unit_array_header(&Str::LAYOUT, 0),
            "{ptr:?}"
        );
        Self::extent(Address::of_word(word), header.raw())
    }

    /// The string `ptr`'s characters, read in place.
    #[inline]
    #[track_caller]
    pub fn string_chars(&self, ptr: TaggedValue) -> StringChars<'_> {
        let extent = self.string_extent(ptr);
        StringChars {
            units: self.units_in(WHAT, extent, 0..extent.0),
        }
    }

    /// The string `ptr`'s length in characters.
    #[inline(always)]
    #[track_caller]
    pub fn string_char_len(&self, ptr: TaggedValue) -> usize {
        self.string_extent(ptr).0
    }

    /// Character `index` of the string `ptr`, or `None` past the end.
    #[inline(always)]
    #[track_caller]
    pub fn string_char(&self, ptr: TaggedValue, index: usize) -> Option<char> {
        self.unit_in(self.string_extent(ptr), index).map(read_char)
    }

    /// Set character `index` of the string `ptr`. Panics past the end.
    #[inline]
    #[track_caller]
    pub fn string_set_char(&mut self, ptr: TaggedValue, index: usize, ch: char) {
        let extent = self.string_extent(ptr);
        match self.unit_in(extent, index) {
            Some(unit) => unit.set(ch as u32),
            None => past_the_end(WHAT, index, extent.0),
        }
    }

    /// Write `ch` into `range` of the string `ptr`: `string-fill!`'s write.
    /// Panics past the end, with nothing written.
    #[inline]
    #[track_caller]
    pub(crate) fn string_fill_chars(&mut self, ptr: TaggedValue, range: Range<usize>, ch: char) {
        for unit in self.units_in(WHAT, self.string_extent(ptr), range) {
            unit.set(ch as u32);
        }
    }

    /// Write `chars` into the string `ptr` from `at`. Panics past the end,
    /// with nothing written.
    #[inline]
    #[track_caller]
    pub(crate) fn string_copy_chars(&mut self, ptr: TaggedValue, at: usize, chars: &[char]) {
        let range = at..at.saturating_add(chars.len());
        let units = self.units_in(WHAT, self.string_extent(ptr), range);
        for (unit, &ch) in units.iter().zip(chars) {
            unit.set(ch as u32);
        }
    }

    /// Write the characters `range` of the string `from` into the string
    /// `to` from `at`: `string-copy!`'s write, right where the two are one
    /// string and the ranges overlap. Panics past either's end, with nothing
    /// written.
    #[track_caller]
    pub(crate) fn string_copy_from(
        &mut self,
        to: TaggedValue,
        at: usize,
        from: TaggedValue,
        range: Range<usize>,
    ) {
        let source: &[UnitSlot<u32>] = self.units_in(WHAT, self.string_extent(from), range);
        let target = at..at.saturating_add(source.len());
        copy_units(self.units_in(WHAT, self.string_extent(to), target), source);
    }

    /// The string `ptr` in UTF-8, copied out: for I/O and a file's path.
    #[track_caller]
    pub fn get_string_as_utf8(&self, ptr: TaggedValue) -> String {
        self.string_chars(ptr).to_utf8()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::block_units::{LENGTHS_OF_BYTES, is_large, refusal};
    use patina_gc::GC_POISON;

    /// The lengths each way of allocating meets, in characters.
    fn lengths() -> impl Iterator<Item = usize> {
        LENGTHS_OF_BYTES.into_iter().map(|bytes| bytes / 4)
    }

    /// Character `i` of the tests' strings: of one, two, three and four
    /// bytes of UTF-8, with the last before the surrogates and the first
    /// after them, and the last of all.
    fn nth(i: usize) -> char {
        ['a', 'λ', '\u{D7FF}', '\u{E000}', '𝔘', '\0', char::MAX][i % 7]
    }

    fn text(range: Range<usize>) -> String {
        range.map(nth).collect()
    }

    fn address(string: TaggedValue) -> Address {
        Address::of_word(string.to_word())
    }

    /// Every length holds what it was made of, each character read alone, as
    /// a whole and through a range; its word is the transitional `101` at a
    /// granule; its padding is 0; and it is large over 8 KiB alone.
    #[test]
    fn a_string_of_every_length_holds_its_characters_after_its_header() {
        let mut heap = Heap::new();
        for len in lengths() {
            let string = heap.alloc_string_with(len, nth);
            assert!(string.is_string() && string.is_heap_pointer() && string.is_in_blocks());
            assert_eq!(string.raw() & 0xF, STRING_TAG, "{len}");
            assert_eq!(heap.string_char_len(string), len);
            assert_eq!(is_large(&heap, string), string_bytes(len) > 8192, "{len}");
            for i in 0..len {
                assert_eq!(heap.string_char(string, i), Some(nth(i)));
            }
            assert_eq!(heap.string_char(string, len), None);
            let chars = heap.string_chars(string);
            assert_eq!((chars.len(), chars.get(len)), (len, None));
            assert!(chars.iter().eq((0..len).map(nth)));
            assert_eq!(chars.range(len / 2..len).to_utf8(), text(len / 2..len));
            assert_eq!(heap.get_string_as_utf8(string), text(0..len));
            let regions = heap.regions();
            for at in (8 + 4 * len..string_bytes(len)).step_by(4) {
                let at = Address::new(address(string).get() + at);
                assert_eq!(regions.unit::<u32>(at).get(), 0, "{len}: the padding");
            }
            assert!(heap.block_word_is_live(string));
        }
        assert_eq!(heap.stats().strings, lengths().count());
    }

    /// Each constructor makes the same string, charged its bytes.
    #[test]
    fn the_constructors_agree_and_charge_the_string_s_bytes() {
        let mut heap = Heap::new();
        for len in lengths() {
            let chars = vec!['λ'; len];
            let text: String = chars.iter().collect();
            let before = heap.bytes_allocated();
            let made = [
                heap.alloc_str(&text),
                heap.alloc_string(text.clone()),
                heap.alloc_string_chars(&chars),
                heap.alloc_string_fill(len, 'λ'),
                heap.alloc_string_with(len, |_| 'λ'),
            ];
            let copy = heap.string_copy(made[0], 0..len);
            let append = heap.string_append(&[copy]);
            let charged = heap.bytes_allocated() - before;
            assert_eq!(charged, 7 * string_bytes(len) as u64, "{len}");
            for string in made.into_iter().chain([copy, append]) {
                assert_eq!(heap.string_chars(string).to_vec(), chars);
                assert!(heap.tagged_values_equal(string, made[0]));
            }
        }
    }

    /// A copy holds its range of the source and no more, and a concatenation
    /// its sources in order, one of them twice and one empty; the sources
    /// keep theirs.
    #[test]
    fn a_copy_and_a_concatenation_hold_their_sources_characters() {
        let mut heap = Heap::new();
        for len in lengths() {
            let whole = heap.alloc_string_with(len, nth);
            for range in [0..len, len / 3..len, 0..len / 2, len..len] {
                let copy = heap.string_copy(whole, range.clone());
                assert_eq!(heap.get_string_as_utf8(copy), text(range));
            }
            let empty = heap.string_append(&[]);
            let few = heap.alloc_string_with(3, nth);
            let all = heap.string_append(&[few, whole, empty, few]);
            let expected = [text(0..3), text(0..len), text(0..3)].concat();
            assert_eq!(heap.get_string_as_utf8(all), expected);
            assert_eq!(heap.get_string_as_utf8(whole), text(0..len));
        }
    }

    /// Each store changes its characters alone: one, a fill, a run from a
    /// slice, and a run from a string.
    #[test]
    fn a_store_changes_its_characters_alone() {
        for len in [8, 40, if cfg!(miri) { 41 } else { 3_000 }] {
            let mut heap = Heap::new();
            let string = heap.alloc_string_fill(len, 'a');
            let next = heap.alloc_string_with(len, nth);
            heap.string_set_char(string, len - 1, '𝔘');
            heap.string_fill_chars(string, 0..2, 'λ');
            heap.string_copy_chars(string, 2, &['x', '𝔘']);
            heap.string_copy_from(string, 4, next, 1..3);
            let mut expected = vec!['a'; len];
            expected[..6].copy_from_slice(&['λ', 'λ', 'x', '𝔘', nth(1), nth(2)]);
            expected[len - 1] = '𝔘';
            assert_eq!(heap.string_chars(string).to_vec(), expected);
            assert_eq!(heap.get_string_as_utf8(next), text(0..len));
        }
    }

    /// A string's own characters, moved within it either way, as if they
    /// had been read first (R7RS 6.7, `string-copy!`).
    #[test]
    fn a_copy_within_a_string_reads_before_it_writes() {
        let mut heap = Heap::new();
        let len = 100;
        for (at, from) in [(0, 0..60), (5, 0..60), (0, 5..60), (40, 0..60), (3, 3..9)] {
            let string = heap.alloc_string_with(len, nth);
            let mut expected: Vec<char> = (0..len).map(nth).collect();
            expected.copy_within(from.clone(), at);
            heap.string_copy_from(string, at, string, from.clone());
            let held = heap.string_chars(string).to_vec();
            assert_eq!(held, expected, "{from:?} to {at}");
        }
    }

    /// Two strings are equal by their characters, and ordered by them, a
    /// prefix first: a difference is found at every place of a run the
    /// comparison steps over and of what is left after it.
    #[test]
    fn strings_compare_by_their_characters() {
        let mut heap = Heap::new();
        for len in [0, 1, 15, 16, 17, 40] {
            let one = heap.alloc_string_fill(len, 'b');
            let longer = heap.alloc_string_fill(len + 1, 'b');
            assert!(!heap.tagged_values_equal(one, longer));
            assert!(heap.string_chars(one) < heap.string_chars(longer));
            for i in 0..len {
                let other = heap.string_copy(one, 0..len);
                assert!(heap.tagged_values_equal(one, other), "{len}");
                assert_eq!(heap.tagged_value_hash(one), heap.tagged_value_hash(other));
                heap.string_set_char(other, i, 'c');
                assert!(!heap.tagged_values_equal(one, other), "{len}: {i}");
                assert!(heap.string_chars(one) < heap.string_chars(other));
                assert!(heap.string_chars(other) > heap.string_chars(longer));
            }
        }
    }

    /// Each access past the end is refused, with nothing written by a run
    /// that starts inside.
    #[test]
    fn an_access_past_the_end_is_refused_before_it_writes() {
        let mut heap = Heap::new();
        let string = heap.alloc_str("ab");
        let longer = heap.alloc_str("wxyz");
        type Access = fn(&mut Heap, TaggedValue, TaggedValue);
        let accesses: [(usize, Access); 7] = [
            (2, |heap, s, _| heap.string_set_char(s, 2, 'x')),
            (3, |heap, s, _| heap.string_fill_chars(s, 1..3, 'x')),
            (3, |heap, s, _| heap.string_copy_chars(s, 1, &['x', 'y'])),
            (3, |heap, s, l| heap.string_copy_from(s, 1, l, 0..2)),
            (3, |heap, s, l| heap.string_copy_from(l, 0, s, 1..3)),
            (3, |heap, s, _| {
                heap.string_copy(s, 1..3);
            }),
            (usize::MAX, |heap, s, _| {
                heap.string_copy_chars(s, usize::MAX, &['x'])
            }),
        ];
        for (index, access) in accesses {
            let message = refusal(|| access(&mut heap, string, longer));
            let expected = format!("the string's length is 2 but the index is {index}");
            assert!(message.contains(&expected), "{message}");
            assert_eq!(heap.get_string_as_utf8(string), "ab");
            assert_eq!(heap.get_string_as_utf8(longer), "wxyz");
        }
    }

    /// The release build's range check at the trust boundary (§11.3), as a
    /// pair's: a string word whose address is outside the reservation's data
    /// is refused in every build. In CI's controls step on the plain
    /// release build.
    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn a_string_word_outside_the_reservation_is_refused_in_every_build() {
        let heap = Heap::new();
        let below = heap.regions().data_base().get() as u64 - 64;
        // SAFETY: a forged word, read only by an accessor that must refuse
        // it.
        let forged = unsafe { TaggedValue::from_word(Word::from_raw(below | STRING_TAG)) };
        heap.string_char_len(forged);
    }

    /// A word of another kind is refused by each accessor, in every build
    /// (#1196), as a pair's: a pair's cdr is no character, nor is it one to
    /// write over.
    #[test]
    fn an_accessor_refuses_another_kind_in_every_build() {
        let mut heap = Heap::new();
        let string = heap.alloc_str("ab");
        let one = TaggedValue::fixnum(1 << 40);
        let pair = heap.alloc_pair(one, one);
        let others = [
            one,
            pair,
            heap.alloc_vector_fill(2, one),
            heap.alloc_bytevector([1; 9]),
            heap.alloc_vm_continuation(vec![]),
        ];
        type Access = fn(&mut Heap, TaggedValue, TaggedValue);
        let accesses: [Access; 11] = [
            |heap, v, _| assert_eq!(heap.string_char_len(v), 0),
            |heap, v, _| assert_eq!(heap.string_char(v, 0), None),
            |heap, v, _| assert!(heap.string_chars(v).is_empty()),
            |heap, v, _| drop(heap.get_string_as_utf8(v)),
            |heap, v, _| heap.string_set_char(v, 0, 'a'),
            |heap, v, _| heap.string_fill_chars(v, 0..1, 'a'),
            |heap, v, _| heap.string_copy_chars(v, 0, &['a']),
            |heap, v, s| heap.string_copy_from(v, 0, s, 0..1),
            |heap, v, s| heap.string_copy_from(s, 0, v, 0..1),
            |heap, v, _| {
                let _ = heap.string_copy(v, 0..1);
            },
            |heap, v, s| {
                let _ = heap.string_append(&[s, v]);
            },
        ];
        for other in others {
            for access in accesses {
                let message = refusal(|| access(&mut heap, other, string));
                assert!(message.contains("a string is expected"), "{message}");
            }
        }
        assert_eq!((heap.car(pair), heap.cdr(pair)), (one, one));
        assert_eq!(heap.get_string_as_utf8(string), "ab");
    }

    /// 5b.1's accessor assertion at a string's header, whose poison would
    /// read as a length (a unit's reads as a character); and the refusal of
    /// a unit that is no character, which no store of a string writes.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poison and the characters' check are a check build's"
    )]
    fn a_read_refuses_gc_poison_and_what_is_no_character() {
        type Read = fn(&mut Heap, TaggedValue);
        let mut heap = Heap::new();
        let headless = heap.alloc_str("abc");
        heap.regions().slot(address(headless)).store(GC_POISON);
        let reads: [Read; 4] = [
            |heap, s| assert_eq!(heap.string_char_len(s), 3),
            |heap, s| assert_eq!(heap.string_char(s, 0), None),
            |heap, s| assert_eq!(heap.string_chars(s).len(), 3),
            |heap, s| heap.string_set_char(s, 0, 'x'),
        ];
        for read in reads {
            let message = refusal(|| read(&mut heap, headless));
            assert!(message.contains("holds GC_POISON"), "{message}");
        }
        let string = heap.alloc_str("abcd");
        let at = Address::new(address(string).get() + 8 + 4 * 2);
        for unit in [0xD800, 0x11_0000] {
            heap.regions().unit::<u32>(at).set(unit);
            assert_eq!(heap.string_char(string, 1), Some('b'));
            let reads: [Read; 3] = [
                |heap, s| assert_eq!(heap.string_char(s, 2), None),
                |heap, s| assert!(heap.string_chars(s).to_vec().is_empty()),
                |heap, s| assert_eq!(heap.get_string_as_utf8(s), ""),
            ];
            for read in reads {
                let message = refusal(|| read(&mut heap, string));
                assert!(message.contains("no character"), "{message}");
            }
        }
    }

    /// A collection counts the strings it kept and freed, and their bytes,
    /// small and large, in the account's live bytes.
    #[test]
    fn a_collection_counts_strings_and_their_bytes() {
        let mut heap = Heap::new();
        let kept: Vec<TaggedValue> = lengths()
            .map(|len| heap.alloc_string_with(len, nth))
            .collect();
        for len in lengths() {
            heap.alloc_string_fill(len, 'x');
        }
        crate::heap::trace_sentinels::collect_from(&mut heap, &kept);
        assert_eq!(heap.stats().strings, kept.len());
        assert_eq!(heap.stats().gc_last_swept, kept.len());
        assert_eq!(heap.live_bytes(), lengths().map(string_bytes).sum());
        for (&string, len) in kept.iter().zip(lengths()) {
            assert_eq!(heap.get_string_as_utf8(string), text(0..len));
        }
        crate::heap::trace_sentinels::collect_from(&mut heap, &[]);
        assert_eq!((heap.stats().strings, heap.live_bytes()), (0, 0));
    }
}
