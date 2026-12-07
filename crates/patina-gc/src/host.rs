//! The key of a host payload.

/// A check build's count of registrations, which a [`HostId`] carries so
/// that an id kept past its entry's drain panics where it is used rather than
/// reading the entry's next tenant (#987). A `u32` in a check build
/// ([`crate::GC_CHECK`]) and nothing in a release one, decided by this
/// crate's cfg alone: the id and the table's slots both carry this type, so
/// no build can compare a stamp with a zero.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Generation(#[cfg(any(debug_assertions, feature = "gc-check"))] u32);

impl Generation {
    /// This generation, and the counter moved on to the next: one count for
    /// the whole table, so that no two registrations share one. Wraps.
    #[inline(always)]
    pub fn advance(&mut self) -> Generation {
        let this = *self;
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        {
            self.0 = self.0.wrapping_add(1);
        }
        this
    }
}

/// The key of a host payload: its slot in the table, and in a check build
/// the [`Generation`] it was registered under. Only core makes and reads
/// one, through the hidden methods below: every function that takes or
/// answers an id is core's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostId {
    index: u32,
    generation: Generation,
}

impl HostId {
    /// The id of slot `index`, registered under `generation`. Safe: an id
    /// that names no entry is refused by the table's checks, a stale one by
    /// its generation in a check build.
    #[doc(hidden)]
    #[inline(always)]
    pub fn from_parts(index: u32, generation: Generation) -> Self {
        Self { index, generation }
    }

    /// The id's slot.
    #[doc(hidden)]
    #[inline(always)]
    pub fn index(self) -> u32 {
        self.index
    }

    /// The generation the id was registered under.
    #[doc(hidden)]
    #[inline(always)]
    pub fn generation(self) -> Generation {
        self.generation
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
    fn a_release_id_is_its_index_alone() {
        let expected = if crate::GC_CHECK { 8 } else { 4 };
        assert_eq!(size_of::<HostId>(), expected);
        assert_eq!(size_of::<Generation>(), expected - 4);
    }
}
