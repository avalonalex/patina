//! Flonums and complex numbers in the collector's blocks (`PRD/GC_PRD.md`
//! §6; GC stage 5c.10, #1055), and the one read of a heap number of any
//! kind, a bignum and a ratnum (`heap/block_bignums.rs`, 5d.4) among them.
//!
//! **A flonum** is 16 B, its header and its `f64`, raw: its bits may be any
//! word's, `GC_POISON`'s among them, so nothing but [`Heap::get_real`] reads
//! them, and no walk takes them for a reference. **A complex number** is
//! 32 B, its header and its real and imaginary parts, each a real number.
//! Nothing writes either after it is made. Both go to the apart lane
//! (5c.4): most of them are a computation's, dead before the next major.

use super::Heap;
use super::block_bignums::Limbs;
use super::block_objects::{
    BIGNUM, COMPLEX, FLONUM, HEADER_CODE, Lane, NEGATIVE_BIGNUM, RATNUM, kind_bytes,
};
use super::layouts::{Complex, Flonum};
use crate::census::{ANY_NUMBER, header_test};
use crate::tagged_value::TaggedValue;

pub(crate) const FLONUM_BYTES: usize = kind_bytes(&Flonum::LAYOUT);
pub(crate) const COMPLEX_BYTES: usize = kind_bytes(&Complex::LAYOUT);

// Each kind's first field is the word `Heap::headered` answers beside the
// header; the words `alloc_words` writes are the kind's, in order.
const _: () = {
    assert!(std::mem::offset_of!(Flonum, value) == 8 && FLONUM_BYTES == 16);
    assert!(std::mem::offset_of!(Complex, real) == 8 && COMPLEX_BYTES == 32);
    assert!(std::mem::offset_of!(Complex, imag) == 16);
};

/// A heap number, every number but a fixnum: what [`Heap::number`] reads.
#[derive(Clone, Copy)]
pub(super) enum HeapNumber<'h> {
    BigInt(Limbs<'h>),
    /// Its parts, exact integers in lowest terms.
    Rational {
        num: TaggedValue,
        den: TaggedValue,
    },
    Real(f64),
    Complex {
        real: TaggedValue,
        imag: TaggedValue,
    },
}

impl Heap {
    /// Allocate a Real (f64)
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    #[inline]
    pub fn alloc_real(&self, f: f64) -> TaggedValue {
        let real = self.alloc_words([FLONUM, f.to_bits()], Lane::Apart);
        #[cfg(feature = "gc-census")]
        self.census_alloc_flonum(real, f);
        real
    }

    /// Allocate a Complex number
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_complex(&self, real: TaggedValue, imag: TaggedValue) -> TaggedValue {
        let words = [
            COMPLEX,
            real.raw(),
            imag.raw(),
            super::block_objects::PADDING,
        ];
        let complex = self.alloc_words(words, Lane::Apart);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            complex,
            crate::census::imp::V_COMPLEX,
            COMPLEX_BYTES,
            COMPLEX_BYTES,
        );
        complex
    }

    /// The number `tv`, if it is one and no fixnum.
    #[inline]
    #[track_caller]
    pub(super) fn number(&self, tv: TaggedValue) -> Option<HeapNumber<'_>> {
        let headered = self.headered(tv);
        let number = self.number_of(tv, headered);
        header_test(ANY_NUMBER, headered.is_some(), number.is_some());
        number
    }

    /// The number `tv`, whose header and first word are `headered`.
    #[inline(always)]
    #[track_caller]
    fn number_of(
        &self,
        tv: TaggedValue,
        headered: Option<(u64, &patina_gc::HeapSlot)>,
    ) -> Option<HeapNumber<'_>> {
        let (header, first) = headered?;
        match header & HEADER_CODE {
            FLONUM => Some(HeapNumber::Real(f64::from_bits(first.load().raw()))),
            COMPLEX => Some(HeapNumber::Complex {
                real: Self::read_object_word(tv, first),
                imag: Self::read_object_word(tv, self.second_slot(tv)),
            }),
            BIGNUM | NEGATIVE_BIGNUM => Some(HeapNumber::BigInt(self.limbs_under(tv, header))),
            RATNUM => Some(HeapNumber::Rational {
                num: Self::read_object_word(tv, first),
                den: Self::read_object_word(tv, self.second_slot(tv)),
            }),
            _ => None,
        }
    }

    /// Check if value is a Real (f64)
    #[inline]
    pub fn is_real(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, FLONUM).is_some()
    }

    /// Check if value is a Complex number
    #[inline]
    pub fn is_complex(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, COMPLEX).is_some()
    }

    /// Get Real value (if value is a boxed f64)
    #[inline]
    pub fn get_real(&self, tv: TaggedValue) -> Option<f64> {
        // Raw, not a value, so the header alone is held to the poison.
        let (_, value) = self.headered_as(tv, FLONUM)?;
        Some(f64::from_bits(value.load().raw()))
    }

    /// Get Complex parts (if value is complex)
    #[inline]
    pub fn get_complex(&self, tv: TaggedValue) -> Option<(TaggedValue, TaggedValue)> {
        let (_, real) = self.headered_as(tv, COMPLEX)?;
        let imag = self.second_slot(tv);
        Some((
            Self::read_object_word(tv, real),
            Self::read_object_word(tv, imag),
        ))
    }

    /// `eqv?` and `equal?` of two numbers that are not one word: two of a
    /// kind by their values, a complex number's and a ratnum's part by part,
    /// and a fixnum and a bignum too, which a host may have made of it.
    /// `None` where either is no number of the blocks, but for those two.
    #[inline]
    pub(super) fn numbers_eqv(&self, a: TaggedValue, b: TaggedValue) -> Option<bool> {
        if a.is_fixnum() || b.is_fixnum() {
            return Some(self.fixnum_eqv_bignum(a, b));
        }
        let (a, b) = (self.number(a)?, self.number(b)?);
        Some(match (a, b) {
            (HeapNumber::Real(a), HeapNumber::Real(b)) => super::real_eqv(a, b),
            (HeapNumber::BigInt(a), HeapNumber::BigInt(b)) => a == b,
            (
                HeapNumber::Rational { num: an, den: ad },
                HeapNumber::Rational { num: bn, den: bd },
            ) => self.values_eqv(an, bn) && self.values_eqv(ad, bd),
            (
                HeapNumber::Complex { real: ar, imag: ai },
                HeapNumber::Complex { real: br, imag: bi },
            ) => self.values_eqv(ar, br) && self.values_eqv(ai, bi),
            _ => false,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::HeapObjectType;
    use patina_gc::GC_POISON;

    /// A flonum's bits come back whatever they are, a poison word's, a
    /// reference's and every kind of NaN's among them, and through each
    /// read of a number.
    #[test]
    fn a_flonum_holds_its_bits() {
        let heap = Heap::new();
        let pair = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        let bits = [
            0.0f64.to_bits(),
            (-0.0f64).to_bits(),
            1.5f64.to_bits(),
            f64::INFINITY.to_bits(),
            f64::NAN.to_bits(),
            0xFFF0_0000_0000_0001,
            u64::MAX,
            GC_POISON.raw(),
            pair.raw(),
        ];
        for bits in bits {
            let real = heap.alloc_real(f64::from_bits(bits));
            assert_eq!(heap.get_real(real).map(f64::to_bits), Some(bits));
            assert!(matches!(heap.number(real), Some(HeapNumber::Real(f)) if f.to_bits() == bits));
            assert_eq!(heap.get_object_type(real), HeapObjectType::Real);
            assert!(heap.is_real(real) && !heap.is_complex(real) && heap.is_number(real));
            assert_eq!(heap.get_complex(real), None);
        }
    }

    /// A complex number's parts, and what is no number of the blocks.
    #[test]
    fn a_complex_number_holds_its_parts() {
        let heap = Heap::new();
        let (real, imag) = (TaggedValue::fixnum(-3), heap.alloc_real(0.5));
        let complex = heap.alloc_complex(real, imag);
        assert_eq!(heap.get_complex(complex), Some((real, imag)));
        assert_eq!(heap.get_object_type(complex), HeapObjectType::Complex);
        assert!(heap.is_complex(complex) && !heap.is_real(complex) && heap.is_number(complex));
        assert_eq!(heap.get_real(complex), None);
        let big = heap.alloc_bigint(num_bigint::BigInt::from(1) << 80);
        assert!(heap.is_number(big) && heap.get_real(big).is_none());
        let others = [
            TaggedValue::fixnum(1),
            TaggedValue::NULL,
            heap.alloc_prompt_tag("t"),
            heap.alloc_bytevector(vec![1]),
            heap.alloc_pair(real, imag),
        ];
        for other in others {
            assert!(
                heap.number(other).is_none() && !heap.is_real(other) && !heap.is_complex(other)
            );
        }
    }

    /// `eqv?`, `equal?` and `equal?`'s hash of numbers of the blocks, by
    /// value and not by slot; a number is never another kind's.
    #[test]
    fn numbers_are_eqv_by_value() {
        let heap = Heap::new();
        let mut real = |f| heap.alloc_real(f);
        let [a, b, c, zero, minus, nan, nan_too] =
            [1.5, 1.5, 2.5, 0.0, -0.0, f64::NAN, f64::NAN].map(&mut real);
        let one = TaggedValue::fixnum(1);
        let (z, z_too) = (heap.alloc_complex(one, a), heap.alloc_complex(one, b));
        let other = heap.alloc_complex(one, c);
        let big = heap.alloc_bigint(num_bigint::BigInt::from(1) << 80);
        let name = heap.intern_symbol("x");
        let same = |x, y| {
            assert_eq!(heap.values_eqv(x, y), heap.values_equal(x, y));
            assert_eq!(heap.values_eqv(x, y), heap.values_eqv(y, x));
            heap.values_eqv(x, y)
        };
        for (x, y) in [(a, b), (z, z_too), (nan, nan_too)] {
            assert!(same(x, y) && !heap.values_eq(x, y));
            assert_eq!(heap.tagged_value_hash(x), heap.tagged_value_hash(y));
        }
        for (x, y) in [
            (a, c),
            (zero, minus),
            (z, other),
            (z, a),
            (a, one),
            (a, big),
            (a, name),
        ] {
            assert!(!same(x, y));
        }
    }
}
