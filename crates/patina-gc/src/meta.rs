//! The metadata byte: one per 16 B granule of the data region, the line
//! table at granule size (GC stage 5a.5, #1053; `PRD/GC_PRD.md` §7).
//!
//! | Bits | Field | Valid at | Writer |
//! |---|---|---|---|
//! | 0–2 | [`STATE`]: [`STATE_FREE`] (free, or young and unmarked); 1, 2, 3, the rotating mark [`Epoch`]s; [`STATE_FORWARDED`]; [`STATE_BUSY`], reserved for parallel evacuation; in check builds [`STATE_QUARANTINED`] and [`STATE_QUARANTINED_OLD`], a granule in quarantine | start granule; in quarantine, every granule | collector |
//! | 3 | [`END`]: the last granule of a marked object | last granule | marker |
//! | 4 | [`KEYHINT`]: an ephemeron is pending on this key | start granule | collector |
//! | 5 | [`HASHED`]: an identity hash was taken | start granule | mutator, through [`MetaByte`] |
//! | 6 | [`LOG`]: armed; the first store into this granule must be logged | every granule | the collector arms it, the barrier disarms it |
//! | 7 | [`HASH_MOVED`]: the copy carries a trailing granule with the original hash | start granule | collector |
//!
//! Every bit is named here, each read from the item named: the sweep reads
//! `STATE` and `END` (5a.5) and the marker writes them (5a.6), whose
//! validation and rescan also read `HASH_MOVED`, a moved hash's trailing
//! granule; `KEYHINT` came with ephemerons (5a.7) and `HASHED` with identity
//! hashing (5c.7, `Regions::identity_hash`) and `LOG` with the write
//! barrier (7a, #1492, `space::log`); the rest come with evacuation
//! (stage 8), which first sets `HASH_MOVED`. A granule's byte is at
//! `meta_bias + (address >> 4)`, the shift and the `LOG` bit being §14's
//! `GranuleLog { shift: 4, log_bit: 6 }`, which stage 6 freezes.

#[cfg(not(feature = "threaded"))]
use std::cell::Cell;
#[cfg(feature = "threaded")]
use std::sync::atomic::{AtomicU8, Ordering};

/// Bits 0–2: the granule's state, valid at an object's start granule.
pub const STATE: u8 = 0b111;
/// `STATE` 0: free, or young and not marked.
pub const STATE_FREE: u8 = 0;
/// `STATE` 4: the object has moved, and its first word is the forwarding
/// address (stage 8).
pub const STATE_FORWARDED: u8 = 4;
/// `STATE` 5: reserved for a future parallel evacuation's claim (§7); no
/// stage plans one.
pub const STATE_BUSY: u8 = 5;
/// `STATE` 6, written in check builds only: a granule the latest major
/// freed, which the quarantine holds out of reuse (5b.1, #1054;
/// `PRD/GC_PRD.md` §16). Every granule of a freed object holds it, its other
/// bits cleared; the lazy sweep neither takes nor zeroes it, and
/// classification counts it as occupied.
pub const STATE_QUARANTINED: u8 = 6;
/// `STATE` 7, written in check builds only: a granule the major before the
/// latest freed, still in quarantine. The next major frees it for reuse.
pub const STATE_QUARANTINED_OLD: u8 = 7;
/// Bit 3: the last granule of a marked object.
pub const END: u8 = 1 << 3;
/// Bit 4: an ephemeron is pending on the object as its key.
pub const KEYHINT: u8 = 1 << 4;
/// Bit 5: the object's identity hash was taken.
pub const HASHED: u8 = 1 << 5;
/// Bit 6: the granule's first store must be logged (stage 7's barrier).
pub const LOG: u8 = 1 << 6;
/// Bit 7: the object's copy carries a trailing granule holding the hash it
/// had before it moved.
pub const HASH_MOVED: u8 = 1 << 7;
/// The bits marking keeps at a start granule when it sets `STATE` to the
/// epoch (`PRD/GC_PRD.md` §9.1).
pub const KEPT_BY_MARK: u8 = KEYHINT | HASHED | HASH_MOVED;

/// A mark epoch, the `STATE` a granule marked in the current cycle holds:
/// 1, 2 or 3, rotating at each major, so a flip needs no clearing pass
/// (§9.1). A granule whose `STATE` is another epoch was marked in an earlier
/// cycle, and is dead unless marked again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Epoch(u8);

impl Epoch {
    /// The epoch a heap starts in.
    pub const FIRST: Epoch = Epoch(1);

    /// The epoch's `STATE` value, 1, 2 or 3.
    #[inline(always)]
    pub const fn get(self) -> u8 {
        self.0
    }

    /// The epoch after this one: 1 → 2 → 3 → 1.
    #[inline(always)]
    pub const fn next(self) -> Epoch {
        Epoch(self.0 % 3 + 1)
    }
}

#[cfg(feature = "threaded")]
const _: () = {
    assert!(size_of::<AtomicU8>() == 1);
    assert!(align_of::<AtomicU8>() == 1);
};
const _: () = {
    assert!(size_of::<MetaByte>() == 1);
    assert!(align_of::<MetaByte>() == 1);
};

/// One granule's metadata byte, shared. A `Cell<u8>` in the plain build; in
/// the threaded build's bodies (`threaded`, §18.1) an `AtomicU8` read and
/// written relaxed, as [`HeapSlot`](crate::HeapSlot)'s word is: ordering
/// between mutators is the safe point's and the barrier's, not the byte's.
///
/// Each method answers the bits as a `u8`; the constants above name them.
/// `repr(transparent)`, so that a slice of bytes is a slice of metadata
/// bytes ([`Self::from_mut_slice`]).
#[repr(transparent)]
pub struct MetaByte {
    #[cfg(not(feature = "threaded"))]
    bits: Cell<u8>,
    #[cfg(feature = "threaded")]
    bits: AtomicU8,
}

impl MetaByte {
    /// The byte's bits.
    #[inline(always)]
    pub fn load(&self) -> u8 {
        #[cfg(not(feature = "threaded"))]
        let bits = self.bits.get();
        #[cfg(feature = "threaded")]
        let bits = self.bits.load(Ordering::Relaxed);
        bits
    }

    /// Replace the byte's bits with `bits`.
    #[inline(always)]
    pub fn store(&self, bits: u8) {
        #[cfg(not(feature = "threaded"))]
        self.bits.set(bits);
        #[cfg(feature = "threaded")]
        self.bits.store(bits, Ordering::Relaxed);
    }

    /// Set `bits` in the byte, answering the bits it held before.
    #[inline(always)]
    pub fn fetch_or(&self, bits: u8) -> u8 {
        #[cfg(not(feature = "threaded"))]
        let old = self.bits.replace(self.bits.get() | bits);
        #[cfg(feature = "threaded")]
        let old = self.bits.fetch_or(bits, Ordering::Relaxed);
        old
    }

    /// Keep only `bits` of the byte, answering the bits it held before.
    #[inline(always)]
    pub fn fetch_and(&self, bits: u8) -> u8 {
        #[cfg(not(feature = "threaded"))]
        let old = self.bits.replace(self.bits.get() & bits);
        #[cfg(feature = "threaded")]
        let old = self.bits.fetch_and(bits, Ordering::Relaxed);
        old
    }

    /// Replace the byte's `STATE` with `state`, keeping bits 3–7, and answer
    /// the bits it held before. A one-granule object's start is also its
    /// last granule, so marking it must keep its `END`, and its `LOG` and
    /// [`KEPT_BY_MARK`] bits in any case. In the threaded build a
    /// compare-and-swap loop, so a mutator's concurrent `fetch_or(HASHED)`
    /// is not lost.
    #[inline(always)]
    pub fn set_state(&self, state: u8) -> u8 {
        assert!(state & !STATE == 0, "a STATE wider than three bits");
        #[cfg(not(feature = "threaded"))]
        let old = self.bits.replace(self.bits.get() & !STATE | state);
        #[cfg(feature = "threaded")]
        let old = match self
            .bits
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |bits| {
                Some(bits & !STATE | state)
            }) {
            Ok(old) | Err(old) => old,
        };
        old
    }

    /// The bytes `bytes` as metadata bytes, for as long as they are
    /// borrowed: the shape of `Cell::from_mut(..).as_slice_of_cells()`,
    /// which the plain build is.
    #[inline(always)]
    pub fn from_mut_slice(bytes: &mut [u8]) -> &[MetaByte] {
        #[cfg(not(feature = "threaded"))]
        {
            let cells = Cell::from_mut(bytes).as_slice_of_cells();
            // SAFETY: `MetaByte` is `repr(transparent)` over `Cell<u8>`, so
            // a slice of cells is a slice of metadata bytes of the same
            // length and lifetime.
            unsafe { &*(std::ptr::from_ref(cells) as *const [MetaByte]) }
        }
        #[cfg(feature = "threaded")]
        {
            // `AtomicU8::from_mut_slice` is unstable on 1.97.1.
            let len = bytes.len();
            let metas = bytes.as_mut_ptr().cast::<MetaByte>();
            // SAFETY: `MetaByte` is `repr(transparent)` over `AtomicU8`,
            // which has `u8`'s size and alignment (asserted above); the
            // exclusive borrow of `len` initialised bytes becomes a shared
            // borrow of `len` atomics for the same lifetime, which nothing
            // else can reach.
            unsafe { std::slice::from_raw_parts(metas, len) }
        }
    }
}

impl std::fmt::Debug for MetaByte {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MetaByte({:#010b})", self.load())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIELDS: [u8; 6] = [STATE, END, KEYHINT, HASHED, LOG, HASH_MOVED];

    #[test]
    fn the_fields_are_disjoint_and_cover_the_byte() {
        let mut seen = 0u8;
        for field in FIELDS {
            assert_eq!(seen & field, 0, "{field:#010b} overlaps");
            seen |= field;
        }
        assert_eq!(seen, u8::MAX);
        // §7's values, which JIT code and the barrier will read as numbers.
        assert_eq!(
            (STATE, STATE_FREE, STATE_FORWARDED, STATE_BUSY),
            (0b111, 0, 4, 5)
        );
        assert_eq!(
            [END, KEYHINT, HASHED, LOG, HASH_MOVED],
            [1 << 3, 1 << 4, 1 << 5, 1 << 6, 1 << 7]
        );
        assert_eq!(KEPT_BY_MARK, 0b1011_0000);
        for state in [STATE_FREE, STATE_FORWARDED, STATE_BUSY] {
            assert_eq!(state & !STATE, 0);
        }
        for epoch in [
            Epoch::FIRST,
            Epoch::FIRST.next(),
            Epoch::FIRST.next().next(),
        ] {
            assert_eq!(epoch.get() & !STATE, 0);
            assert!(![STATE_FREE, STATE_FORWARDED, STATE_BUSY].contains(&epoch.get()));
        }
    }

    #[test]
    fn the_granule_and_the_log_bit_are_section_14_s() {
        // `GranuleLog { shift: 4, log_bit: 6 }` (§14), which stage 6 freezes.
        assert_eq!(crate::layout::GRANULE, 1 << 4);
        assert_eq!(LOG, 1 << 6);
    }

    #[test]
    fn the_epoch_rotates_through_three_values() {
        let mut epoch = Epoch::FIRST;
        let mut seen = Vec::new();
        for _ in 0..6 {
            seen.push(epoch.get());
            epoch = epoch.next();
        }
        assert_eq!(seen, [1, 2, 3, 1, 2, 3]);
    }

    #[test]
    fn fetch_or_and_fetch_and_answer_the_old_bits() {
        let mut bytes = [END | LOG];
        let meta = &MetaByte::from_mut_slice(&mut bytes)[0];
        assert_eq!(meta.fetch_or(HASHED), END | LOG);
        assert_eq!(meta.load(), END | LOG | HASHED);
        assert_eq!(meta.fetch_and(!LOG), END | LOG | HASHED);
        assert_eq!(meta.load(), END | HASHED);
        meta.store(0);
        assert_eq!(meta.load(), 0);
    }

    #[test]
    fn set_state_keeps_bits_3_to_7() {
        let mut bytes = [0u8];
        let meta = &MetaByte::from_mut_slice(&mut bytes)[0];
        for rest in [0, END, END | LOG, !STATE] {
            for old in 0..=STATE {
                for state in [STATE_FREE, 1, 2, 3, STATE_FORWARDED, STATE_BUSY] {
                    meta.store(rest | old);
                    assert_eq!(meta.set_state(state), rest | old);
                    assert_eq!(meta.load(), rest | state, "{rest:#b} {old} {state}");
                }
            }
        }
    }

    /// The threaded body's reason: a `fetch_or` racing `set_state` is not
    /// lost. Run by `cargo test -p patina-gc --features threaded`, and by
    /// Miri there, whose scheduler interleaves the two threads.
    #[cfg(feature = "threaded")]
    #[test]
    fn a_racing_fetch_or_survives_set_state() {
        let rounds = if cfg!(miri) { 20 } else { 2_000 };
        for _ in 0..rounds {
            let mut bytes = [0u8];
            let meta = &MetaByte::from_mut_slice(&mut bytes)[0];
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    for state in [1, 2, 3, 1, 2, 3] {
                        meta.set_state(state);
                    }
                });
                scope.spawn(|| {
                    meta.fetch_or(HASHED);
                });
            });
            assert_eq!(meta.load(), HASHED | 3);
        }
    }

    #[test]
    #[should_panic(expected = "a STATE wider than three bits")]
    fn set_state_refuses_bits_outside_state() {
        let mut bytes = [0u8];
        MetaByte::from_mut_slice(&mut bytes)[0].set_state(END);
    }

    #[test]
    fn a_slice_of_bytes_is_a_slice_of_metadata_bytes() {
        let mut bytes = [0u8, END, LOG, 3];
        let metas = MetaByte::from_mut_slice(&mut bytes);
        assert_eq!(metas.len(), 4);
        metas[0].fetch_or(KEYHINT);
        metas[3].set_state(2);
        let read: Vec<u8> = metas.iter().map(MetaByte::load).collect();
        assert_eq!(read, [KEYHINT, END, LOG, 2]);
        assert_eq!(bytes, [KEYHINT, END, LOG, 2]);
    }
}
