//! TaggedValue - Compact 8-byte value representation
//!
//! This module provides a space-efficient value representation using tagged pointers.
//! All values fit in a single `u64`:
//!
//! - **Immediates** (no heap allocation): fixnums, characters, booleans, null, eof
//! - **Heap pointers**: pairs, vectors, strings, closures, and other objects
//!
//! ## Tagging Scheme
//!
//! The final tag map of `PRD/GC_PRD.md` §5 (5f.3, #1058). Bit 2 is the heap
//! bit: set in every heap reference and in no other word. With it clear, the
//! low three bits say what the word is:
//! - `000`: a fixnum, 61 bits, signed; 0, so that its arithmetic needs no mask
//! - `001`: an immediate, whose low byte says which: a special (`#f`, `#t`,
//!   `()`, eof, unspecified), one of the collector's and the VM's own words,
//!   or a character, `0x41`, its code point above it
//! - `010`, `011`: a flonum in the word itself, bit 3 its sign, for a
//!   magnitude from 2⁻²⁵⁵ up to 2²⁵⁷ ([`TaggedValue::immediate_flonum`],
//!   5f.4), as `Heap::alloc_real` makes it
//!
//! With it set, the low four bits are the kind's tag, over the object's
//! 16-aligned address:
//! - `0100`: a pair; `0101`: a VM closure; `0110`: a vector; `0111`: a record
//! - `1100`: a string; `1101`: a symbol; `1110`: a bytevector
//! - `1111`: any other object, whose header says its kind

use crate::census::{TagTest, tag_test};
use std::fmt;

/// Compact 8-byte value representation using tagged pointers
///
/// This is the unified value type for all of Patina. It replaces the
/// larger `Value` enum with a space-efficient representation.
///
/// # Memory Layout
///
/// ```text
/// ┌──────────────────────────────────────────────────┬───────────┐
/// │ fixnum (61 bits)                                 │ 000 (3b)  │
/// │ immediate (56 bits)                              │ byte (8b) │
/// │ flonum, its bits less a bias, rotated            │ s01x (4b) │
/// │ address of a heap object, 16-aligned             │ kind (4b) │
/// └──────────────────────────────────────────────────┴───────────┘
/// ```
///
/// # Examples
///
/// ```ignore
/// // Immediate values (no heap allocation)
/// let n = TaggedValue::fixnum(42);
/// let c = TaggedValue::character('λ');
/// let t = TaggedValue::TRUE;
///
/// // Heap values (require Heap)
/// let pair = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
/// ```
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct TaggedValue(u64);

impl TaggedValue {
    /// Access the raw bits for use as a hash key (e.g., in SourceMap)
    pub fn raw_bits(self) -> u64 {
        self.0
    }

    // =========================================================================
    // Tag Constants
    // =========================================================================

    /// The bits of a fixnum's tag, and of an immediate's.
    const TAG_BITS: u32 = 3;
    const TAG_MASK: u64 = 0b111;
    const TAG_FIXNUM: u64 = 0b000;
    const TAG_SPECIAL: u64 = 0b001;

    /// A character's low byte, an immediate's, and where its code point is.
    const CHAR_BYTE: u64 = 0x41;
    const CHAR_SHIFT: u32 = 8;

    /// The heap bit, and the bits of a heap reference's tag.
    const HEAP_BIT: u64 = 0b100;
    const HEAP_TAG_MASK: u64 = 0b1111;

    // The heap tags, each its kind's in core's layout table, which
    // `heap/layouts.rs` holds them to. An allocator puts one in the low four
    // bits of its object's address.
    pub(crate) const TAG_PAIR: u64 = 0b0100;
    pub const TAG_CLOSURE: u64 = 0b0101;
    pub(crate) const TAG_VECTOR: u64 = 0b0110;
    pub(crate) const TAG_RECORD: u64 = 0b0111;
    pub(crate) const TAG_STRING: u64 = 0b1100;
    pub(crate) const TAG_SYMBOL: u64 = 0b1101;
    pub(crate) const TAG_BYTEVECTOR: u64 = 0b1110;
    /// Any other object's: its header says its kind.
    pub(crate) const TAG_HEADERED: u64 = 0b1111;

    /// The bits of a heap reference that are its object's address and its tag.
    /// A check build has a stamp in the others. For compiled code (#1441),
    /// which reads objects by address.
    pub const ADDRESS_AND_TAG: u64 = (1 << patina_gc::STAMP_SHIFT) - 1;

    // =========================================================================
    // Special Value Constants
    // =========================================================================

    /// Boolean false: `#f`
    pub const FALSE: Self = Self(Self::TAG_SPECIAL);
    /// Boolean true: `#t`
    pub const TRUE: Self = Self(0x08 | Self::TAG_SPECIAL);
    /// Empty list: `()`
    pub const NULL: Self = Self(0x10 | Self::TAG_SPECIAL);
    /// End of file marker
    pub const EOF: Self = Self(0x18 | Self::TAG_SPECIAL);
    /// Unspecified value (void)
    pub const UNSPECIFIED: Self = Self(0x20 | Self::TAG_SPECIAL);
    /// Debug-build poison written into swept pair slots by the GC
    /// (`heap/gc.rs`). Never produced by any constructor, so pair accessors
    /// can assert against it to turn use-after-free into an immediate panic.
    pub(crate) const GC_POISON: Self = Self(0xF8 | Self::TAG_SPECIAL);
    /// What a *frame's* slot holds when its binding is an import; the cell
    /// is the frame's `RareTables::frame_imports[slot]` (#834, ruling
    /// D5/D6). Never in a namespace, whose slot words are records. Never
    /// produced by any constructor and never handed out: every read of a
    /// slot resolves it, so a program cannot see it and cannot forge one.
    pub(crate) const IMPORTED: Self = Self(0xF0 | Self::TAG_SPECIAL);
    /// What a cell holds that names no binding: the cell a host namespace's
    /// read-through records name (#835), and from 4b.9 a placeholder's. Never
    /// produced by any constructor and never handed out: every read of a
    /// read-through record resolves it through its parent's record first
    /// (`Record::resolved_cell`), and a read that does not, a check build
    /// refuses (`Record::cell`).
    pub(crate) const UNBOUND: Self = Self(0x38 | Self::TAG_SPECIAL);
    /// What the VM writes into a register its per-pc liveness map calls dead,
    /// before a collection or a capture, in a check build
    /// ([`GC_CHECK`](crate::heap::GC_CHECK)); a plain release build writes
    /// [`TaggedValue::UNSPECIFIED`] (#625, GC_PRD §11.1 invariant 3). Never
    /// produced by any constructor and never a value a program holds: the VM
    /// panics when an instruction or a call reads one, and the heap's write
    /// paths panic when one would be stored, so a wrong map is reported where
    /// the dead register is read instead of reading as a legal value. Readers
    /// that only display registers render it as `#<dead>`.
    pub const DEAD_SLOT: Self = Self(0xD8 | Self::TAG_SPECIAL);

    /// What the collector writes into a broken ephemeron's key and datum
    /// (5c.10, #1055). Never produced by any constructor and never handed
    /// out: [`Heap::ephemeron_state`](crate::Heap::ephemeron_state), the one
    /// read of either, answers that the ephemeron is broken instead.
    pub(crate) const BWP: Self = Self(0x30 | Self::TAG_SPECIAL);

    // =========================================================================
    // Fixnum Constants and Operations
    // =========================================================================

    /// Minimum fixnum value (61-bit signed)
    pub const FIXNUM_MIN: i64 = -(1i64 << 60);
    /// Maximum fixnum value (61-bit signed)
    pub const FIXNUM_MAX: i64 = (1i64 << 60) - 1;

    /// Check if an i64 fits in a fixnum
    #[inline(always)]
    pub fn fits_fixnum(n: i64) -> bool {
        (Self::FIXNUM_MIN..=Self::FIXNUM_MAX).contains(&n)
    }

    /// Create a fixnum value
    ///
    /// # Panics
    ///
    /// Panics in debug mode if `n` doesn't fit in 61 bits.
    /// In release mode, the value is silently truncated.
    #[inline(always)]
    pub fn fixnum(n: i64) -> Self {
        debug_assert!(Self::fits_fixnum(n), "Fixnum overflow: {n}");
        // TAG_FIXNUM is 0, so we just shift left
        Self((n as u64) << Self::TAG_BITS)
    }

    /// Extract fixnum value without checking the tag
    ///
    /// # Safety
    ///
    /// Caller must ensure this is actually a fixnum via `is_fixnum()`.
    #[inline(always)]
    pub fn as_fixnum_unchecked(self) -> i64 {
        // Arithmetic right shift preserves sign
        (self.0 as i64) >> Self::TAG_BITS
    }

    /// Extract fixnum value, returning None if not a fixnum
    #[inline(always)]
    pub fn as_fixnum(self) -> Option<i64> {
        if self.is_fixnum() {
            Some(self.as_fixnum_unchecked())
        } else {
            None
        }
    }

    /// Fast fixnum addition with overflow check
    ///
    /// Returns `None` on overflow (caller should promote to BigInt).
    #[inline(always)]
    pub fn fixnum_add(self, other: Self) -> Option<Self> {
        debug_assert!(self.is_fixnum() && other.is_fixnum());

        // As words. The tag is 0 and below the number, so the words' sum is
        // the sum's word, and it leaves 64 bits just where the sum leaves 61.
        let sum = (self.0 as i64).checked_add(other.0 as i64)?;
        Some(Self(sum as u64))
    }

    /// Fast fixnum subtraction with overflow check
    #[inline(always)]
    pub fn fixnum_sub(self, other: Self) -> Option<Self> {
        debug_assert!(self.is_fixnum() && other.is_fixnum());

        // As words, as `fixnum_add` does.
        let diff = (self.0 as i64).checked_sub(other.0 as i64)?;
        Some(Self(diff as u64))
    }

    /// Fast fixnum multiplication with overflow check
    #[inline(always)]
    pub fn fixnum_mul(self, other: Self) -> Option<Self> {
        debug_assert!(self.is_fixnum() && other.is_fixnum());

        // A number times a word is the product's word (`fixnum_add`).
        let prod = self.as_fixnum_unchecked().checked_mul(other.0 as i64)?;
        Some(Self(prod as u64))
    }

    /// Fast fixnum comparison (less than)
    #[inline(always)]
    pub fn fixnum_lt(self, other: Self) -> bool {
        debug_assert!(self.is_fixnum() && other.is_fixnum());
        // Can compare directly since TAG_FIXNUM is 0 and sign is preserved
        (self.0 as i64) < (other.0 as i64)
    }

    /// Fast fixnum comparison (equal)
    #[inline(always)]
    pub fn fixnum_eq(self, other: Self) -> bool {
        debug_assert!(self.is_fixnum() && other.is_fixnum());
        self.0 == other.0
    }

    /// Fast fixnum comparison (less than or equal)
    #[inline(always)]
    pub fn fixnum_le(self, other: Self) -> bool {
        debug_assert!(self.is_fixnum() && other.is_fixnum());
        (self.0 as i64) <= (other.0 as i64)
    }

    // =========================================================================
    // Character Operations
    // =========================================================================

    /// Create a character value
    #[inline(always)]
    pub fn character(c: char) -> Self {
        Self(((c as u64) << Self::CHAR_SHIFT) | Self::CHAR_BYTE)
    }

    /// Extract character without checking the tag
    ///
    /// # Safety
    ///
    /// Caller must ensure this is actually a character via `is_char()`.
    #[inline(always)]
    pub fn as_char_unchecked(self) -> char {
        // Safe because we only create valid Unicode codepoints
        char::from_u32((self.0 >> Self::CHAR_SHIFT) as u32)
            .expect("Invalid character in TaggedValue")
    }

    /// Extract character, returning None if not a character
    #[inline(always)]
    pub fn as_char(self) -> Option<char> {
        if self.is_char() {
            Some(self.as_char_unchecked())
        } else {
            None
        }
    }

    // =========================================================================
    // Boolean Operations
    // =========================================================================

    /// Create a boolean value
    #[inline(always)]
    pub fn boolean(b: bool) -> Self {
        if b { Self::TRUE } else { Self::FALSE }
    }

    /// Extract boolean without checking
    ///
    /// Returns true for #t, false for #f.
    /// For non-boolean values, behavior is undefined.
    #[inline(always)]
    pub fn as_bool_unchecked(self) -> bool {
        self == Self::TRUE
    }

    /// Check if this value is truthy (not #f)
    ///
    /// In Scheme, only #f is falsy. All other values are truthy.
    #[inline(always)]
    pub fn is_truthy(self) -> bool {
        self != Self::FALSE
    }

    // =========================================================================
    // Type Predicates
    // =========================================================================

    /// Check if this is a fixnum (61-bit signed integer)
    #[inline(always)]
    pub fn is_fixnum(self) -> bool {
        tag_test(
            TagTest::Fixnum,
            (self.0 & Self::TAG_MASK) == Self::TAG_FIXNUM,
        )
    }

    /// Check if this is a special value (#t, #f, (), eof, unspecified): an
    /// immediate that is no character
    #[inline(always)]
    pub fn is_special(self) -> bool {
        (self.0 & Self::TAG_MASK) == Self::TAG_SPECIAL && (self.0 & 0xFF) != Self::CHAR_BYTE
    }

    /// Check if this is a character
    #[inline(always)]
    pub fn is_char(self) -> bool {
        tag_test(TagTest::Char, (self.0 & 0xFF) == Self::CHAR_BYTE)
    }

    /// Whether this is a heap reference of the tag `tag`.
    #[inline(always)]
    const fn has_heap_tag(self, tag: u64) -> bool {
        self.0 & Self::HEAP_TAG_MASK == tag
    }

    /// Check if this is a pair
    #[inline(always)]
    pub fn is_pair(self) -> bool {
        tag_test(TagTest::Pair, self.has_heap_tag(Self::TAG_PAIR))
    }

    /// Check if this is a vector
    #[inline(always)]
    pub fn is_vector(self) -> bool {
        tag_test(TagTest::Vector, self.has_heap_tag(Self::TAG_VECTOR))
    }

    /// Check if this is a string
    #[inline(always)]
    pub fn is_string(self) -> bool {
        tag_test(TagTest::String, self.has_heap_tag(Self::TAG_STRING))
    }

    /// Check if this is a closure
    #[inline(always)]
    pub fn is_closure(self) -> bool {
        tag_test(TagTest::Closure, self.has_heap_tag(Self::TAG_CLOSURE))
    }

    /// Check if this is a heap object of any other kind than those four: a
    /// record, a symbol, a bytevector, or one whose header says its kind
    #[inline(always)]
    pub fn is_object(self) -> bool {
        const OTHERS: u64 = 1 << TaggedValue::TAG_RECORD
            | 1 << TaggedValue::TAG_SYMBOL
            | 1 << TaggedValue::TAG_BYTEVECTOR
            | 1 << TaggedValue::TAG_HEADERED;
        OTHERS >> (self.0 & Self::HEAP_TAG_MASK) & 1 != 0
    }

    /// Whether a value of this word's kind can be `eqv?` to a different word:
    /// a number, whose value answers, and a symbol or an identifier, whose
    /// name may. Any other value is its word.
    #[inline(always)]
    pub(crate) fn is_eqv_by_value(self) -> bool {
        // A fixnum's tag, 000, and the two of a flonum in its word, 010 and
        // 011, leave the fourth bit to the payload, so each stands twice.
        const NUMBERS: u64 = 1 << TaggedValue::TAG_FIXNUM | 1 << 0b010 | 1 << 0b011;
        const KINDS: u64 =
            NUMBERS | NUMBERS << 8 | 1 << TaggedValue::TAG_SYMBOL | 1 << TaggedValue::TAG_HEADERED;
        KINDS >> (self.0 & Self::HEAP_TAG_MASK) & 1 != 0
    }

    /// Whether this word names an object whose header alone says its kind:
    /// a code descriptor, a binding's record or cell, a number, a port. What
    /// tells such a word from an immediate in its place, with one compare.
    #[inline(always)]
    pub fn is_headered(self) -> bool {
        self.has_heap_tag(Self::TAG_HEADERED)
    }

    /// Whether this word names a record.
    #[inline(always)]
    pub(crate) fn is_record_word(self) -> bool {
        tag_test(TagTest::Record, self.has_heap_tag(Self::TAG_RECORD))
    }

    /// Whether this word names a symbol.
    #[inline(always)]
    pub(crate) fn is_symbol_word(self) -> bool {
        tag_test(TagTest::Symbol, self.has_heap_tag(Self::TAG_SYMBOL))
    }

    /// Whether this word names a bytevector.
    #[inline(always)]
    pub(crate) fn is_bytevector_word(self) -> bool {
        tag_test(TagTest::Bytevector, self.has_heap_tag(Self::TAG_BYTEVECTOR))
    }

    /// Check if this is the null value (empty list)
    #[inline(always)]
    pub fn is_null(self) -> bool {
        self == Self::NULL
    }

    /// Check if this is a boolean
    #[inline(always)]
    pub fn is_boolean(self) -> bool {
        self == Self::TRUE || self == Self::FALSE
    }

    /// Check if this is the EOF object
    #[inline(always)]
    pub fn is_eof(self) -> bool {
        self == Self::EOF
    }

    /// Check if this is an immediate value (no heap allocation)
    #[inline(always)]
    pub fn is_immediate(self) -> bool {
        !self.is_heap_pointer()
    }

    /// Check if this is a heap pointer: one test of the heap bit
    #[inline(always)]
    pub fn is_heap_pointer(self) -> bool {
        self.0 & Self::HEAP_BIT != 0
    }

    // =========================================================================
    // Self-tagged flonums (`PRD/GC_PRD.md` §5, 5f.4 on #1058)
    // =========================================================================

    /// What a double's bits are less in its word, before they are rotated.
    /// The top three bits of its exponent, `011` and `100` for a magnitude in
    /// `[2⁻²⁵⁵, 2²⁵⁷)`, are `010` and `011` less it, and rotated into the low
    /// three; the sign follows into bit 3, and nothing is lost.
    const FLONUM_BIAS: u64 = 1 << 60;

    /// The word of the flonum `f` with no box, where its magnitude is in
    /// `[2⁻²⁵⁵, 2²⁵⁷)`; `None` for any other, a zero, an infinity and a NaN
    /// among them. Only the heap mints one, so that no value is both an
    /// immediate and a box.
    #[inline(always)]
    pub(crate) fn immediate_flonum(f: f64) -> Option<Self> {
        let bits = f.to_bits().wrapping_sub(Self::FLONUM_BIAS);
        let word = Self(bits.rotate_left(4));
        word.is_immediate_flonum().then_some(word)
    }

    /// Whether this word is a flonum with no box: the low three bits are
    /// `010` or `011`.
    #[inline(always)]
    pub fn is_immediate_flonum(self) -> bool {
        self.0 & 0b110 == 0b010
    }

    /// The flonum this word is, if it is one with no box. A flonum's reader
    /// is `Heap::get_real`, which knows a box too.
    #[inline(always)]
    pub fn as_immediate_flonum(self) -> Option<f64> {
        let bits = self.0.rotate_right(4).wrapping_add(Self::FLONUM_BIAS);
        self.is_immediate_flonum().then(|| f64::from_bits(bits))
    }

    // =========================================================================
    // Heap Pointer Operations
    // =========================================================================
    //
    // A heap reference is its object's address in the collector's spaces,
    // with the tag of its kind in the low four bits. Only the heap that
    // holds the object makes one, as it allocates it: a check build stamps
    // it with its granule's generation (`patina_gc::Regions::stamped`), so a
    // word made anywhere else would be refused as stale and would not be
    // `eq?` to the heap's own. The two ways to build one from bits are
    // `unsafe` and crate-private: [`Self::split_flag`] and
    // `Self::from_word` (a word a `SlotVisitor` loaded or left in a slot,
    // 5a.3).

    /// A pair's word over the bits `n`, for a test that compares words and
    /// takes them apart and never reads one through a heap: a table keyed by
    /// its owners' words, or the encoding itself. The same for the tags
    /// below. Safe only because it is a test's: no object is there, so a
    /// read through a heap is refused by the range check its accessors make.
    #[cfg(test)]
    pub(crate) fn test_pair(n: u32) -> Self {
        Self((u64::from(n) << 4) | Self::TAG_PAIR)
    }

    /// [`Self::test_pair`] for a vector's word.
    #[cfg(test)]
    pub(crate) fn test_vector(n: u32) -> Self {
        Self((u64::from(n) << 4) | Self::TAG_VECTOR)
    }

    /// [`Self::test_pair`] for a string's word.
    #[cfg(test)]
    pub(crate) fn test_string(n: u32) -> Self {
        Self((u64::from(n) << 4) | Self::TAG_STRING)
    }

    /// [`Self::test_pair`] for a VM closure's word.
    #[cfg(test)]
    pub(crate) fn test_closure(n: u32) -> Self {
        Self((u64::from(n) << 4) | Self::TAG_CLOSURE)
    }

    /// [`Self::test_pair`] for the word of an object its header names.
    #[cfg(test)]
    pub(crate) fn test_object(n: u32) -> Self {
        Self((u64::from(n) << 4) | Self::TAG_HEADERED)
    }

    /// The `n` of [`Self::test_object`].
    #[cfg(test)]
    pub(crate) fn test_object_number(self) -> u32 {
        (self.0 >> 4) as u32
    }

    /// Where a check build keeps a heap reference's stamp (#621): bits 48–63,
    /// above every address (`patina_gc::STAMP_SHIFT`).
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    const STAMP: u64 = 0xFFFF << patina_gc::STAMP_SHIFT;

    /// This reference with its stamp set to `stamp`, for the tests.
    #[cfg(all(test, any(debug_assertions, feature = "gc-check")))]
    pub(crate) fn with_stamp(self, stamp: u16) -> Self {
        Self((self.0 & !Self::STAMP) | (u64::from(stamp) << patina_gc::STAMP_SHIFT))
    }

    /// The bit a table clears in an object's word to keep a flag of its own
    /// beside it ([`Self::with_flag`]): bit 0, which `DEAD_SLOT` sets and the
    /// tag of every kind that owns a payload, `1111` and a symbol's `1101`.
    const TABLE_FLAG: u64 = 1;

    /// This word's bits with `flag` beside them, for a table that keeps an
    /// object's word and one flag in a word (the host payload table's owner
    /// and its `queued`, 5a.0.7b, #1053). Not a value: nothing reads the bits
    /// as a reference before [`Self::split_flag`] has taken the flag out.
    #[inline(always)]
    pub(crate) fn with_flag(self, flag: bool) -> u64 {
        debug_assert!(self.0 & Self::TABLE_FLAG != 0, "{self:?} is no object");
        self.0 & !(flag as u64)
    }

    /// The word and the flag [`Self::with_flag`] packed into `bits`.
    ///
    /// # Safety
    ///
    /// `bits` came from [`Self::with_flag`] on a word that is still a
    /// reference of this heap, or an immediate: this rebuilds a word from
    /// bits, and the answer is read as a reference (5a.0.8c, #1053).
    #[inline(always)]
    pub(crate) unsafe fn split_flag(bits: u64) -> (Self, bool) {
        (Self(bits | Self::TABLE_FLAG), bits & Self::TABLE_FLAG == 0)
    }

    /// This word's bits less a check build's stamp (#621): the same in every
    /// build for one address, whoever its tenant is. For a key that must not
    /// tell an address's tenants apart (a binding record's, by the rulings
    /// of 2026-11-03).
    #[inline(always)]
    pub(crate) fn stamp_free_bits(self) -> u64 {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            self.0 & !Self::STAMP
        }
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        {
            self.0
        }
    }

    /// The stamp a check build put in this heap reference: its granule's
    /// generation when the object was made.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[inline(always)]
    pub(crate) fn stamp(self) -> u16 {
        (self.0 >> patina_gc::STAMP_SHIFT) as u16
    }

    /// What a heap reference names, as bits, for the formatters (5b.3,
    /// #1054): the object's address over 16, the word less its tag and a
    /// check build's stamp.
    #[inline(always)]
    pub(crate) fn identity_bits(self) -> u64 {
        const STAMP: u64 = 0xFFFF << patina_gc::STAMP_SHIFT;
        (self.0 & !STAMP) >> 4
    }

    /// The low three bits: `000` of a fixnum, `001` of any other immediate;
    /// of a heap reference, all but one of its tag's
    #[inline(always)]
    pub fn tag(self) -> u64 {
        self.0 & Self::TAG_MASK
    }

    /// Get the raw u64 representation (for debugging/serialization)
    #[inline(always)]
    pub fn raw(self) -> u64 {
        self.0
    }

    /// This value as a heap word, for the collector's contract
    /// (`patina_gc::Word`): what a provider reports pinned
    /// ([`SlotVisitor::pinned`](crate::GcSlotVisitor::pinned)), or stores in
    /// a slot it owns. The same bits, a check build's stamp included; safe,
    /// as [`Self::raw`] is.
    #[inline(always)]
    pub fn to_word(self) -> patina_gc::Word {
        patina_gc::Word::from_raw(self.0)
    }

    /// The value a heap word holds: [`Self::to_word`]'s inverse, bits for
    /// bits, for the visitors of the collector's contract and the slot
    /// they are lent.
    ///
    /// # Safety
    ///
    /// `word` is one core made: a value's ([`Self::to_word`]), or a slot's
    /// that a `SlotVisitor` left there under its contract's first clause,
    /// the word the slot held. Or the answer goes only to a check that
    /// refuses a word naming nothing in the heap's spaces before it reads
    /// anything: the marker's, the verifier's and a validating accessor's
    /// do.
    #[inline(always)]
    pub(crate) unsafe fn from_word(word: patina_gc::Word) -> Self {
        Self(word.raw())
    }

    /// A fixnum's value from a heap word, or `None` for any other word,
    /// building no reference: for the backends' test visitors, which are
    /// shown words where they live and check the fixnums they planted.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn fixnum_of(word: patina_gc::Word) -> Option<i64> {
        Self(word.raw()).as_fixnum()
    }

    // =========================================================================
    // Type Name (for error messages)
    // =========================================================================

    /// Get the type name of this value (for error messages)
    pub fn type_name(self) -> &'static str {
        if self.is_fixnum() {
            "integer"
        } else if self == Self::TRUE || self == Self::FALSE {
            "boolean"
        } else if self == Self::NULL {
            "null"
        } else if self == Self::EOF {
            "eof-object"
        } else if self == Self::UNSPECIFIED {
            "unspecified"
        } else if self.is_char() {
            "character"
        } else if self.is_immediate_flonum() {
            "real"
        } else if self.is_pair() {
            "pair"
        } else if self.is_vector() {
            "vector"
        } else if self.is_string() {
            "string"
        } else if self.is_closure() {
            "procedure"
        } else if self.is_object() {
            "object" // Sub-type determined by heap header
        } else {
            "unknown"
        }
    }
}

// =========================================================================
// Debug and Display
// =========================================================================

impl fmt::Debug for TaggedValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_fixnum() {
            write!(f, "TaggedValue::fixnum({})", self.as_fixnum_unchecked())
        } else if *self == Self::TRUE {
            write!(f, "TaggedValue::TRUE")
        } else if *self == Self::FALSE {
            write!(f, "TaggedValue::FALSE")
        } else if *self == Self::NULL {
            write!(f, "TaggedValue::NULL")
        } else if *self == Self::EOF {
            write!(f, "TaggedValue::EOF")
        } else if *self == Self::UNSPECIFIED {
            write!(f, "TaggedValue::UNSPECIFIED")
        } else if *self == Self::DEAD_SLOT {
            write!(f, "TaggedValue::DEAD_SLOT")
        } else if self.is_char() {
            write!(f, "TaggedValue::character({:?})", self.as_char_unchecked())
        } else if let Some(real) = self.as_immediate_flonum() {
            write!(f, "TaggedValue::flonum({real:?})")
        } else if self.is_heap_pointer() {
            let kind = if self.is_pair() {
                "pair"
            } else if self.is_vector() {
                "vector"
            } else if self.is_string() {
                "string"
            } else if self.is_closure() {
                "closure"
            } else {
                "object"
            };
            // What it names: its object's address over 16 (5b.5, #1054).
            write!(f, "TaggedValue::{kind}({}", self.identity_bits())?;
            // Two references to one address differ only in their stamps once
            // it is reused, so a check build shows it: without it a failed
            // `assert_eq!` prints the same text on both sides.
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            write!(f, ", gen {}", self.stamp())?;
            write!(f, ")")
        } else {
            write!(f, "TaggedValue({:#018x})", self.0)
        }
    }
}

impl fmt::Display for TaggedValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Display inline values nicely, show placeholders for heap values
        // (heap values need Heap access to display fully)
        if self.is_fixnum() {
            write!(f, "{}", self.as_fixnum_unchecked())
        } else if *self == Self::TRUE {
            write!(f, "#t")
        } else if *self == Self::FALSE {
            write!(f, "#f")
        } else if *self == Self::NULL {
            write!(f, "()")
        } else if *self == Self::EOF {
            write!(f, "#<eof>")
        } else if *self == Self::UNSPECIFIED {
            write!(f, "#<unspecified>")
        } else if *self == Self::DEAD_SLOT {
            write!(f, "#<dead>")
        } else if self.is_char() {
            let c = self.as_char_unchecked();
            match c {
                ' ' => write!(f, "#\\space"),
                '\n' => write!(f, "#\\newline"),
                '\t' => write!(f, "#\\tab"),
                '\r' => write!(f, "#\\return"),
                _ if !c.is_control() && !c.is_whitespace() => write!(f, "#\\{}", c),
                _ => write!(f, "#\\x{:04x}", c as u32),
            }
        } else if let Some(real) = self.as_immediate_flonum() {
            write!(f, "{real:?}")
        // A heap reference shows what it names as bits, its object's address
        // over 16 (5b.5, #1054).
        } else if self.is_pair() {
            write!(f, "#<pair:{}>", self.identity_bits())
        } else if self.is_vector() {
            write!(f, "#<vector:{}>", self.identity_bits())
        } else if self.is_string() {
            write!(f, "#<string:{}>", self.identity_bits())
        } else if self.is_closure() {
            write!(f, "#<closure:{}>", self.identity_bits())
        } else if self.is_object() {
            write!(f, "#<object:{}>", self.identity_bits())
        } else {
            write!(f, "#<unknown:{:#x}>", self.0)
        }
    }
}

// =========================================================================
// Tests
// =========================================================================

// A word of `patina-gc` is this type's bits (5a.2, #1053).
const _: () = assert!(size_of::<TaggedValue>() == size_of::<patina_gc::Word>());
// The collector's poison and dead-register words are core's specials of the
// same bits (5b.1, #1054): its poisoning sweep writes the one, and its
// marker and verifier refuse both in an object.
const _: () = assert!(TaggedValue::GC_POISON.0 == patina_gc::GC_POISON.raw());
const _: () = assert!(TaggedValue::DEAD_SLOT.0 == patina_gc::DEAD_SLOT.raw());
// And the word its marker breaks an ephemeron with (5c.10, #1055).
const _: () = assert!(TaggedValue::BWP.0 == patina_gc::BWP.raw());
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_size() {
        assert_eq!(std::mem::size_of::<TaggedValue>(), 8);
    }

    // -------------------------------------------------------------------------
    // Fixnum tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_fixnum_zero() {
        let v = TaggedValue::fixnum(0);
        assert!(v.is_fixnum());
        assert_eq!(v.as_fixnum_unchecked(), 0);
    }

    #[test]
    fn test_fixnum_positive() {
        for n in [1, 42, 1000, 1_000_000, 1_000_000_000_000i64] {
            let v = TaggedValue::fixnum(n);
            assert!(v.is_fixnum());
            assert_eq!(v.as_fixnum_unchecked(), n);
        }
    }

    #[test]
    fn test_fixnum_negative() {
        for n in [-1, -42, -1000, -1_000_000, -1_000_000_000_000i64] {
            let v = TaggedValue::fixnum(n);
            assert!(v.is_fixnum());
            assert_eq!(v.as_fixnum_unchecked(), n);
        }
    }

    #[test]
    fn test_fixnum_bounds() {
        // Test near the boundaries
        let max = TaggedValue::FIXNUM_MAX;
        let min = TaggedValue::FIXNUM_MIN;

        assert!(TaggedValue::fits_fixnum(max));
        assert!(TaggedValue::fits_fixnum(min));
        assert!(!TaggedValue::fits_fixnum(max + 1));
        assert!(!TaggedValue::fits_fixnum(min - 1));

        let v_max = TaggedValue::fixnum(max);
        let v_min = TaggedValue::fixnum(min);
        assert_eq!(v_max.as_fixnum_unchecked(), max);
        assert_eq!(v_min.as_fixnum_unchecked(), min);
    }

    #[test]
    fn test_fixnum_add() {
        let a = TaggedValue::fixnum(100);
        let b = TaggedValue::fixnum(42);
        let result = a.fixnum_add(b).unwrap();
        assert_eq!(result.as_fixnum_unchecked(), 142);
    }

    #[test]
    fn test_fixnum_add_negative() {
        let a = TaggedValue::fixnum(100);
        let b = TaggedValue::fixnum(-42);
        let result = a.fixnum_add(b).unwrap();
        assert_eq!(result.as_fixnum_unchecked(), 58);
    }

    #[test]
    fn test_fixnum_add_overflow() {
        let a = TaggedValue::fixnum(TaggedValue::FIXNUM_MAX);
        let b = TaggedValue::fixnum(1);
        assert!(a.fixnum_add(b).is_none());
    }

    #[test]
    fn test_fixnum_sub() {
        let a = TaggedValue::fixnum(100);
        let b = TaggedValue::fixnum(42);
        let result = a.fixnum_sub(b).unwrap();
        assert_eq!(result.as_fixnum_unchecked(), 58);
    }

    #[test]
    fn test_fixnum_sub_overflow() {
        let a = TaggedValue::fixnum(TaggedValue::FIXNUM_MIN);
        let b = TaggedValue::fixnum(1);
        assert!(a.fixnum_sub(b).is_none());
    }

    #[test]
    fn test_fixnum_mul() {
        let a = TaggedValue::fixnum(100);
        let b = TaggedValue::fixnum(42);
        let result = a.fixnum_mul(b).unwrap();
        assert_eq!(result.as_fixnum_unchecked(), 4200);
    }

    #[test]
    fn test_fixnum_mul_overflow() {
        let a = TaggedValue::fixnum(TaggedValue::FIXNUM_MAX);
        let b = TaggedValue::fixnum(2);
        assert!(a.fixnum_mul(b).is_none());
    }

    #[test]
    fn test_fixnum_comparisons() {
        let a = TaggedValue::fixnum(100);
        let b = TaggedValue::fixnum(42);
        let c = TaggedValue::fixnum(100);

        assert!(!a.fixnum_lt(b)); // 100 < 42 is false
        assert!(b.fixnum_lt(a)); // 42 < 100 is true
        assert!(!a.fixnum_lt(c)); // 100 < 100 is false

        assert!(a.fixnum_eq(c)); // 100 == 100
        assert!(!a.fixnum_eq(b)); // 100 == 42 is false

        assert!(a.fixnum_le(c)); // 100 <= 100
        assert!(!a.fixnum_le(b)); // 100 <= 42 is false
        assert!(b.fixnum_le(a)); // 42 <= 100
    }

    #[test]
    fn test_fixnum_negative_comparisons() {
        let neg = TaggedValue::fixnum(-10);
        let pos = TaggedValue::fixnum(10);
        let zero = TaggedValue::fixnum(0);

        assert!(neg.fixnum_lt(zero));
        assert!(neg.fixnum_lt(pos));
        assert!(zero.fixnum_lt(pos));
        assert!(!pos.fixnum_lt(neg));
    }

    // -------------------------------------------------------------------------
    // Special value tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_special_values() {
        assert!(TaggedValue::TRUE.is_special());
        assert!(TaggedValue::FALSE.is_special());
        assert!(TaggedValue::NULL.is_special());
        assert!(TaggedValue::EOF.is_special());
        assert!(TaggedValue::UNSPECIFIED.is_special());
    }

    #[test]
    fn test_boolean() {
        assert!(TaggedValue::TRUE.is_boolean());
        assert!(TaggedValue::FALSE.is_boolean());
        assert!(!TaggedValue::NULL.is_boolean());

        assert_eq!(TaggedValue::boolean(true), TaggedValue::TRUE);
        assert_eq!(TaggedValue::boolean(false), TaggedValue::FALSE);
    }

    #[test]
    fn test_truthy() {
        // Only #f is falsy
        assert!(!TaggedValue::FALSE.is_truthy());

        // Everything else is truthy
        assert!(TaggedValue::TRUE.is_truthy());
        assert!(TaggedValue::NULL.is_truthy());
        assert!(TaggedValue::fixnum(0).is_truthy());
        assert!(TaggedValue::character('a').is_truthy());
    }

    #[test]
    fn test_null() {
        assert!(TaggedValue::NULL.is_null());
        assert!(!TaggedValue::FALSE.is_null());
        assert!(!TaggedValue::fixnum(0).is_null());
    }

    #[test]
    fn test_eof() {
        assert!(TaggedValue::EOF.is_eof());
        assert!(!TaggedValue::NULL.is_eof());
    }

    // -------------------------------------------------------------------------
    // Character tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_character_ascii() {
        for c in ['a', 'Z', '0', ' ', '\n', '\t'] {
            let v = TaggedValue::character(c);
            assert!(v.is_char());
            assert_eq!(v.as_char_unchecked(), c);
        }
    }

    #[test]
    fn test_character_unicode() {
        for c in ['λ', '中', '🦀', '∀', '∞'] {
            let v = TaggedValue::character(c);
            assert!(v.is_char());
            assert_eq!(v.as_char_unchecked(), c);
        }
    }

    // -------------------------------------------------------------------------
    // Heap pointer tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_pair_pointer() {
        let v = TaggedValue::test_pair(42);
        assert!(v.is_pair());
        assert!(v.is_heap_pointer());
        assert!(!v.is_immediate());
        assert_eq!(v.identity_bits(), 42);
    }

    #[test]
    fn test_vector_pointer() {
        let v = TaggedValue::test_vector(123);
        assert!(v.is_vector());
        assert!(v.is_heap_pointer());
        assert_eq!(v.identity_bits(), 123);
    }

    #[test]
    fn test_string_pointer() {
        let v = TaggedValue::test_string(456);
        assert!(v.is_string());
        assert!(v.is_heap_pointer());
        assert_eq!(v.identity_bits(), 456);
    }

    #[test]
    fn test_closure_pointer() {
        let v = TaggedValue::test_closure(789);
        assert!(v.is_closure());
        assert!(v.is_heap_pointer());
        assert_eq!(v.identity_bits(), 789);
    }

    #[test]
    fn test_object_pointer() {
        let v = TaggedValue::test_object(999);
        assert!(v.is_object());
        assert!(v.is_heap_pointer());
        assert!(!v.is_record_word());
        assert_eq!(v.test_object_number(), 999);
    }

    // -------------------------------------------------------------------------
    // Type discrimination tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_type_discrimination() {
        let fixnum = TaggedValue::fixnum(42);
        let boolean = TaggedValue::TRUE;
        let null = TaggedValue::NULL;
        let char = TaggedValue::character('x');
        let pair = TaggedValue::test_pair(0);
        let vector = TaggedValue::test_vector(0);
        let string = TaggedValue::test_string(0);
        let closure = TaggedValue::test_closure(0);
        let object = TaggedValue::test_object(0);

        // Each type should only match its own predicate
        assert!(fixnum.is_fixnum() && !fixnum.is_char() && !fixnum.is_pair());
        assert!(boolean.is_boolean() && !boolean.is_fixnum());
        assert!(null.is_null() && null.is_special());
        assert!(char.is_char() && !char.is_fixnum());
        assert!(pair.is_pair() && !pair.is_vector());
        assert!(vector.is_vector() && !vector.is_string());
        assert!(string.is_string() && !string.is_closure());
        assert!(closure.is_closure() && !closure.is_object());
        assert!(object.is_object() && !object.is_pair());
    }

    /// What each of a word's sixteen low nibbles reads as (`PRD/GC_PRD.md`
    /// §5; 5f.3, #1058): one kind, a heap reference where bit 2 is set and
    /// nowhere else, and the same bits back from a heap word. Bits 4 to 7
    /// are such that `001` is a special's.
    #[test]
    fn a_words_low_nibble_says_what_it_is() {
        for nibble in 0..16u64 {
            let value = TaggedValue(0x1_2345_6700 | nibble);
            let kinds = [
                ("fixnum", value.is_fixnum()),
                ("special", value.is_special()),
                ("char", value.is_char()),
                ("flonum", value.is_immediate_flonum()),
                ("pair", value.is_pair()),
                ("closure", value.is_closure()),
                ("vector", value.is_vector()),
                ("record", value.is_record_word()),
                ("string", value.is_string()),
                ("symbol", value.is_symbol_word()),
                ("bytevector", value.is_bytevector_word()),
                ("headered", value.is_headered()),
            ];
            let is: Vec<&str> = kinds.iter().filter(|k| k.1).map(|k| k.0).collect();
            let expected: &[&str] = match nibble {
                0b0000 | 0b1000 => &["fixnum"],
                0b0001 | 0b1001 => &["special"],
                0b0010 | 0b0011 | 0b1010 | 0b1011 => &["flonum"],
                0b0100 => &["pair"],
                0b0101 => &["closure"],
                0b0110 => &["vector"],
                0b0111 => &["record"],
                0b1100 => &["string"],
                0b1101 => &["symbol"],
                0b1110 => &["bytevector"],
                _ => &["headered"],
            };
            assert_eq!(is, expected, "{nibble:04b}");
            assert_eq!(value.is_heap_pointer(), nibble & 0b100 != 0, "{nibble:04b}");
            assert_eq!(value.is_immediate(), nibble & 0b100 == 0, "{nibble:04b}");
            let others = ["record", "symbol", "bytevector", "headered"];
            assert_eq!(
                value.is_object(),
                is.iter().any(|kind| others.contains(kind)),
                "{nibble:04b}"
            );
            // SAFETY: the word is the value's own; the test only compares.
            assert_eq!(unsafe { TaggedValue::from_word(value.to_word()) }, value);
        }
    }

    /// 2^`exponent`, by its bits: `powi` may be an ulp off, and is under Miri.
    fn power_of_two(exponent: i64) -> f64 {
        f64::from_bits(((1023 + exponent) as u64) << 52)
    }

    /// Every double of every binary exponent, with fractions at both ends and
    /// about the middle and of either sign, is a word that reads back as it
    /// was where its magnitude is in [2⁻²⁵⁵, 2²⁵⁷), and no word otherwise
    /// (`PRD/GC_PRD.md` §5, #1058). A flonum's word is of no other kind, no
    /// two are one, and none has the heap bit.
    #[test]
    fn a_flonum_of_the_band_is_a_word_and_no_other_is() {
        let band = power_of_two(-255)..power_of_two(257);
        let mut words = std::collections::HashSet::new();
        let mut made = 0;
        // Every 64th under Miri, the band's first among them.
        let every = if cfg!(miri) { 64 } else { 1 };
        for exponent in (0..=0x7FFu64).step_by(every) {
            for fraction in [0, 1, 0xF, (1 << 51) - 1, 1 << 51, (1 << 52) - 1] {
                for sign in [0, 1 << 63] {
                    let f = f64::from_bits(sign | exponent << 52 | fraction);
                    let word = TaggedValue::immediate_flonum(f);
                    assert_eq!(word.is_some(), band.contains(&f.abs()), "{f:e}");
                    let Some(word) = word else { continue };
                    made += 1;
                    assert!(words.insert(word), "{f:e}");
                    assert_eq!(
                        word.as_immediate_flonum().map(f64::to_bits),
                        Some(f.to_bits())
                    );
                    assert_eq!(word.raw() >> 3 & 1 == 1, f.is_sign_negative(), "{f:e}");
                    assert!(word.is_immediate_flonum() && word.is_immediate(), "{f:e}");
                    assert!(!word.is_heap_pointer() && !word.is_object(), "{f:e}");
                    assert!(!word.is_fixnum() && !word.is_special() && !word.is_char());
                    assert_eq!(word.type_name(), "real");
                }
            }
        }
        assert_eq!(made, 512 / every * 6 * 2);
    }

    /// The edges of the band by name, and the flonums that are no word
    /// whatever the band.
    #[test]
    fn the_edges_of_the_flonum_band() {
        let (low, high) = (power_of_two(-255), power_of_two(257));
        for edge in [low, high.next_down(), 1.0, 0.1, f64::EPSILON] {
            for f in [edge, -edge] {
                let word = TaggedValue::immediate_flonum(f).expect("in the band");
                assert_eq!(word.as_immediate_flonum(), Some(f));
            }
        }
        for out in [
            low.next_down(),
            high,
            0.0,
            f64::MIN_POSITIVE,
            f64::from_bits(1),
            f64::MAX,
            f64::INFINITY,
            f64::NAN,
            f64::from_bits(0x7FF0_0000_0000_0001),
        ] {
            for f in [out, -out] {
                assert_eq!(TaggedValue::immediate_flonum(f), None, "{f:e}");
            }
        }
        for other in [
            TaggedValue::fixnum(-1),
            TaggedValue::NULL,
            TaggedValue::character('a'),
            TaggedValue::DEAD_SLOT,
            TaggedValue::test_pair(7),
        ] {
            assert!(!other.is_immediate_flonum() && other.as_immediate_flonum().is_none());
        }
    }

    /// Every character is one immediate, whatever its code point's bits, and
    /// no special nor reference.
    #[test]
    fn a_character_is_an_immediate_of_its_own_byte() {
        let edges = [
            '\0',
            'A',
            '\u{41}',
            '\u{4100}',
            '\u{D7FF}',
            '\u{E000}',
            char::MAX,
        ];
        for c in edges {
            let v = TaggedValue::character(c);
            assert_eq!(v.raw(), u64::from(u32::from(c)) << 8 | 0x41);
            assert!(v.is_char() && !v.is_special() && !v.is_fixnum() && v.is_immediate());
            assert_eq!(v.as_char(), Some(c));
        }
        assert!(!TaggedValue::FALSE.is_char() && !TaggedValue::fixnum(0x41).is_char());
    }

    // -------------------------------------------------------------------------
    // Debug formatting tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_debug_format() {
        assert_eq!(
            format!("{:?}", TaggedValue::fixnum(42)),
            "TaggedValue::fixnum(42)"
        );
        assert_eq!(format!("{:?}", TaggedValue::TRUE), "TaggedValue::TRUE");
        assert_eq!(format!("{:?}", TaggedValue::FALSE), "TaggedValue::FALSE");
        assert_eq!(format!("{:?}", TaggedValue::NULL), "TaggedValue::NULL");
        assert_eq!(
            format!("{:?}", TaggedValue::character('λ')),
            "TaggedValue::character('λ')"
        );
        let expected = if crate::heap::GC_CHECK {
            "TaggedValue::pair(5, gen 0)"
        } else {
            "TaggedValue::pair(5)"
        };
        assert_eq!(format!("{:?}", TaggedValue::test_pair(5)), expected);
        assert_eq!(
            format!("{:?}", TaggedValue::DEAD_SLOT),
            "TaggedValue::DEAD_SLOT"
        );
    }

    /// A retired register's fill is a special immediate of its own: no heap
    /// reference for the marker to follow, and equal to no value a program
    /// can make, the GC's own markers included.
    #[test]
    fn dead_slot_is_a_distinct_immediate_shown_as_dead() {
        let dead = TaggedValue::DEAD_SLOT;
        assert!(dead.is_special() && dead.is_immediate());
        for other in [
            TaggedValue::FALSE,
            TaggedValue::TRUE,
            TaggedValue::NULL,
            TaggedValue::EOF,
            TaggedValue::UNSPECIFIED,
            TaggedValue::GC_POISON,
            TaggedValue::IMPORTED,
            TaggedValue::UNBOUND,
            TaggedValue::BWP,
        ] {
            assert_ne!(dead, other);
        }
        assert_eq!(dead.to_string(), "#<dead>");
    }

    /// What a read-through record's cell holds (#835) is a special
    /// immediate of its own: no heap reference for the marker to follow,
    /// and equal to no value a program can make, nor to any other marker.
    #[test]
    fn unbound_is_a_distinct_immediate() {
        let unbound = TaggedValue::UNBOUND;
        assert!(unbound.is_special() && unbound.is_immediate());
        assert!(!unbound.is_heap_pointer());
        for other in [
            TaggedValue::FALSE,
            TaggedValue::TRUE,
            TaggedValue::NULL,
            TaggedValue::EOF,
            TaggedValue::UNSPECIFIED,
            TaggedValue::GC_POISON,
            TaggedValue::IMPORTED,
            TaggedValue::DEAD_SLOT,
            TaggedValue::BWP,
        ] {
            assert_ne!(unbound, other, "{other:?}");
        }
    }

    /// A broken ephemeron's word (5c.10, #1055), likewise.
    #[test]
    fn bwp_is_a_distinct_immediate() {
        let bwp = TaggedValue::BWP;
        assert!(bwp.is_special() && bwp.is_immediate() && !bwp.is_heap_pointer());
        for other in [
            TaggedValue::FALSE,
            TaggedValue::TRUE,
            TaggedValue::NULL,
            TaggedValue::EOF,
            TaggedValue::UNSPECIFIED,
            TaggedValue::GC_POISON,
            TaggedValue::IMPORTED,
        ] {
            assert_ne!(bwp, other, "{other:?}");
        }
    }

    /// A table's flag rides in a reference's word and comes out again,
    /// leaving the word as it was, a check build's stamp included, and
    /// `DEAD_SLOT`, which a table keeps where it has no reference yet.
    #[test]
    fn a_table_flag_splits_back_out_of_the_word() {
        let object = TaggedValue::test_object(0xFFFF_FFFF);
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        let object = object.with_stamp(0xFFFF);
        for word in [
            object,
            TaggedValue::test_object(0),
            // An address with every bit it can have (5c.5, #1055).
            TaggedValue(((1 << patina_gc::STAMP_SHIFT) - 16) | TaggedValue::TAG_HEADERED),
            // A symbol's, which owns its name's payload where that is long.
            TaggedValue(((1 << patina_gc::STAMP_SHIFT) - 16) | TaggedValue::TAG_SYMBOL),
            TaggedValue::DEAD_SLOT,
        ] {
            assert_eq!(
                // SAFETY: the bits are `with_flag`'s, of a word the test
                // only compares.
                unsafe { TaggedValue::split_flag(word.with_flag(false)) },
                (word, false)
            );
            // SAFETY: as above.
            let flagged = unsafe { TaggedValue::split_flag(word.with_flag(true)) };
            assert_eq!(flagged, (word, true));
            assert_ne!(word.with_flag(true), word.with_flag(false));
        }
    }

    /// A value goes to a heap word and back bits for bits, under every tag,
    /// a check build's stamp and a table's flag bit included: neither
    /// direction masks. `fixnum_of` reads a fixnum's word and nothing else.
    #[test]
    fn a_word_round_trips() {
        let object = TaggedValue::test_object(0xFFFF_FFFF);
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        let object = object.with_stamp(0xFFFF);
        let pair = TaggedValue::test_pair(7);
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        let pair = pair.with_stamp(3);
        let values = [
            TaggedValue::fixnum(TaggedValue::FIXNUM_MIN),
            TaggedValue::fixnum(-1),
            TaggedValue::fixnum(TaggedValue::FIXNUM_MAX),
            TaggedValue::character('λ'),
            TaggedValue::TRUE,
            TaggedValue::NULL,
            TaggedValue::DEAD_SLOT,
            pair,
            TaggedValue::test_vector(1),
            TaggedValue::test_string(2),
            TaggedValue::test_closure(3),
            object,
            TaggedValue(u64::MAX),
        ];
        for value in values {
            let word = value.to_word();
            assert_eq!(word.raw(), value.raw(), "{value:?}");
            // SAFETY: the word is a value's, made by `to_word`; the test
            // only compares the answer.
            assert_eq!(unsafe { TaggedValue::from_word(word) }, value);
        }
        assert_eq!(
            TaggedValue::fixnum_of(TaggedValue::fixnum(-5).to_word()),
            Some(-5)
        );
        assert_eq!(TaggedValue::fixnum_of(pair.to_word()), None);
        assert_eq!(TaggedValue::fixnum_of(TaggedValue::FALSE.to_word()), None);
    }

    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[test]
    fn a_stamp_leaves_the_address_and_tag_alone() {
        let object = TaggedValue::test_object(u32::MAX);
        let stamped = object.with_stamp(u16::MAX);
        assert_eq!(stamped.identity_bits(), object.identity_bits());
        assert_eq!(stamped.stamp_free_bits(), object.raw());
        assert!(stamped.is_object());
        assert_eq!(stamped.stamp(), u16::MAX);
        assert_eq!(stamped.with_stamp(3).stamp(), 3);
        assert_ne!(stamped, object, "the stamp is part of identity");
        assert_eq!(
            format!("{:?}", TaggedValue::test_pair(7).with_stamp(2)),
            "TaggedValue::pair(7, gen 2)"
        );
        // The word's top 16 bits.
        assert_eq!(stamped.raw() >> 48, u64::from(u16::MAX));
    }
}
