//! A heap word's bits, and the address a block reference names.

/// A heap word: the 8-byte value a slot holds, as bits. Core's `TaggedValue`
/// is the same bits with their meaning (a low 3-bit tag and a 61-bit
/// payload, `docs/GC_DESIGN.md` §3.2); the collector reads a word only to
/// find the address it names, if it names one. The two stay apart until
/// stage 5b, and core asserts their sizes equal.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Word(u64);

impl Word {
    /// The word whose bits are `bits`.
    #[inline(always)]
    pub const fn from_raw(bits: u64) -> Self {
        Self(bits)
    }

    /// This word's bits.
    #[inline(always)]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// `BWP`, the immediate a broken ephemeron's key and datum hold
/// (`PRD/GC_PRD.md` §5, low byte `0x31`): written by the collector's step 3
/// (§9.9), never a value a program sees (5a.7).
pub const BWP: Word = Word::from_raw(0x31);

/// `GC_POISON`, the special (`PRD/GC_PRD.md` §5, low byte `0xF9`) a check
/// build writes into every granule its poisoning sweep finds free (§16,
/// "Poison under lazy sweep"; 5b.1, #1054). No constructor makes it and no
/// program sees it, so a reader that meets it in an object has followed a
/// stale reference: the marker and the verifier refuse it. Core's
/// `TaggedValue::GC_POISON` is asserted equal to it.
pub const GC_POISON: Word = Word::from_raw(0xF9);

/// `DEAD_SLOT`, the special (§5, low byte `0xE9`) a check build fills a
/// register with once its liveness map retires it (#625). Never stored into
/// an object: core's `check_storable` refuses it, and the verifier reports
/// one it reaches in an object. Core's `TaggedValue::DEAD_SLOT` is asserted
/// equal to it.
pub const DEAD_SLOT: Word = Word::from_raw(0xE9);

/// Where a check build keeps a reference's generation stamp: bits 48–63
/// (#621; ruling T2-1 (a) on #1052, 2026-12-06, for a block address as for an
/// arena index). Core's `TaggedValue::GENERATION_SHIFT` is asserted equal to
/// it, so that one mask serves both forms.
pub const STAMP_SHIFT: u32 = 48;

/// The bits of a word that are a block reference's address: bits 4–47. The
/// tag is in bits 0–2 and an object starts on a 16-byte granule (§7), so
/// bit 3 is clear in an address; the stamp is in bits 48–63.
const ADDRESS_MASK: u64 = ((1 << STAMP_SHIFT) - 1) & !0xF;

/// A byte address in the heap's reservation: a number, never a pointer. A
/// pointer is made from one only against the reservation's base
/// ([`crate::HeapSlot::at`], `base.with_addr`), so that it carries the
/// reservation's provenance (`PRD/GC_PRD.md` §2 decision 4).
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Address(usize);

impl Address {
    /// The address `addr`.
    #[inline(always)]
    pub const fn new(addr: usize) -> Self {
        Self(addr)
    }

    /// The address a block reference's word names: the word less its tag
    /// and, in a check build, its stamp (T2-1 (a): the stamp is masked where
    /// a word becomes a slot). The same mask in every build, since a release
    /// word's stamp bits are zero.
    #[inline(always)]
    pub const fn of_word(word: Word) -> Self {
        Self((word.raw() & ADDRESS_MASK) as usize)
    }

    /// This address as a number.
    #[inline(always)]
    pub const fn get(self) -> usize {
        self.0
    }

    /// The address `bytes` past this one, or `None` past `usize::MAX`.
    #[inline(always)]
    pub const fn checked_add(self, bytes: usize) -> Option<Self> {
        match self.0.checked_add(bytes) {
            Some(addr) => Some(Self(addr)),
            None => None,
        }
    }

    /// Whether this address is a multiple of `align`, a power of two.
    #[inline(always)]
    pub const fn is_aligned(self, align: usize) -> bool {
        debug_assert!(align.is_power_of_two());
        self.0 & (align - 1) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_drops_the_tag_and_the_stamp() {
        let address = 0x0000_1234_5678_9AB0_u64;
        for tag in 0..8 {
            for stamp in [0u64, 1, 0xFFFF] {
                let word = Word::from_raw(address | tag | (stamp << STAMP_SHIFT));
                assert_eq!(Address::of_word(word).get() as u64, address);
            }
        }
    }

    #[test]
    fn the_mask_keeps_bits_4_to_47() {
        assert_eq!(ADDRESS_MASK, 0x0000_FFFF_FFFF_FFF0);
        assert_eq!(
            Address::of_word(Word::from_raw(u64::MAX)).get() as u64,
            ADDRESS_MASK
        );
    }

    #[test]
    fn alignment_and_offsets() {
        let a = Address::new(0x1000);
        assert!(a.is_aligned(16) && a.is_aligned(4096));
        assert!(!Address::new(0x1008).is_aligned(16));
        assert_eq!(a.checked_add(8), Some(Address::new(0x1008)));
        assert_eq!(Address::new(usize::MAX).checked_add(1), None);
    }

    #[test]
    fn a_word_is_its_bits() {
        assert_eq!(Word::from_raw(0xDEAD_BEEF).raw(), 0xDEAD_BEEF);
        assert_eq!(size_of::<Word>(), 8);
    }
}
