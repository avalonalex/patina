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
//! result's in ([`Heap::alloc_bigint`]). What takes no longer than such a
//! copy reads the limbs where they are: a sign, a comparison, a sum, a
//! difference ([`Heap::integer_sum`]) and a product by one limb
//! ([`Heap::integer_product_by_a_limb`]), which through `num-bigint` took
//! 2.5 times as long from 500 limbs on.

use super::Heap;
use super::block_objects::{
    BIGNUM, HEADER_CODE, Lane, NEGATIVE_BIGNUM, PADDING, RATNUM, kind_bytes,
};
use super::block_units::{start_of, unit_array_bytes};
use super::layouts::{Bignum, NegativeBignum, Ratnum};
use crate::census::header_test;
use crate::tagged_value::TaggedValue;
use num_bigint::{BigInt, BigUint, Sign};
use num_rational::BigRational;
use num_traits::ToPrimitive;
use patina_gc::{Address, HeapSlot, Word};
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

    /// The order of the magnitudes.
    fn cmp_magnitude(&self, other: &Self) -> Ordering {
        let magnitude = |of: &Self| (of.limbs.iter().rev()).map(|limb| limb.load().raw());
        (self.limbs.len().cmp(&other.limbs.len()))
            .then_with(|| magnitude(self).cmp(magnitude(other)))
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
                let mut digits = vec![0u32; 2 * limbs.len()];
                for (digits, limb) in digits.chunks_exact_mut(2).zip(limbs) {
                    digits.copy_from_slice(&halves(limb));
                }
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

/// An exact integer's sign and limbs, a fixnum's in a slot of its own.
struct Operand<'h> {
    negative: bool,
    own: HeapSlot,
    bignum: Option<&'h [HeapSlot]>,
}

impl Operand<'_> {
    fn limbs(&self) -> Limbs<'_> {
        let own = match self.own.load().raw() {
            0 => &[],
            _ => std::slice::from_ref(&self.own),
        };
        Limbs {
            negative: self.negative,
            limbs: self.bignum.unwrap_or(own),
        }
    }
}

/// Where an operation of this module makes its limbs, before it is known how
/// many are not 0 at the top: on the stack where they are few.
struct Made {
    few: [u64; ON_THE_STACK + 1],
    many: Vec<u64>,
}

impl Made {
    const fn new() -> Self {
        Self {
            few: [0; ON_THE_STACK + 1],
            many: Vec::new(),
        }
    }

    /// `len` limbs, each 0: asked for once.
    fn limbs(&mut self, len: usize) -> &mut [u64] {
        if len <= self.few.len() {
            &mut self.few[..len]
        } else {
            self.many = vec![0; len];
            &mut self.many
        }
    }
}

/// The sum of two magnitudes, in `sum`, one limb longer than `long`, which
/// is no shorter than `short`.
fn add_magnitudes(long: &[HeapSlot], short: &[HeapSlot], sum: &mut [u64]) {
    let (low, high) = long.split_at(short.len());
    let (sum_low, sum_high) = sum.split_at_mut(short.len());
    let mut carry = false;
    for ((sum, x), y) in sum_low.iter_mut().zip(low).zip(short) {
        let (partial, first) = x.load().raw().overflowing_add(y.load().raw());
        let (limb, second) = partial.overflowing_add(u64::from(carry));
        (*sum, carry) = (limb, first | second);
    }
    for (sum, x) in sum_high.iter_mut().zip(high) {
        (*sum, carry) = x.load().raw().overflowing_add(u64::from(carry));
    }
    sum_high[high.len()] = u64::from(carry);
}

/// The difference of two magnitudes, `more` no less than `less`, in
/// `difference`, as long as `more` at least.
fn subtract_magnitudes(more: &[HeapSlot], less: &[HeapSlot], difference: &mut [u64]) {
    let (low, high) = more.split_at(less.len());
    let (difference_low, difference_high) = difference.split_at_mut(less.len());
    let mut borrow = false;
    for ((difference, x), y) in difference_low.iter_mut().zip(low).zip(less) {
        let (partial, first) = x.load().raw().overflowing_sub(y.load().raw());
        let (limb, second) = partial.overflowing_sub(u64::from(borrow));
        (*difference, borrow) = (limb, first | second);
    }
    for (difference, x) in difference_high.iter_mut().zip(high) {
        (*difference, borrow) = x.load().raw().overflowing_sub(u64::from(borrow));
    }
    debug_assert!(!borrow, "the greater magnitude first");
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
        match (self.negative, other.negative) {
            (false, false) => self.cmp_magnitude(other),
            (true, true) => self.cmp_magnitude(other).reverse(),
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
    pub fn alloc_bigint(&self, n: BigInt) -> TaggedValue {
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
        self.bignum_made(limbs, len)
    }

    /// The integer of the sign and the limbs given, 0 at the top or not: a
    /// fixnum where it fits one.
    fn integer_of_limbs(&self, negative: bool, limbs: &[u64]) -> TaggedValue {
        let len = limbs
            .iter()
            .rposition(|&limb| limb != 0)
            .map_or(0, |i| i + 1);
        let small = match limbs[..len] {
            [] => Some(0),
            [limb] if negative => 0i64.checked_sub_unsigned(limb),
            [limb] => i64::try_from(limb).ok(),
            _ => None,
        };
        if let Some(n) = small
            && TaggedValue::fits_fixnum(n)
        {
            return TaggedValue::fixnum(n);
        }
        let layout = if negative {
            &NegativeBignum::LAYOUT
        } else {
            &Bignum::LAYOUT
        };
        let to = self.take_units::<u64>(layout, len, Lane::Apart);
        // SAFETY: the `len` limbs `take_units` took, which no reference
        // covers: a slice of the caller's is none of the heap's.
        unsafe { to.copy_from_nonoverlapping(limbs.as_ptr(), len) };
        self.bignum_made(to, len)
    }

    /// The word of the bignum whose `len` limbs, written, are at `limbs`.
    fn bignum_made(&self, limbs: *mut u64, len: usize) -> TaggedValue {
        let bignum = self.object_word(start_of(limbs));
        #[cfg(feature = "gc-census")]
        {
            let bytes = bignum_bytes(len);
            self.census_alloc_block(bignum, crate::census::imp::V_BIGINT, bytes, bytes);
        }
        #[cfg(not(feature = "gc-census"))]
        let _ = len;
        bignum
    }

    /// The exact integer `tv`, to be read limb by limb, or `None` for any
    /// other value.
    #[inline]
    fn operand(&self, tv: TaggedValue) -> Option<Operand<'_>> {
        if tv.is_fixnum() {
            let n = tv.as_fixnum_unchecked();
            return Some(Operand {
                negative: n < 0,
                own: HeapSlot::new(Word::from_raw(n.unsigned_abs())),
                bignum: None,
            });
        }
        let Limbs { negative, limbs } = self.limbs(tv)?;
        Some(Operand {
            negative,
            own: HeapSlot::new(Word::from_raw(0)),
            bignum: Some(limbs),
        })
    }

    /// `a + b`, or `a - b` where `subtract`, of two exact integers, or
    /// `None` where either is none.
    pub(super) fn integer_sum(
        &self,
        a: TaggedValue,
        b: TaggedValue,
        subtract: bool,
    ) -> Option<TaggedValue> {
        let (x, y) = (self.operand(a)?, self.operand(b)?);
        let (x, mut y) = (x.limbs(), y.limbs());
        y.negative ^= subtract;
        let mut made = Made::new();
        let sum;
        let negative = if x.negative == y.negative {
            let (long, short) = if x.limbs.len() < y.limbs.len() {
                (y, x)
            } else {
                (x, y)
            };
            sum = made.limbs(long.limbs.len() + 1);
            add_magnitudes(long.limbs, short.limbs, sum);
            x.negative
        } else {
            let (more, less) = if x.cmp_magnitude(&y).is_lt() {
                (y, x)
            } else {
                (x, y)
            };
            sum = made.limbs(more.limbs.len());
            subtract_magnitudes(more.limbs, less.limbs, sum);
            more.negative
        };
        Some(self.integer_of_limbs(negative, sum))
    }

    /// `a * b` of two exact integers, one of them of one limb at most, or
    /// `None` for any others.
    pub(super) fn integer_product_by_a_limb(
        &self,
        a: TaggedValue,
        b: TaggedValue,
    ) -> Option<TaggedValue> {
        let (x, y) = (self.operand(a)?, self.operand(b)?);
        let (x, y) = (x.limbs(), y.limbs());
        let (long, by) = match (x.limbs, y.limbs) {
            (long, []) | ([], long) => (&long[..0], 0),
            (long, [by]) | ([by], long) => (long, by.load().raw()),
            _ => return None,
        };
        let mut made = Made::new();
        let product = made.limbs(long.len() + 1);
        let mut carry = 0;
        for (product, limb) in product.iter_mut().zip(long) {
            let wide = u128::from(limb.load().raw()) * u128::from(by) + u128::from(carry);
            (*product, carry) = (wide as u64, (wide >> 64) as u64);
        }
        product[long.len()] = carry;
        let negative = x.negative != y.negative;
        Some(self.integer_of_limbs(negative, product))
    }

    /// Allocate a Rational: a ratnum, whether or not `r` is an integer. Its
    /// parts are kept as they are given, so `r` is in lowest terms, as every
    /// `BigRational` is but one of `new_raw`'s.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_rational(&self, r: BigRational) -> TaggedValue {
        let (num, den) = r.into_raw();
        let num = self.bigint_to_tagged(num);
        let den = self.bigint_to_tagged(den);
        self.ratnum_of_words(num, den)
    }

    /// The ratnum of the exact integers `num` and `den`, in lowest terms.
    pub(super) fn ratnum_of_words(&self, num: TaggedValue, den: TaggedValue) -> TaggedValue {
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
        let headered = self.headered(tv).map(|(header, _)| header);
        let bignum =
            headered.filter(|header| matches!(header & HEADER_CODE, BIGNUM | NEGATIVE_BIGNUM));
        header_test(BIGNUM, headered.is_some(), bignum.is_some());
        bignum.map(|header| self.limbs_under(tv, header))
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

#[cfg(test)]
mod tests {
    use super::super::block_units::is_large;
    use super::*;
    use crate::heap::HeapObjectType;
    use patina_gc::GC_POISON;

    /// A magnitude of `limbs` limbs, whose top one is not 0: each limb a
    /// word's bits, `GC_POISON`'s, a reference's and 0 among them.
    fn magnitude(limbs: usize, words: &[u64]) -> BigUint {
        let digits = (0..limbs).flat_map(|i| {
            let word = if i + 1 == limbs {
                1
            } else {
                words[i % words.len()]
            };
            [word as u32, (word >> 32) as u32]
        });
        BigUint::new(digits.collect())
    }

    /// The limbs the tests make bignums of: each way [`Limbs::to_bigint`]
    /// copies, the inline bump's last size and the slow path's first, and
    /// the small-object space's last (8 KiB) and the large-object space's
    /// first. Under Miri, the fewest that take each path.
    #[cfg(not(miri))]
    const LIMBS: [usize; 15] = [
        0, 1, 2, 3, 4, 30, 31, 32, 33, 34, 500, 1_023, 1_024, 2_049, 9_000,
    ];
    #[cfg(miri)]
    const LIMBS: [usize; 6] = [0, 1, 2, 3, 33, 1_024];

    /// A bignum holds its number, of either sign and any length, a poison
    /// word's bits and a reference's among its limbs, and is charged §6's
    /// bytes; one over 8 KiB is in the large-object space.
    #[test]
    fn a_bignum_holds_its_number() {
        let heap = Heap::new();
        let pair = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        let words = [GC_POISON.raw(), pair.raw(), 0, u64::MAX];
        for limbs in LIMBS {
            for sign in [Sign::Plus, Sign::Minus] {
                let n = BigInt::from_biguint(sign, magnitude(limbs, &words));
                let before = heap.bytes_allocated();
                let big = heap.alloc_bigint(n.clone());
                let charged = heap.bytes_allocated() - before;
                assert_eq!(charged, bignum_bytes(limbs) as u64, "{limbs}");
                assert_eq!(heap.block_object_size(big), bignum_bytes(limbs));
                assert_eq!(heap.get_bigint(big).as_ref(), Some(&n), "{limbs}");
                assert_eq!(heap.get_object_type(big), HeapObjectType::BigInt);
                assert!(heap.is_bigint(big) && heap.is_integer(big) && !heap.is_rational(big));
                assert_eq!(is_large(&heap, big), bignum_bytes(limbs) > 8192, "{limbs}");
                let view = heap.limbs(big).expect("a bignum");
                assert_eq!(view.is_zero(), limbs == 0);
                assert_eq!(view.to_i64(), n.to_i64());
                // Miri answers `powi`, which this goes through, with
                // random last bits.
                if cfg!(not(miri)) {
                    assert_eq!(Some(view.to_f64()), n.to_f64());
                }
            }
        }
        assert_eq!(heap.get_bigint(pair), None);
        assert_eq!(heap.get_bigint(TaggedValue::fixnum(1)), None);
    }

    /// Whether a test of every two numbers leaves this pair out: four of
    /// five, in each row and each column, under Miri.
    fn skipped(i: usize, j: usize) -> bool {
        cfg!(miri) && !(i + 2 * j).is_multiple_of(5)
    }

    /// The order of two integers read in place is `num-bigint`'s, and so is
    /// their equality, a fixnum's with a bignum of the same number too.
    #[test]
    fn integers_compare_as_their_numbers() {
        let heap = Heap::new();
        let mut numbers: Vec<BigInt> = vec![0.into(), 1.into(), 7.into()];
        for bits in [60u32, 63, 64, 128, 200] {
            let power = BigInt::from(2).pow(bits);
            numbers.extend([&power - 1, power.clone(), power + 1]);
        }
        let negated: Vec<BigInt> = numbers.iter().map(|n| -n).collect();
        numbers.extend(negated);
        let mut words = Vec::new();
        for n in &numbers {
            words.push((n, heap.alloc_bigint(n.clone())));
            words.push((n, heap.bigint_to_tagged(n.clone())));
        }
        for (i, &(n, a)) in words.iter().enumerate() {
            for (j, &(m, b)) in words.iter().enumerate() {
                if skipped(i, j) {
                    continue;
                }
                assert_eq!(heap.compare_integers(a, b), Some(n.cmp(m)), "{n} {m}");
                assert_eq!(heap.values_eqv(a, b), n == m, "{n} {m}");
                assert_eq!(heap.values_equal(a, b), n == m, "{n} {m}");
                if n == m && a.is_fixnum() == b.is_fixnum() {
                    assert_eq!(heap.tagged_value_hash(a), heap.tagged_value_hash(b));
                }
            }
        }
        let real = heap.alloc_real(1.0);
        let one = TaggedValue::fixnum(1);
        assert_eq!(heap.compare_integers(real, one), None);
        assert_eq!(heap.compare_integers(one, real), None);
        assert!(!heap.values_eqv(one, real) && !heap.values_eqv(real, one));
    }

    /// A sum, a difference and a product by one limb, computed on the limbs
    /// in place, are `num-bigint`'s, a fixnum where one fits: carries and
    /// borrows through every limb, answers that lose limbs, each side of the
    /// longest that is made on the stack, and either operand a fixnum.
    #[test]
    fn integers_are_added_in_place() {
        let mut numbers: Vec<BigInt> = vec![0.into(), 1.into(), 7.into()];
        let limbs: &[u64] = if cfg!(miri) {
            &[1, 2, 33]
        } else {
            &[1, 2, 3, 31, 32, 33, 34, 200]
        };
        for &limbs in limbs {
            let power = BigInt::from(1) << (64 * limbs);
            let mixed = BigInt::from_biguint(
                Sign::Plus,
                magnitude(limbs as usize, &[u64::MAX, 0, GC_POISON.raw()]),
            );
            numbers.extend([&power - 1, &power + 1, power >> 1, mixed]);
        }
        numbers.extend([60, 63].map(|bits| BigInt::from(1) << bits));
        let negated: Vec<BigInt> = numbers.iter().map(|n| -n).collect();
        numbers.extend(negated);
        let heap = Heap::new();
        let words: Vec<_> = (numbers.iter())
            .map(|n| heap.bigint_to_tagged(n.clone()))
            .collect();
        let limbs_of = |n: &BigInt| n.iter_u64_digits().len();
        for (i, (n, &a)) in numbers.iter().zip(&words).enumerate() {
            let negated = heap.numeric_neg(a).expect("an integer");
            let absolute = heap.numeric_abs(a).expect("an integer");
            assert_eq!(heap.exact_integer(negated), Some(-n));
            assert_eq!(
                heap.exact_integer(absolute),
                Some(n.magnitude().clone().into())
            );
            for (j, (m, &b)) in numbers.iter().zip(&words).enumerate() {
                if skipped(i, j) {
                    continue;
                }
                let sum = heap.integer_sum(a, b, false).expect("two integers");
                let difference = heap.integer_sum(a, b, true).expect("two integers");
                let product = heap.integer_product_by_a_limb(a, b);
                let by_a_limb = limbs_of(n).min(limbs_of(m)) <= 1;
                assert_eq!(product.is_some(), by_a_limb, "{n} {m}");
                let answers = [
                    (Some(sum), n + m),
                    (Some(difference), n - m),
                    (product, n * m),
                ];
                for (answer, number) in answers {
                    let Some(answer) = answer else { continue };
                    assert_eq!(heap.exact_integer(answer).as_ref(), Some(&number));
                    let fits = number.to_i64().is_some_and(TaggedValue::fits_fixnum);
                    assert_eq!(answer.is_fixnum(), fits, "{n} {m}");
                    // No limb is 0 at the top.
                    let len = heap.limbs(answer).map(|view| view.limbs.len());
                    assert!(len.is_none_or(|len| len == limbs_of(&number)));
                }
            }
        }
        let real = heap.alloc_real(1.0);
        for (a, b) in [(real, words[0]), (words[0], real)] {
            assert_eq!(heap.integer_sum(a, b, false), None);
            assert_eq!(heap.integer_product_by_a_limb(a, b), None);
        }
    }

    /// A ratnum holds its parts, each a fixnum where one fits, and two are
    /// `eqv?` where both parts are.
    #[test]
    fn a_ratnum_holds_its_parts() {
        let heap = Heap::new();
        let big = BigInt::from(7).pow(100);
        let parts: [(BigInt, BigInt); 5] = [
            (1.into(), 3.into()),
            ((-22).into(), 7.into()),
            (big.clone(), 2.into()),
            (1.into(), big.clone()),
            (-&big, &big + 1),
        ];
        let made: Vec<_> = (parts.iter().chain(&parts))
            .map(|(num, den)| {
                let number = BigRational::new(num.clone(), den.clone());
                (heap.alloc_rational(number.clone()), number)
            })
            .collect();
        for (a, number) in &made {
            assert_eq!(heap.get_rational(*a).as_ref(), Some(number));
            assert_eq!(heap.get_object_type(*a), HeapObjectType::Rational);
            assert!(heap.is_rational(*a) && !heap.is_integer(*a) && heap.is_number(*a));
            let (num, den) = heap.ratnum_parts(*a).expect("a ratnum");
            for (part, of) in [(num, number.numer()), (den, number.denom())] {
                let fits = of.to_i64().is_some_and(TaggedValue::fits_fixnum);
                assert_eq!(part.is_fixnum(), fits, "{of}");
                assert_eq!(heap.exact_integer(part).as_ref(), Some(of));
            }
            for (b, other) in &made {
                assert_eq!(heap.values_eqv(*a, *b), number == other);
            }
        }
        assert_eq!(heap.get_rational(TaggedValue::fixnum(1)), None);
    }

    /// A bignum and a ratnum nothing holds are swept, its parts with it.
    #[test]
    fn a_dead_bignum_is_swept() {
        let mut heap = Heap::new();
        let kept = heap.alloc_bigint(BigInt::from(3).pow(90));
        let dead = heap.alloc_bigint(BigInt::from(3).pow(91));
        let ratnum = heap.alloc_rational(BigRational::new(1.into(), BigInt::from(3).pow(92)));
        let (_, part) = heap.ratnum_parts(ratnum).expect("a ratnum");
        crate::heap::trace_sentinels::collect_from(&mut heap, &[kept]);
        assert!(!heap.was_swept(kept));
        for freed in [dead, ratnum, part] {
            assert!(heap.was_swept(freed));
        }
        assert_eq!(heap.get_bigint(kept), Some(BigInt::from(3).pow(90)));
    }
}
