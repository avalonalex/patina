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
//! Uses low 3 bits for type tags:
//! - `000` - Fixnum (61-bit signed integer)
//! - `001` - Special values (#t, #f, (), eof, unspecified)
//! - `010` - Character (Unicode codepoint)
//! - `011` - Pair (heap pointer)
//! - `100` - Vector (heap pointer)
//! - `101` - String (heap pointer)
//! - `110` - Closure (heap pointer)
//! - `111` - Object (other heap types, sub-tag in header)
//!
//! TAG_FIXNUM is 0 so fixnum arithmetic doesn't require masking.

use std::fmt;

/// Index into a heap arena (32-bit for compact representation)
///
/// This allows up to 4 billion objects per heap arena.
pub type HeapIndex = u32;

/// Compact 8-byte value representation using tagged pointers
///
/// This is the unified value type for all of Patina. It replaces the
/// larger `Value` enum with a space-efficient representation.
///
/// # Memory Layout
///
/// ```text
/// ┌────────────────────────────────────────────────────────┬─────┐
/// │                    Payload (61 bits)                   │ Tag │
/// │                                                        │(3b) │
/// └────────────────────────────────────────────────────────┴─────┘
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

    /// Number of bits used for tags
    const TAG_BITS: u32 = 3;

    /// Mask for extracting tag bits
    const TAG_MASK: u64 = 0b111;

    // Primary tags (low 3 bits)
    // TAG_FIXNUM is 0b000 so fixnum arithmetic doesn't need masking
    const TAG_FIXNUM: u64 = 0b000; // 61-bit signed integer (immediate)
    const TAG_SPECIAL: u64 = 0b001; // #t, #f, (), eof, unspecified (immediate)
    const TAG_CHAR: u64 = 0b010; // Unicode codepoint (immediate)
    const TAG_PAIR: u64 = 0b011; // Cons cell (heap pointer)
    const TAG_VECTOR: u64 = 0b100; // Vector (heap pointer)
    const TAG_STRING: u64 = 0b101; // String (heap pointer)
    const TAG_CLOSURE: u64 = 0b110; // Closure (heap pointer)
    const TAG_OBJECT: u64 = 0b111; // Other heap objects (sub-tag in header)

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
    pub(crate) const UNBOUND: Self = Self(0xE0 | Self::TAG_SPECIAL);
    /// What the VM writes into a register its per-pc liveness map calls dead,
    /// before a collection or a capture, in a check build
    /// ([`GC_CHECK`](crate::heap::GC_CHECK)); a plain release build writes
    /// [`TaggedValue::UNSPECIFIED`] (#625, GC_PRD §11.1 invariant 3). Never
    /// produced by any constructor and never a value a program holds: the VM
    /// panics when an instruction or a call reads one, and the heap's write
    /// paths panic when one would be stored, so a wrong map is reported where
    /// the dead register is read instead of reading as a legal value. Readers
    /// that only display registers render it as `#<dead>`.
    pub const DEAD_SLOT: Self = Self(0xE8 | Self::TAG_SPECIAL);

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

        let a = self.as_fixnum_unchecked();
        let b = other.as_fixnum_unchecked();

        match a.checked_add(b) {
            Some(sum) if Self::fits_fixnum(sum) => Some(Self::fixnum(sum)),
            _ => None, // Overflow
        }
    }

    /// Fast fixnum subtraction with overflow check
    #[inline(always)]
    pub fn fixnum_sub(self, other: Self) -> Option<Self> {
        debug_assert!(self.is_fixnum() && other.is_fixnum());

        let a = self.as_fixnum_unchecked();
        let b = other.as_fixnum_unchecked();

        match a.checked_sub(b) {
            Some(diff) if Self::fits_fixnum(diff) => Some(Self::fixnum(diff)),
            _ => None,
        }
    }

    /// Fast fixnum multiplication with overflow check
    #[inline(always)]
    pub fn fixnum_mul(self, other: Self) -> Option<Self> {
        debug_assert!(self.is_fixnum() && other.is_fixnum());

        let a = self.as_fixnum_unchecked();
        let b = other.as_fixnum_unchecked();

        match a.checked_mul(b) {
            Some(prod) if Self::fits_fixnum(prod) => Some(Self::fixnum(prod)),
            _ => None,
        }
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
        Self(((c as u64) << Self::TAG_BITS) | Self::TAG_CHAR)
    }

    /// Extract character without checking the tag
    ///
    /// # Safety
    ///
    /// Caller must ensure this is actually a character via `is_char()`.
    #[inline(always)]
    pub fn as_char_unchecked(self) -> char {
        // Safe because we only create valid Unicode codepoints
        char::from_u32((self.0 >> Self::TAG_BITS) as u32).expect("Invalid character in TaggedValue")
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
        (self.0 & Self::TAG_MASK) == Self::TAG_FIXNUM
    }

    /// Check if this is a special value (#t, #f, (), eof, unspecified)
    #[inline(always)]
    pub fn is_special(self) -> bool {
        (self.0 & Self::TAG_MASK) == Self::TAG_SPECIAL
    }

    /// Check if this is a character
    #[inline(always)]
    pub fn is_char(self) -> bool {
        (self.0 & Self::TAG_MASK) == Self::TAG_CHAR
    }

    /// Check if this is a pair
    #[inline(always)]
    pub fn is_pair(self) -> bool {
        (self.0 & Self::TAG_MASK) == Self::TAG_PAIR
    }

    /// Check if this is a vector
    #[inline(always)]
    pub fn is_vector(self) -> bool {
        (self.0 & Self::TAG_MASK) == Self::TAG_VECTOR
    }

    /// Check if this is a string
    #[inline(always)]
    pub fn is_string(self) -> bool {
        (self.0 & Self::TAG_MASK) == Self::TAG_STRING
    }

    /// Check if this is a closure
    #[inline(always)]
    pub fn is_closure(self) -> bool {
        (self.0 & Self::TAG_MASK) == Self::TAG_CLOSURE
    }

    /// Check if this is a generic object (uses sub-tag in heap header)
    #[inline(always)]
    pub fn is_object(self) -> bool {
        (self.0 & Self::TAG_MASK) == Self::TAG_OBJECT
    }

    /// Bits 36–47 of a word: any of them set in a `111` word means a block
    /// address, none an arena index (5c.2, #1055; the rule is #1052's).
    /// An arena index is below 2³² and the word `index << 3 | tag`, so an
    /// arena reference sets nothing at or above bit 35; every reservation a
    /// heap's blocks live in starts at or above 2³⁶ and ends at or below 2⁴⁸
    /// (`patina_gc::reservation::PLACEMENT_LOWEST` and `PLACEMENT_END`),
    /// so a block address sets one of them, and a check build's stamp sits
    /// above them, in bits 48–63. The test goes with the arenas (#1057).
    const BLOCK_BITS: u64 = (patina_gc::reservation::PLACEMENT_END - 1)
        & !(patina_gc::reservation::PLACEMENT_LOWEST - 1);

    /// Whether this is a `111` word that names an object of the object
    /// arena: its tag, and none of [`Self::BLOCK_BITS`]. One mask and one
    /// comparison, as [`Self::is_object`] is. The gate before anything reads
    /// the object arena by a word's index ([`Self::heap_index`]): a `111`
    /// word that is a block address names an object laid out in a block
    /// (5c.3 lays out the first), which no arena holds. A kind's predicate
    /// asks this, so a block word answers "not this kind" until its kind
    /// moves, and the kind's own arm reads it then.
    #[inline(always)]
    pub fn is_arena_object(self) -> bool {
        self.0 & (Self::ARENA_GATE | Self::MIRI_ARENA) == Self::TAG_OBJECT | Self::MIRI_ARENA
    }

    /// The bit an arena `111` word sets under Miri, and nothing elsewhere
    /// (5c.3, #1055). Miri's reservation is an allocation it places where
    /// it likes, a few megabytes up, so its block addresses set none of
    /// [`Self::BLOCK_BITS`], and an arena index could fall inside it. Under
    /// Miri an arena `111` word sets bit 35, which no index reaches
    /// (`index << 3` ends at bit 34) and no address of its reservation
    /// does (`Heap::alloc_vm_code` asserts it): so the gate tells the two
    /// apart there as the magnitude test does in every other build, and an
    /// arena word lies outside the blocks, where the marker reads it as the
    /// foreign space's. [`Self::heap_index`]'s cast drops the bit.
    #[cfg(miri)]
    pub(crate) const MIRI_ARENA: u64 = 1 << 35;
    #[cfg(not(miri))]
    pub(crate) const MIRI_ARENA: u64 = 0;

    /// [`Self::is_arena_object`]'s mask: the tag, and the bits whose being
    /// clear makes a `111` word an arena index. A check build asks
    /// [`Self::BLOCK_BITS`], beneath its stamp; a plain build has no stamp,
    /// and no `111` word of it sets a bit at or above 48, so it asks every
    /// bit from 36 up, the same answer for every word it makes. That mask,
    /// `0xFFFF_FFF0_0000_0007`, is one run of ones around the word, which
    /// arm64 takes as a single logical immediate, as it does `is_object`'s
    /// `7`; the check build's two runs cost an `and` more at every site
    /// (+0.47% instructions on the VM's default sets, measured 2026-12-20).
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    const ARENA_GATE: u64 = Self::BLOCK_BITS | Self::TAG_MASK;
    #[cfg(not(any(debug_assertions, feature = "gc-check")))]
    const ARENA_GATE: u64 = !(patina_gc::reservation::PLACEMENT_LOWEST - 1) | Self::TAG_MASK;

    /// Whether this is a `111` word that is a block address, the other
    /// half of [`Self::is_object`] beside [`Self::is_arena_object`]: the
    /// two are the decoding by magnitude, and the encoding's tests hold
    /// them together.
    #[inline(always)]
    pub fn is_block_object(self) -> bool {
        self.is_object() && !self.is_arena_object()
    }

    /// Bit 3 of a `111` block address: clear in a record's word, set in
    /// every other object's (5d.5, #1056; `PRD/GC_PRD.md` §5's `0111` and
    /// `1111`). A block address is 16-aligned, so the bit is free.
    const HEADERED: u64 = 0b1000;

    /// Whether this word names a record in the collector's blocks: a `111`
    /// block address whose bit 3 is clear. An arena index may leave it clear
    /// too, so the magnitude is asked as well, until the arenas go (#1057).
    #[inline(always)]
    pub(crate) fn is_record_word(self) -> bool {
        self.0 & (Self::TAG_MASK | Self::HEADERED) == Self::TAG_OBJECT && !self.is_arena_object()
    }

    /// Whether this word names an object in the collector's blocks: a pair
    /// (`011`, since 5b.5), a vector (`100`, since 5d.2), a string (`101`,
    /// since 5d.3), a VM closure (`110`, since 5c.4), or a `111` block
    /// address (since 5c.3). Each of those tags names nothing else, but
    /// `111`, which the magnitude test splits ([`Self::is_block_object`]).
    #[inline(always)]
    pub fn is_in_blocks(self) -> bool {
        self.is_heap_pointer() && !self.is_arena_object()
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
        matches!(
            self.0 & Self::TAG_MASK,
            Self::TAG_FIXNUM | Self::TAG_SPECIAL | Self::TAG_CHAR
        )
    }

    /// Check if this is a heap pointer
    #[inline(always)]
    pub fn is_heap_pointer(self) -> bool {
        !self.is_immediate()
    }

    // =========================================================================
    // Heap Pointer Operations
    // =========================================================================
    //
    // The index constructors are crate-private and `unsafe` (5a.0.8c,
    // #1053): a heap reference comes from the heap that owns the slot, which
    // stamps it with the slot's generation in a check build
    // (`heap/check.rs`). A reference minted anywhere else would carry no
    // stamp, so it would be refused as stale once its slot had been reused,
    // and would not be `eq?` to the heap's own reference.
    //
    // Their contract, the same for each: `index` is a slot of the tag's
    // arena, in the heap the word will be read through, that holds the
    // object the word is to name — one the heap has just written (the
    // allocators), or one it is freeing (the sweep, which hands the word
    // only to its slot checks). A word made from any other index names no
    // object, or another one. Today such a word is a logic error but not
    // undefined behaviour: every read through it is bounds-checked, so it
    // panics or reads the wrong object, but for
    // `Heap::vm_code_parts_unchecked`, which is `unsafe` and reads its slot
    // unchecked. Once stage 5b makes a word an address, a read through such
    // a word is undefined behaviour. The contract is stated now, while every
    // caller is in this crate. A test that only compares words builds them
    // with `Self::test_word`; the two other ways to build a word from bits,
    // [`Self::split_flag`] and `Self::from_word` (a word a `SlotVisitor`
    // loaded or left in a slot, 5a.3), are `unsafe` too.

    /// The word of tag `011` over `bits`, for the encoding's own tests: no
    /// pair is at an index since pairs moved into the collector's blocks,
    /// whose words only `Heap::alloc_pair` makes (5b.5, #1054).
    ///
    /// # Safety
    ///
    /// The word is never read through a heap.
    #[cfg(test)]
    #[inline(always)]
    pub(crate) unsafe fn pair(bits: HeapIndex) -> Self {
        Self(((bits as u64) << Self::TAG_BITS) | Self::TAG_PAIR)
    }

    /// A vector's word of index-shaped bits, for the encoding's tests: no
    /// arena allocates one since vectors moved into the collector's blocks
    /// (5d.2, #1056), whose words are addresses (`heap/block_vectors.rs`).
    ///
    /// # Safety
    ///
    /// As [`Self::pair`]'s.
    #[cfg(test)]
    pub(crate) unsafe fn vector(index: HeapIndex) -> Self {
        Self(((index as u64) << Self::TAG_BITS) | Self::TAG_VECTOR)
    }

    /// A string's word of index-shaped bits, for the encoding's tests: no
    /// arena allocates one since strings moved into the collector's blocks
    /// (5d.3, #1056), whose words are addresses (`heap/block_strings.rs`).
    ///
    /// # Safety
    ///
    /// As [`Self::pair`]'s.
    #[cfg(test)]
    pub(crate) unsafe fn string(index: HeapIndex) -> Self {
        Self(((index as u64) << Self::TAG_BITS) | Self::TAG_STRING)
    }

    /// Create a closure word from a heap index, for the encoding's tests. No
    /// arena allocates a `TAG_CLOSURE` value: a VM closure is a `110` word
    /// at its address in the blocks since 5c.4 (`heap/block_closures.rs`).
    ///
    /// # Safety
    ///
    /// No arena holds a `TAG_CLOSURE` object, so no index meets the
    /// contract above: the word may be compared and taken apart, never read
    /// through a heap.
    #[cfg(test)]
    #[inline(always)]
    pub(crate) unsafe fn closure(index: HeapIndex) -> Self {
        Self(((index as u64) << Self::TAG_BITS) | Self::TAG_CLOSURE)
    }

    /// Create a generic object pointer from a heap index.
    ///
    /// # Safety
    ///
    /// `index` is a slot of the object arena that holds the object the word
    /// is to name, in the heap the word will be read through: the contract
    /// above.
    #[inline(always)]
    pub(crate) unsafe fn object(index: HeapIndex) -> Self {
        Self(((index as u64) << Self::TAG_BITS) | Self::TAG_OBJECT | Self::MIRI_ARENA)
    }

    /// The word `make` builds from `index`, for a test that compares words
    /// and takes them apart but never reads one through a heap: a table
    /// keyed by its owners' words (the port, code, host-payload and
    /// finalization tables), or the encoding itself.
    ///
    /// Test-only, and safe to call because a word outside the constructors'
    /// contract is memory-safe until stage 5b (the contract above): read
    /// through a heap, it panics or reads the wrong object. Stage 5b, which
    /// makes a word an address, turns this into an `unsafe fn`.
    #[cfg(test)]
    pub(crate) fn test_word(make: unsafe fn(HeapIndex) -> Self, index: HeapIndex) -> Self {
        // SAFETY: test-only; every caller compares the word or takes it
        // apart, and a read through a word outside the contract is
        // bounds-checked until 5b.
        unsafe { make(index) }
    }

    /// Where a check build keeps a heap reference's allocation generation:
    /// bits 48–63 of the word, above the 32-bit index in bits 3–34 that
    /// [`Self::heap_index`] reads, so the index needs no masking. Bits 35–47
    /// stay zero in an arena reference ([`Self::BETWEEN_INDEX_AND_STAMP`]):
    /// stage 5's block addresses are told from arena indices by a bit set
    /// there, and a stamp at bits 40–55, where it sat until #1053, would
    /// have read as one.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    const GENERATION_SHIFT: u32 = 48;

    /// Bits 35–47 of the word: above an arena index, below a check build's
    /// stamp. No arena reference sets one.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    const BETWEEN_INDEX_AND_STAMP: u64 = (((1 << 13) - 1) << 35) & !Self::MIRI_ARENA;

    /// This reference with its generation stamp set to `generation` (#621).
    /// Only the heap stamps, with the generation of the slot it names.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[inline(always)]
    pub(crate) fn with_generation(self, generation: u16) -> Self {
        const MASK: u64 = 0xFFFF << TaggedValue::GENERATION_SHIFT;
        Self((self.0 & !MASK) | (u64::from(generation) << Self::GENERATION_SHIFT))
    }

    /// The bit a table clears in an object's word to keep a flag of its own
    /// beside it ([`Self::with_flag`]): bit 0, which an object's tag, `111`,
    /// and `DEAD_SLOT`'s, `001`, both set. It was bit 47 until a payload's
    /// owner could be in the blocks (5c.5, #1055), whose addresses use it.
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
    /// bits, as the index constructors build one from an index, and the
    /// answer is read as a reference (5a.0.8c, #1053).
    #[inline(always)]
    pub(crate) unsafe fn split_flag(bits: u64) -> (Self, bool) {
        (Self(bits | Self::TABLE_FLAG), bits & Self::TABLE_FLAG == 0)
    }

    /// This word's bits less a check build's generation stamp (#621): the
    /// same in every build for one slot, whoever its tenant is. For a key
    /// that must not tell a slot's tenants apart (a binding record's, by
    /// the rulings of 2026-11-03), taken from the word itself and not
    /// rebuilt from an index (5a.0.7, #1053).
    #[inline(always)]
    pub(crate) fn stamp_free_bits(self) -> u64 {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            self.with_generation(0).0
        }
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        {
            self.0
        }
    }

    /// The generation a check build stamped into this heap reference: that of
    /// its slot when the reference was made.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[inline(always)]
    pub(crate) fn generation(self) -> u16 {
        (self.0 >> Self::GENERATION_SHIFT) as u16
    }

    /// Extract heap index (unchecked)
    ///
    /// # Safety
    ///
    /// Caller must ensure this is a heap pointer via `is_heap_pointer()`.
    #[inline(always)]
    pub fn heap_index(self) -> HeapIndex {
        debug_assert!(self.is_heap_pointer());
        // The cast below would drop these bits and index an arena with what
        // is left, so a word that is not an arena index is refused first
        // (#1053). Until stage 5 moves a kind into blocks no heap makes one.
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        // Under Miri a block address sets none of those bits, and a `111`
        // word is an index only with `MIRI_ARENA` set.
        assert!(
            self.is_immediate()
                || (self.0 & Self::BETWEEN_INDEX_AND_STAMP == 0
                    && (Self::MIRI_ARENA == 0 || !self.is_object() || self.is_arena_object())),
            "a heap reference with a bit set between its index and its stamp \
             is not an arena index: {:#018x}",
            self.0
        );
        (self.0 >> Self::TAG_BITS) as HeapIndex
    }

    /// What a heap reference names, as bits, for the formatters and an arena
    /// object's identity hash (5b.3, #1054): the word less a check build's
    /// stamp, its tag shifted out. An object of the blocks hashes by its
    /// place in the data (5c.7, #1055). An arena reference's is its
    /// index ([`Self::heap_index`]), the same bits; a block pair's is its
    /// address over 8, which `heap_index` would cut to 32 bits, or refuse in
    /// a check build.
    #[inline(always)]
    pub(crate) fn identity_bits(self) -> u64 {
        const STAMP: u64 = 0xFFFF << patina_gc::STAMP_SHIFT;
        (self.0 & !STAMP) >> Self::TAG_BITS
    }

    /// Get the raw tag of this value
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
    /// The index constructors' contract (above), for a word: `word` is one
    /// core made — a value's ([`Self::to_word`]), or a slot's that a
    /// `SlotVisitor` left there under its contract's first clause, the word
    /// the slot held — or, where the answer goes only to the marker, any
    /// bits: today the marker accepts any word without undefined behaviour,
    /// since it bounds-checks every index it reads (`MarkBits::set`, the
    /// arenas, `check_reached`), and a forged word is a logic error. At
    /// stage 5b, when a word is an address, only a word core made.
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
            // What it names, as bits: an arena slot's index, or a block
            // object's address over 8 (5b.5, #1054), which has no index.
            write!(f, "TaggedValue::{kind}({}", self.identity_bits())?;
            // Two references to one slot differ only in their stamps once the
            // slot is reused, so a check build shows it: without it a failed
            // `assert_eq!` prints the same text on both sides.
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            write!(f, ", gen {}", self.generation())?;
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
        // A heap reference shows what it names as bits, an arena slot's
        // index or a block object's address over 8 (5b.5, #1054).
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

// A word of `patina-gc` is this type's bits (5a.2, #1053), and its stamp is
// where a check build stamps an arena index (T2-1 (a) on #1052), so that
// `patina_gc::Address::of_word` masks both forms.
const _: () = assert!(size_of::<TaggedValue>() == size_of::<patina_gc::Word>());
#[cfg(any(debug_assertions, feature = "gc-check"))]
const _: () = assert!(TaggedValue::GENERATION_SHIFT == patina_gc::STAMP_SHIFT);
// The collector's poison and dead-register words are core's specials of the
// same bits (5b.1, #1054): its poisoning sweep writes the one, and its
// marker and verifier refuse both in an object.
const _: () = assert!(TaggedValue::GC_POISON.0 == patina_gc::GC_POISON.raw());
const _: () = assert!(TaggedValue::DEAD_SLOT.0 == patina_gc::DEAD_SLOT.raw());
// And the word its marker breaks an ephemeron with (5c.10, #1055).
const _: () = assert!(TaggedValue::BWP.0 == patina_gc::BWP.raw());
// The magnitude test under `111` (5c.2, #1055): no arena reference sets a
// block bit, at the index's top (`u32::MAX << 3`, bit 34) nor in a check
// build's stamp, and the bits are exactly 36 to 47.
const _: () = assert!(TaggedValue::BLOCK_BITS == 0x0000_FFF0_0000_0000);
const _: () = assert!(((u32::MAX as u64) << TaggedValue::TAG_BITS) & TaggedValue::BLOCK_BITS == 0);
#[cfg(any(debug_assertions, feature = "gc-check"))]
const _: () = assert!((0xFFFF_u64 << TaggedValue::GENERATION_SHIFT) & TaggedValue::BLOCK_BITS == 0);
// The gate's mask asks the block bits and nothing an arena reference
// sets; a plain build's asks the bits above them too, which only a stamp
// would set, and a plain build stamps nothing.
const _: () = assert!(TaggedValue::ARENA_GATE & TaggedValue::BLOCK_BITS == TaggedValue::BLOCK_BITS);
const _: () = assert!(((u32::MAX as u64) << TaggedValue::TAG_BITS) & TaggedValue::ARENA_GATE == 0);
const _: () = assert!(
    TaggedValue::ARENA_GATE & (patina_gc::reservation::PLACEMENT_LOWEST - 1)
        == TaggedValue::TAG_MASK
);

#[cfg(test)]
mod tests {
    use super::*;

    /// A `111` word at the address of a block object of `heap`: a pair's
    /// granule with the tag of an object with a header. Never read through the heap; the
    /// encoding's decoding of it is what is tested (5c.2, #1055).
    fn block_object_word(heap: &mut crate::Heap) -> TaggedValue {
        let pair = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        TaggedValue(
            (pair.0 & !TaggedValue::TAG_MASK) | TaggedValue::TAG_OBJECT | TaggedValue::HEADERED,
        )
    }

    /// Both forms of a `111` word decode (5c.2, #1055): an arena index, an
    /// arena object the heap made among them, as an index; a block
    /// address, stamp and all in a check build, as the word. And a block
    /// word answers no kind of the arena's: a predicate reads no index.
    #[test]
    fn an_arena_and_a_block_111_word_both_decode() {
        let mut heap = crate::Heap::new();
        for arena in [
            TaggedValue::test_word(TaggedValue::object, 0),
            TaggedValue::test_word(TaggedValue::object, 5),
            TaggedValue::test_word(TaggedValue::object, u32::MAX),
            heap.alloc_vm_continuation(vec![]),
        ] {
            assert!(arena.is_object() && arena.is_arena_object() && !arena.is_block_object());
            // Whatever its fourth bit, an index's lowest: 0, 1 and 1 here.
            assert!(!arena.is_record_word());
            assert_eq!(
                arena.heap_index(),
                (arena.0 >> TaggedValue::TAG_BITS) as HeapIndex
            );
        }

        let block = block_object_word(&mut heap);
        // The kinds' predicates first: with the magnitude test forced to
        // "arena", each reads an index, and the check build panics there.
        assert!(!heap.is_symbol(block) && !heap.is_procedure(block) && !heap.is_record(block));
        assert!(block.is_object() && block.is_block_object() && !block.is_arena_object());
        let address = patina_gc::Address::of_word(block.to_word()).get() as u64;
        // Miri places its reservation below the bit its arena words set
        // (`MIRI_ARENA`); every other build, where the magnitude test sees.
        let placed = if cfg!(miri) {
            0..TaggedValue::MIRI_ARENA
        } else {
            patina_gc::reservation::PLACEMENT_LOWEST..patina_gc::reservation::PLACEMENT_END
        };
        assert!(
            placed.contains(&address),
            "a block address is placed where the gate sees it: {address:#x}"
        );

        for other in [
            TaggedValue::fixnum(-1),
            TaggedValue::NULL,
            heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL),
            TaggedValue::test_word(TaggedValue::vector, 3),
        ] {
            assert!(!other.is_arena_object() && !other.is_block_object());
        }
    }

    /// The positive control of the decoding (5c.2, #1055): a block address
    /// that reached [`TaggedValue::heap_index`] would index the object arena
    /// with its low bits, so a check build refuses it there. With the
    /// magnitude test forced to "arena", the test above panics here.
    #[cfg(any(debug_assertions, feature = "gc-check"))]
    #[test]
    #[should_panic(expected = "is not an arena index")]
    fn a_block_address_reaching_heap_index_panics() {
        let mut heap = crate::Heap::new();
        let block = block_object_word(&mut heap);
        let _ = block.heap_index();
    }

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
        let v = TaggedValue::test_word(TaggedValue::pair, 42);
        assert!(v.is_pair());
        assert!(v.is_heap_pointer());
        assert!(!v.is_immediate());
        assert_eq!(v.heap_index(), 42);
    }

    #[test]
    fn test_vector_pointer() {
        let v = TaggedValue::test_word(TaggedValue::vector, 123);
        assert!(v.is_vector());
        assert!(v.is_heap_pointer());
        assert_eq!(v.heap_index(), 123);
    }

    #[test]
    fn test_string_pointer() {
        let v = TaggedValue::test_word(TaggedValue::string, 456);
        assert!(v.is_string());
        assert!(v.is_heap_pointer());
        assert_eq!(v.heap_index(), 456);
    }

    #[test]
    fn test_closure_pointer() {
        let v = TaggedValue::test_word(TaggedValue::closure, 789);
        assert!(v.is_closure());
        assert!(v.is_heap_pointer());
        assert_eq!(v.heap_index(), 789);
    }

    #[test]
    fn test_object_pointer() {
        let v = TaggedValue::test_word(TaggedValue::object, 999);
        assert!(v.is_object());
        assert!(v.is_heap_pointer());
        assert_eq!(v.heap_index(), 999);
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
        let pair = TaggedValue::test_word(TaggedValue::pair, 0);
        let vector = TaggedValue::test_word(TaggedValue::vector, 0);
        let string = TaggedValue::test_word(TaggedValue::string, 0);
        let closure = TaggedValue::test_word(TaggedValue::closure, 0);
        let object = TaggedValue::test_word(TaggedValue::object, 0);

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
        assert_eq!(
            format!("{:?}", TaggedValue::test_word(TaggedValue::pair, 5)),
            expected
        );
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
        let object = TaggedValue::test_word(TaggedValue::object, 0xFFFF_FFFF);
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        let object = object.with_generation(0xFFFF);
        for word in [
            object,
            TaggedValue::test_word(TaggedValue::object, 0),
            // A block's address with every bit it can have (5c.5, #1055).
            TaggedValue((patina_gc::reservation::PLACEMENT_END - 16) | 0b111),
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
        let object = TaggedValue::test_word(TaggedValue::object, 0xFFFF_FFFF);
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        let object = object.with_generation(0xFFFF);
        let pair = TaggedValue::test_word(TaggedValue::pair, 7);
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        let pair = pair.with_generation(3);
        let values = [
            TaggedValue::fixnum(TaggedValue::FIXNUM_MIN),
            TaggedValue::fixnum(-1),
            TaggedValue::fixnum(TaggedValue::FIXNUM_MAX),
            TaggedValue::character('λ'),
            TaggedValue::TRUE,
            TaggedValue::NULL,
            TaggedValue::DEAD_SLOT,
            pair,
            TaggedValue::test_word(TaggedValue::vector, 1),
            TaggedValue::test_word(TaggedValue::string, 2),
            TaggedValue::test_word(TaggedValue::closure, 3),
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
    fn generation_stamp_leaves_the_index_and_tag_alone() {
        let max_index = TaggedValue::test_word(TaggedValue::object, HeapIndex::MAX);
        let stamped = max_index.with_generation(u16::MAX);
        assert_eq!(stamped.heap_index(), HeapIndex::MAX);
        assert!(stamped.is_object());
        assert_eq!(stamped.generation(), u16::MAX);
        assert_eq!(stamped.with_generation(3).generation(), 3);
        assert_ne!(stamped, max_index, "the stamp is part of identity");
        assert_eq!(
            format!(
                "{:?}",
                TaggedValue::test_word(TaggedValue::pair, 7).with_generation(2)
            ),
            "TaggedValue::pair(7, gen 2)"
        );
        // The stamp is the word's top 16 bits and leaves bits 35–47 alone.
        assert_eq!(stamped.raw() >> 48, u64::from(u16::MAX));
        assert_eq!(stamped.raw() & TaggedValue::BETWEEN_INDEX_AND_STAMP, 0);
    }

    /// A positive control (#1053): each bit between the index and the stamp
    /// makes `heap_index` refuse the word, under each heap tag. A plain
    /// release build has no check and reports this ignored.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    fn a_check_build_refuses_an_index_with_a_bit_between_it_and_the_stamp() {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            let references = [
                TaggedValue::test_word(TaggedValue::pair, 7),
                TaggedValue::test_word(TaggedValue::vector, 7),
                TaggedValue::test_word(TaggedValue::string, 7),
                TaggedValue::test_word(TaggedValue::closure, 7),
                TaggedValue::test_word(TaggedValue::object, 7),
            ];
            for reference in references {
                assert_eq!(reference.with_generation(u16::MAX).heap_index(), 7);
                for bit in 35..48 {
                    // Under Miri an arena `111` word sets bit 35 itself.
                    if 1 << bit == TaggedValue::MIRI_ARENA {
                        continue;
                    }
                    let word = TaggedValue(reference.0 | 1 << bit);
                    let refused = std::panic::catch_unwind(|| word.heap_index());
                    let message = refused.expect_err("heap_index accepted the word");
                    let message = message.downcast_ref::<String>().expect("a message");
                    assert!(message.contains("is not an arena index"), "{message}");
                }
            }
        }
    }
}
