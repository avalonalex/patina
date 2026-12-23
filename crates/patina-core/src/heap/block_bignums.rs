//! Bignums and ratnums in the collector's blocks (GC stage 5d.4, #1056;
//! `PRD/GC_PRD.md` §6; ruling D1b (a)).
//!
//! **A bignum** is its header, which counts its limbs, then the limbs, the
//! magnitude's 64-bit digits, least first, none of them 0 at the top: `8 +
//! 8n` bytes, in the small-object space, or over its 8 KiB in the
//! large-object space. Its sign is its type code, so a bignum is of one of
//! two kinds, [`Bignum`](super::layouts::Bignum) and
//! [`NegativeBignum`](super::layouts::NegativeBignum). It is pointer-free: a
//! limb's bits may be any word's, `GC_POISON`'s among them, so nothing but
//! [`Limbs`] reads them. **A ratnum** is 32 B, its header, its numerator and
//! its denominator, each an exact integer, a fixnum where one fits. Nothing
//! writes either after it is made. Both go to the apart lane, as the flonums
//! do: most of them are a computation's, dead before the next major.
//!
//! **No `num-bigint` value is in the heap.** `heap/numeric.rs` computes with
//! them, copying the limbs of an operand out ([`Limbs::to_bigint`]) and a
//! result's in ([`Heap::alloc_bigint`]). What needs no arithmetic, a sign, a
//! comparison or a ratnum's parts, reads the object where it is.

use super::Heap;
use super::block_objects::{
    BIGNUM, HEADER_CODE, Lane, NEGATIVE_BIGNUM, PADDING, RATNUM, kind_bytes,
};
use super::block_units::{start_of, unit_array_bytes};
use super::layouts::{Bignum, NegativeBignum, Ratnum};
use crate::tagged_value::TaggedValue;
use num_bigint::{BigInt, BigUint, Sign};
use num_rational::BigRational;
use num_traits::ToPrimitive;
use patina_gc::{Address, HeapSlot};
use std::cmp::Ordering;

pub(crate) const RATNUM_BYTES: usize = kind_bytes(&Ratnum::LAYOUT);

/// The bytes a bignum of `limbs` limbs takes: §6's `8 + 8n`, rounded up to a
/// granule. What it is charged at its allocation, and what L counts it by.
///
/// # Panics
///
/// For more bytes than an address space holds.
#[inline]
pub(crate) const fn bignum_bytes(limbs: usize) -> usize {
    unit_array_bytes(&Bignum::LAYOUT, limbs)
}

const _: () = {
    assert!(bignum_bytes(0) == 16 && bignum_bytes(1) == 16 && bignum_bytes(2) == 32);
    assert!(std::mem::offset_of!(Ratnum, num) == 8 && RATNUM_BYTES == 32);
    assert!(std::mem::offset_of!(Ratnum, den) == 16);
};

/// A bignum's sign and limbs, read in place: a view, which borrows the heap,
/// so nothing allocates while it is held.
#[derive(Clone, Copy)]
pub(super) struct Limbs<'h> {
    negative: bool,
    limbs: &'h [HeapSlot],
}

/// The limbs [`Limbs::to_bigint`] copies through the stack.
const ON_THE_STACK: usize = 32;

impl Limbs<'_> {
    fn limb(&self, index: usize) -> u64 {
        self.limbs[index].load().raw()
    }

    /// The bytes of the bignum.
    #[cfg(test)]
    pub(super) fn bytes(&self) -> usize {
        bignum_bytes(self.limbs.len())
    }

    pub(super) fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    /// The number, copied out.
    pub(super) fn to_bigint(self) -> BigInt {
        let halves = |limb: &HeapSlot| {
            let limb = limb.load().raw();
            [limb as u32, (limb >> 32) as u32]
        };
        let magnitude = match self.limbs {
            [] => return BigInt::ZERO,
            [_] => BigUint::from(self.limb(0)),
            [_, _] => BigUint::from(u128::from(self.limb(0)) | u128::from(self.limb(1)) << 64),
            // `num-bigint` takes digits as a slice of halves alone.
            limbs if limbs.len() <= ON_THE_STACK => {
                let mut digits = [0u32; 2 * ON_THE_STACK];
                for (digits, limb) in digits.chunks_exact_mut(2).zip(limbs) {
                    digits.copy_from_slice(&halves(limb));
                }
                BigUint::from_slice(&digits[..2 * limbs.len()])
            }
            limbs => {
                let digits: Vec<u32> = limbs.iter().flat_map(halves).collect();
                BigUint::from_slice(&digits)
            }
        };
        let sign = if self.negative {
            Sign::Minus
        } else {
            Sign::Plus
        };
        BigInt::from_biguint(sign, magnitude)
    }

    /// The flonum nearest the number, an infinity past them all.
    pub(super) fn to_f64(self) -> f64 {
        match self.to_i64() {
            Some(n) => n as f64,
            None => self.to_bigint().to_f64().unwrap_or(f64::INFINITY),
        }
    }

    /// The number as an `i64`, where it is one.
    pub(super) fn to_i64(self) -> Option<i64> {
        let magnitude = match self.limbs {
            [] => 0,
            [_] => self.limb(0),
            _ => return None,
        };
        if self.negative {
            0i64.checked_sub_unsigned(magnitude)
        } else {
            i64::try_from(magnitude).ok()
        }
    }
}

impl PartialEq for Limbs<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Limbs<'_> {}

impl PartialOrd for Limbs<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The order of the numbers: no limb at the top is 0, so the longer
/// magnitude is the greater, and 0, of no limbs, is of the positive kind.
impl Ord for Limbs<'_> {
    fn cmp(&self, other: &Self) -> Ordering {
        let magnitude = |of: &Self| (of.limbs.iter().rev()).map(|limb| limb.load().raw());
        let by_magnitude = || {
            (self.limbs.len().cmp(&other.limbs.len()))
                .then_with(|| magnitude(self).cmp(magnitude(other)))
        };
        match (self.negative, other.negative) {
            (false, false) => by_magnitude(),
            (true, true) => by_magnitude().reverse(),
            (true, false) => Ordering::Less,
            (false, true) => Ordering::Greater,
        }
    }
}

impl Heap {
    /// Allocate a BigInt: a bignum, whether or not `n` fits a fixnum.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_bigint(&mut self, n: BigInt) -> TaggedValue {
        let layout = match n.sign() {
            Sign::Minus => &NegativeBignum::LAYOUT,
            Sign::NoSign | Sign::Plus => &Bignum::LAYOUT,
        };
        let digits = n.iter_u64_digits();
        let len = digits.len();
        let limbs = self.take_units::<u64>(layout, len, Lane::Apart);
        let mut written = 0;
        for digit in digits.take(len) {
            // SAFETY: limb `written` of the `len` that `take_units` took,
            // an initializing store.
            unsafe { limbs.add(written).write(digit) };
            written += 1;
        }
        assert_eq!(written, len, "a bignum's digits are as many as they say");
        self.block_objects_since_gc += 1;
        let bignum = self.object_word(start_of(limbs));
        #[cfg(feature = "gc-census")]
        {
            let bytes = bignum_bytes(len);
            self.census_alloc_block(bignum, crate::census::imp::V_BIGINT, bytes, bytes);
        }
        bignum
    }

    /// Allocate a Rational: a ratnum, whether or not `r` is an integer. Its
    /// parts are kept as they are given, so `r` is in lowest terms, as every
    /// `BigRational` is but one of `new_raw`'s.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_rational(&mut self, r: BigRational) -> TaggedValue {
        let (num, den) = r.into_raw();
        let num = self.bigint_to_tagged(num);
        let den = self.bigint_to_tagged(den);
        let ratnum = self.alloc_words([RATNUM, num.raw(), den.raw(), PADDING], Lane::Apart);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            ratnum,
            crate::census::imp::V_RATIONAL,
            RATNUM_BYTES,
            RATNUM_BYTES,
        );
        ratnum
    }

    /// The bignum `tv`'s limbs, whose header, already read, is `header`: one
    /// of the two kinds'.
    #[inline]
    #[track_caller]
    pub(super) fn limbs_under(&self, tv: TaggedValue, header: u64) -> Limbs<'_> {
        let (len, first) = Self::extent(Address::of_word(tv.to_word()), header);
        Limbs {
            negative: header & HEADER_CODE == NEGATIVE_BIGNUM,
            limbs: self.regions().word_slots(first, len),
        }
    }

    /// The bignum `tv`'s limbs, or `None` for any other value.
    #[inline]
    #[track_caller]
    pub(super) fn limbs(&self, tv: TaggedValue) -> Option<Limbs<'_>> {
        let (header, _) = self.headered(tv)?;
        matches!(header & HEADER_CODE, BIGNUM | NEGATIVE_BIGNUM)
            .then(|| self.limbs_under(tv, header))
    }

    /// The numerator and the denominator of the ratnum `tv`, or `None` for
    /// any other value.
    #[inline]
    #[track_caller]
    pub(super) fn ratnum_parts(&self, tv: TaggedValue) -> Option<(TaggedValue, TaggedValue)> {
        let (_, num) = self.headered_as(tv, RATNUM)?;
        let den = self.second_slot(tv);
        Some((
            Self::read_object_word(tv, num),
            Self::read_object_word(tv, den),
        ))
    }

    /// The exact integer `tv`, copied out, or `None` for any other value.
    pub(super) fn exact_integer(&self, tv: TaggedValue) -> Option<BigInt> {
        if tv.is_fixnum() {
            return Some(tv.as_fixnum_unchecked().into());
        }
        self.limbs(tv).map(Limbs::to_bigint)
    }

    /// The ratnum of the parts `num` and `den`, copied out.
    pub(super) fn rational_of(&self, num: TaggedValue, den: TaggedValue) -> BigRational {
        let part = |tv| (self.exact_integer(tv)).expect("a ratnum's part is an exact integer");
        BigRational::new_raw(part(num), part(den))
    }

    /// Whether one of `a` and `b` is a fixnum and the other a bignum of the
    /// same number, as [`Heap::alloc_bigint`] makes of any.
    #[inline]
    pub(super) fn fixnum_eqv_bignum(&self, a: TaggedValue, b: TaggedValue) -> bool {
        let (n, big) = if a.is_fixnum() { (a, b) } else { (b, a) };
        self.limbs(big)
            .is_some_and(|big| big.to_i64() == Some(n.as_fixnum_unchecked()))
    }

    /// The order of two exact integers, or `None` where either is none.
    pub(super) fn compare_integers(&self, a: TaggedValue, b: TaggedValue) -> Option<Ordering> {
        // A bignum past an `i64` is past every fixnum, on its sign's side.
        let against = |big: Limbs<'_>, n: i64| match big.to_i64() {
            Some(big) => big.cmp(&n),
            None if big.negative => Ordering::Less,
            None => Ordering::Greater,
        };
        Some(match (a.is_fixnum(), b.is_fixnum()) {
            (true, true) => a.as_fixnum_unchecked().cmp(&b.as_fixnum_unchecked()),
            (true, false) => against(self.limbs(b)?, a.as_fixnum_unchecked()).reverse(),
            (false, true) => against(self.limbs(a)?, b.as_fixnum_unchecked()),
            (false, false) => self.limbs(a)?.cmp(&self.limbs(b)?),
        })
    }

    /// Check if value is a BigInt
    #[inline]
    pub fn is_bigint(&self, tv: TaggedValue) -> bool {
        self.limbs(tv).is_some()
    }

    /// Check if value is a Rational
    #[inline]
    pub fn is_rational(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, RATNUM).is_some()
    }

    /// Get BigInt value (if value is a bigint), as a copy.
    pub fn get_bigint(&self, tv: TaggedValue) -> Option<BigInt> {
        self.limbs(tv).map(Limbs::to_bigint)
    }

    /// Get Rational value (if value is a rational), as a copy.
    pub fn get_rational(&self, tv: TaggedValue) -> Option<BigRational> {
        let (num, den) = self.ratnum_parts(tv)?;
        Some(self.rational_of(num, den))
    }
}
