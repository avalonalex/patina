//! Flonums and complex numbers in the collector's blocks (`PRD/GC_PRD.md`
//! §6; GC stage 5c.10, #1055), and the one read of a heap number of any
//! kind, in the blocks or, as bignums and ratnums are until 5d (#1056), in
//! the object arena.
//!
//! **A flonum** is 16 B, its header and its `f64`, raw: its bits may be any
//! word's, `GC_POISON`'s among them, so nothing but [`Heap::get_real`] reads
//! them, and no walk takes them for a reference. **A complex number** is
//! 32 B, its header and its real and imaginary parts, each a real number.
//! Nothing writes either after it is made. Both go to the apart lane
//! (5c.4): most of them are a computation's, dead before the next major.

use super::block_objects::{COMPLEX, FLONUM, HEADER_CODE, Lane, kind_bytes};
use super::layouts::{Complex, Flonum};
use super::{Heap, HeapObjectData};
use crate::tagged_value::TaggedValue;
use num_bigint::BigInt;
use num_rational::BigRational;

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
    BigInt(&'h BigInt),
    Rational(&'h BigRational),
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
    pub fn alloc_real(&mut self, f: f64) -> TaggedValue {
        let real = self.alloc_words([FLONUM, f.to_bits()], Lane::Apart);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(real, crate::census::imp::V_REAL, FLONUM_BYTES, FLONUM_BYTES);
        real
    }

    /// Allocate a Complex number
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_complex(&mut self, real: TaggedValue, imag: TaggedValue) -> TaggedValue {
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
        if !tv.is_arena_object() {
            return self.block_number(tv);
        }
        match self.get_object(tv) {
            HeapObjectData::BigInt(n) => Some(HeapNumber::BigInt(n)),
            HeapObjectData::Rational(r) => Some(HeapNumber::Rational(r)),
            _ => None,
        }
    }

    /// The flonum or complex number `tv`, if it is one.
    #[inline]
    #[track_caller]
    pub(super) fn block_number(&self, tv: TaggedValue) -> Option<HeapNumber<'_>> {
        let (header, first) = self.headered(tv)?;
        match header & HEADER_CODE {
            FLONUM => Some(HeapNumber::Real(f64::from_bits(first.load().raw()))),
            COMPLEX => Some(HeapNumber::Complex {
                real: Self::read_object_word(tv, first),
                imag: Self::read_object_word(tv, self.second_slot(tv)),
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

    /// `eqv?` and `equal?` of two objects of the blocks that are not one:
    /// two flonums by their values, two complex numbers part by part, and
    /// `None` where either is neither.
    #[inline]
    pub(super) fn block_numbers_eqv(&self, a: TaggedValue, b: TaggedValue) -> Option<bool> {
        let (a, b) = (self.block_number(a)?, self.block_number(b)?);
        Some(match (a, b) {
            (HeapNumber::Real(a), HeapNumber::Real(b)) => super::real_eqv(a, b),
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
        let mut heap = Heap::new();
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
        let mut heap = Heap::new();
        let (real, imag) = (TaggedValue::fixnum(-3), heap.alloc_real(0.5));
        let complex = heap.alloc_complex(real, imag);
        assert_eq!(heap.get_complex(complex), Some((real, imag)));
        assert_eq!(heap.get_object_type(complex), HeapObjectType::Complex);
        assert!(heap.is_complex(complex) && !heap.is_real(complex) && heap.is_number(complex));
        assert_eq!(heap.get_real(complex), None);
        let big = heap.alloc_bigint(BigInt::from(1) << 80);
        assert!(heap.is_number(big) && heap.block_number(big).is_none());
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
        let mut heap = Heap::new();
        let mut real = |f| heap.alloc_real(f);
        let [a, b, c, zero, minus, nan, nan_too] =
            [1.5, 1.5, 2.5, 0.0, -0.0, f64::NAN, f64::NAN].map(&mut real);
        let one = TaggedValue::fixnum(1);
        let (z, z_too) = (heap.alloc_complex(one, a), heap.alloc_complex(one, b));
        let other = heap.alloc_complex(one, c);
        let big = heap.alloc_bigint(BigInt::from(1) << 80);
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
