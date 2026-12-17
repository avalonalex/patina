//! The key of a host payload.

/// How many bits of a [`Generation`] a [`HostId`] keeps: with the 32 of its
/// index, 61, so the id fits a fixnum's payload and a heap word holds it
/// (T2-B (a) on #1053, the owner's ruling of 2026-12-15). The generation
/// wraps at `2^29`, so an id kept past `2^29` registrations of the table
/// that reused its slot reads as current; core's `check_owner` catches that
/// case independently, as T2-1 (a) accepted 16 bits for a heap reference.
pub const GENERATION_BITS: u32 = 29;

/// The mask of [`GENERATION_BITS`]: a release build keeps no generation.
#[cfg(any(debug_assertions, feature = "gc-check", test))]
const GENERATION_MASK: u32 = (1 << GENERATION_BITS) - 1;

/// A check build's count of registrations, which a [`HostId`] carries so
/// that an id kept past its entry's drain panics where it is used rather than
/// reading the entry's next tenant (#987). A `u32` below `2^29` in a check
/// build ([`crate::GC_CHECK`]) and nothing in a release one, decided by this
/// crate's cfg alone: the id and the table's slots both carry this type, so
/// no build can compare a stamp with a zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Generation(#[cfg(any(debug_assertions, feature = "gc-check"))] u32);

impl Generation {
    /// This generation, and the counter moved on to the next: one count for
    /// the whole table, so that no two registrations share one until it
    /// wraps, at `2^29` ([`GENERATION_BITS`]).
    #[inline(always)]
    pub fn advance(&mut self) -> Generation {
        let this = *self;
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            self.0 = self.0.wrapping_add(1) & GENERATION_MASK;
        }
        this
    }

    /// The bits an id keeps: zero in a release build.
    #[inline(always)]
    fn bits(self) -> u64 {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            u64::from(self.0)
        }
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        {
            0
        }
    }

    /// The generation of an id's bits, which a release build ignores.
    #[inline(always)]
    fn from_bits(bits: u32) -> Self {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            Self(bits & GENERATION_MASK)
        }
        #[cfg(not(any(debug_assertions, feature = "gc-check")))]
        {
            let _ = bits;
            Self()
        }
    }
}

/// The key of a host payload: its slot in the table, and in a check build
/// the [`Generation`] it was registered under, in one word in every build
/// (T2-B (a) on #1053): the index in bits 0–31, the generation in bits
/// 32–60, zero in a release build, and bits 61–63 clear, so that
/// [`HostId::to_word`] makes a fixnum a heap word can hold. Only core makes
/// and reads one, through the hidden methods below: every function that
/// takes or answers an id is core's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct HostId(u64);

impl HostId {
    /// The id of slot `index`, registered under `generation`. Safe: an id
    /// that names no entry is refused by the table's checks, a stale one by
    /// its generation in a check build.
    #[doc(hidden)]
    #[inline(always)]
    pub fn from_parts(index: u32, generation: Generation) -> Self {
        Self(generation.bits() << 32 | u64::from(index))
    }

    /// The id's slot.
    #[doc(hidden)]
    #[inline(always)]
    pub fn index(self) -> u32 {
        self.0 as u32
    }

    /// The generation the id was registered under.
    #[doc(hidden)]
    #[inline(always)]
    pub fn generation(self) -> Generation {
        Generation::from_bits((self.0 >> 32) as u32)
    }

    /// The id as a heap word: the fixnum of its bits, which the collector
    /// traces as an immediate, so that a block object's host field holds
    /// its id (5c's tree-walker lambda) and a table's
    /// [`HostTable::id_of`](crate::HostTable::id_of) reads it back with
    /// [`HostId::from_word`].
    #[doc(hidden)]
    #[inline(always)]
    pub fn to_word(self) -> crate::Word {
        crate::Word::from_raw(self.0 << 3)
    }

    /// The id a host field's `word` holds, where it holds a fixnum whose
    /// generation bits fit: [`HostId::to_word`]'s inverse. It says nothing
    /// of whether the id names a current entry, which the table judges.
    #[doc(hidden)]
    #[inline(always)]
    pub fn from_word(word: crate::Word) -> Option<Self> {
        let raw = word.raw();
        (raw & 0b111 == 0).then_some(Self(raw >> 3))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_its_parts() {
        let mut next = Generation::default();
        let first = next.advance();
        let second = next.advance();
        let id = HostId::from_parts(7, second);
        assert_eq!((id.index(), id.generation()), (7, second));
        assert_eq!(first == second, !crate::GC_CHECK);
    }

    #[test]
    fn an_id_is_one_word_in_every_build() {
        assert_eq!(size_of::<HostId>(), 8);
        let expected = if crate::GC_CHECK { 4 } else { 0 };
        assert_eq!(size_of::<Generation>(), expected);
    }

    #[test]
    fn an_id_round_trips_through_a_fixnum() {
        let mut next = Generation::default();
        for _ in 0..5 {
            next.advance();
        }
        let generation = next.advance();
        for index in [0, 1, 0x7fff_ffff, u32::MAX] {
            let id = HostId::from_parts(index, generation);
            let word = id.to_word();
            assert_eq!(word.raw() & 0b111, 0, "a fixnum");
            assert_eq!(HostId::from_word(word), Some(id));
        }
        assert_eq!(HostId::from_word(crate::Word::from_raw(0x11)), None);
    }

    #[test]
    fn the_generation_wraps_inside_its_bits() {
        let mut next = Generation::from_bits(GENERATION_MASK);
        let last = next.advance();
        let wrapped = next.advance();
        let id = HostId::from_parts(u32::MAX, last);
        assert_eq!(id.0 >> 61, 0, "bits 61–63 clear");
        assert_eq!(id.generation(), last);
        assert_eq!(wrapped, Generation::default());
        assert_eq!(
            HostId::from_word(id.to_word()).map(HostId::generation),
            Some(last)
        );
    }
}
