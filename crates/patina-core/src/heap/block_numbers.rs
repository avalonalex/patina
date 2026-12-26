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

/// Whether [`Heap::alloc_real`] answers a flonum with no box where it can
/// ([`TaggedValue::immediate_flonum`]), as it does since 5f.5 (#1058). Off,
/// every flonum is a box of its own, as before. Every reader takes both, so
/// this turns the form alone, and goes once K6 is decided (5f.6).
const IMMEDIATE_FLONUMS: bool = false;

/// The flonums out of the immediates' band that a program makes again and
/// again: each has one box a heap, immortal, so that making it allocates
/// nothing ([`Heap::shared_flonum`]).
pub(super) const SHARED_FLONUMS: [f64; 5] = [0.0, -0.0, f64::INFINITY, f64::NEG_INFINITY, f64::NAN];

/// The place in [`SHARED_FLONUMS`] of the flonum whose bits are `f`'s: of the
/// NaNs, that of [`f64::NAN`] alone.
#[inline]
pub(crate) fn shared_flonum_place(f: f64) -> Option<usize> {
    SHARED_FLONUMS
        .iter()
        .position(|shared| shared.to_bits() == f.to_bits())
}

/// A number but a fixnum: what [`Heap::number`] reads.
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
    /// The flonum `f`: today a box of its own, always ([`IMMEDIATE_FLONUMS`]).
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    #[inline]
    pub fn alloc_real(&self, f: f64) -> TaggedValue {
        #[cfg(feature = "gc-census")]
        self.census_flonum(f);
        if IMMEDIATE_FLONUMS {
            self.unboxed_real(f)
        } else {
            self.box_real(f)
        }
    }

    /// The flonum `f` as [`Heap::alloc_real`] answers it with
    /// [`IMMEDIATE_FLONUMS`] on: the word itself, the heap's one box of it,
    /// or a box of its own.
    #[inline]
    fn unboxed_real(&self, f: f64) -> TaggedValue {
        match TaggedValue::immediate_flonum(f) {
            Some(real) => real,
            None => self.out_of_band_real(f),
        }
    }

    /// [`Heap::unboxed_real`], for a test of another crate while the switch
    /// is off.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn unboxed_real_for_test(&self, f: f64) -> TaggedValue {
        self.unboxed_real(f)
    }

    /// The flonum `f`, which is no immediate.
    #[inline(never)]
    fn out_of_band_real(&self, f: f64) -> TaggedValue {
        match shared_flonum_place(f) {
            Some(place) => self.shared_flonum(place),
            None => self.box_real(f),
        }
    }

    /// The heap's one box of [`SHARED_FLONUMS`]'s flonum at `place`, made on
    /// first use, as a core form's marker is.
    fn shared_flonum(&self, place: usize) -> TaggedValue {
        let shared = &self.shared_flonums[place];
        if let Some(real) = shared.get() {
            return real;
        }
        let bits = SHARED_FLONUMS[place].to_bits();
        let real = self.alloc_immortal_words([FLONUM, bits]);
        #[cfg(feature = "gc-census")]
        self.census_alloc_real(real);
        shared.set(Some(real));
        real
    }

    /// A box of its own for the flonum `f`.
    #[inline]
    fn box_real(&self, f: f64) -> TaggedValue {
        let real = self.alloc_words([FLONUM, f.to_bits()], Lane::Apart);
        #[cfg(feature = "gc-census")]
        self.census_alloc_real(real);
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
        if let Some(f) = tv.as_immediate_flonum() {
            return Some(HeapNumber::Real(f));
        }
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
        tv.is_immediate_flonum() || self.headered_as(tv, FLONUM).is_some()
    }

    /// Check if value is a Complex number
    #[inline]
    pub fn is_complex(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, COMPLEX).is_some()
    }

    /// The flonum `tv` is, with a box or without.
    #[inline]
    pub fn get_real(&self, tv: TaggedValue) -> Option<f64> {
        if let Some(f) = tv.as_immediate_flonum() {
            return Some(f);
        }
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
            if real.is_object() {
                assert_eq!(heap.get_object_type(real), HeapObjectType::Real);
            }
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
        // `eq?` too where a flonum has no box, or a box of all its like.
        for (x, y, eq) in [(a, b, true), (z, z_too, false), (nan, nan_too, true)] {
            assert!(same(x, y));
            assert_eq!(heap.values_eq(x, y), eq);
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

    /// The band's edges, 2⁻²⁵⁵ and 2²⁵⁷, by their bits: `powi` may be an ulp
    /// off, and is under Miri.
    const LOW: f64 = f64::from_bits((1023 - 255) << 52);
    const HIGH: f64 = f64::from_bits((1023 + 257) << 52);

    /// Flonums of every class: in the immediates' band and at its edges, out
    /// of it at either end, the shared ones, and a NaN that is not.
    fn every_class() -> [f64; 18] {
        [
            1.5,
            -1.5,
            2.0,
            3.0,
            0.1,
            LOW,
            HIGH.next_down(),
            LOW.next_down(),
            -HIGH,
            1e300,
            f64::from_bits(1),
            0.0,
            -0.0,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            f64::from_bits(0xFFF8_0000_0000_0001),
            1e20,
        ]
    }

    /// A flonum with no box and its twin in one answer alike to every read of
    /// a number, to `eqv?`, `equal?` and its hash, and in print.
    #[test]
    fn a_flonum_reads_alike_with_a_box_and_without() {
        let heap = Heap::new();
        for f in every_class() {
            let (boxed, real) = (heap.box_real(f), heap.unboxed_real(f));
            let band = TaggedValue::immediate_flonum(f);
            assert_eq!(real.is_immediate_flonum(), band.is_some(), "{f:e}");
            assert!(boxed.is_object());
            for tv in [boxed, real] {
                assert_eq!(heap.get_real(tv).map(f64::to_bits), Some(f.to_bits()));
                assert!(
                    matches!(heap.number(tv), Some(HeapNumber::Real(g)) if g.to_bits() == f.to_bits())
                );
                assert!(heap.is_real(tv) && heap.is_number(tv) && !heap.is_complex(tv));
                assert!(!heap.is_exact_number(tv) && !heap.is_integer(tv));
                assert_eq!(heap.type_name(tv), "real");
                assert_eq!(heap.numeric_is_finite(tv), Some(f.is_finite()));
            }
            for (a, b) in [(boxed, real), (real, boxed), (real, heap.unboxed_real(f))] {
                assert!(heap.values_eqv(a, b) && heap.values_equal(a, b), "{f:e}");
                assert_eq!(heap.tagged_value_hash(a), heap.tagged_value_hash(b));
            }
            assert_eq!(
                crate::debug_format::format_tagged(real, &heap),
                crate::debug_format::format_tagged(boxed, &heap)
            );
        }
    }

    /// Every operation answers the same, or refuses alike, whichever form
    /// each operand has.
    #[test]
    fn arithmetic_takes_either_form() {
        type Op = fn(&Heap, TaggedValue, TaggedValue) -> Option<TaggedValue>;
        const OPS: [Op; 13] = [
            |h, a, b| h.flonum_add(a, b),
            |h, a, b| h.flonum_sub(a, b),
            |h, a, b| h.flonum_mul(a, b),
            |h, a, b| h.flonum_lt(a, b).map(TaggedValue::boolean),
            |h, a, b| h.flonum_eq(a, b).map(TaggedValue::boolean),
            |h, a, b| h.numeric_add(a, b).ok(),
            |h, a, b| h.numeric_sub(a, b).ok(),
            |h, a, b| h.numeric_mul(a, b).ok(),
            |h, a, b| h.numeric_div(a, b).ok(),
            |h, a, b| h.numeric_lt(a, b).ok().map(TaggedValue::boolean),
            |h, a, b| h.numeric_eq_cmp(a, b).ok().map(TaggedValue::boolean),
            |h, a, _| h.to_exact(a).ok(),
            |h, a, _| h.is_number(a).then(|| h.to_inexact(a)),
        ];
        let heap = Heap::new();
        let shown = |answer: Option<TaggedValue>| {
            answer.map(|tv| match heap.get_real(tv) {
                // Which NaN an operation makes is the processor's (#634), and
                // Miri's pick each time.
                Some(f) if f.is_nan() => "a NaN".to_owned(),
                Some(f) => format!("flonum {:#x}", f.to_bits()),
                None => crate::debug_format::format_tagged(tv, &heap),
            })
        };
        let exact = [
            TaggedValue::fixnum(0),
            TaggedValue::fixnum(-3),
            // `num-bigint` makes a double of one by `powi`, which Miri puts an
            // ulp off, another way each time.
            if cfg!(miri) {
                TaggedValue::fixnum(7)
            } else {
                heap.alloc_bigint(num_bigint::BigInt::from(1) << 80)
            },
            TaggedValue::TRUE,
        ]
        .map(|tv| [tv, tv]);
        let forms = every_class().map(|f| [heap.box_real(f), heap.unboxed_real(f)]);
        // Every fourth under Miri, one of each kind: all of them took it 200 s.
        let every = if cfg!(miri) { 4 } else { 1 };
        let operands: Vec<_> = forms.into_iter().chain(exact).step_by(every).collect();
        for (i, op) in OPS.iter().enumerate() {
            for a in &operands {
                for b in &operands {
                    let boxed = shown(op(&heap, a[0], b[0]));
                    for (x, y) in [(a[1], b[1]), (a[0], b[1]), (a[1], b[0])] {
                        assert_eq!(shown(op(&heap, x, y)), boxed, "operation {i}: {x:?} {y:?}");
                    }
                }
            }
        }
    }

    /// The five flonums a heap has one box of: making one again answers the
    /// same object and allocates nothing, a major later too, though nothing
    /// holds it. Another NaN, and a flonum out of the band, is a box of its
    /// own each time.
    #[test]
    fn the_shared_flonums_have_one_box_each() {
        let mut heap = Heap::new();
        let shared = SHARED_FLONUMS.map(|f| heap.unboxed_real(f));
        let objects = heap.bytes_allocated();
        crate::heap::gc::MajorGc::new().collect(&mut heap, &[]);
        for (f, first) in SHARED_FLONUMS.into_iter().zip(shared) {
            let again = heap.unboxed_real(f);
            assert!(heap.values_eq(first, again) && again.is_object(), "{f:e}");
            assert!(heap.is_immortal(again));
            assert_eq!(heap.get_real(again).map(f64::to_bits), Some(f.to_bits()));
        }
        assert_eq!(heap.bytes_allocated(), objects);
        assert!(!heap.values_eq(shared[0], shared[1]), "the zeros are two");
        for f in [1e300, f64::from_bits(1), -f64::NAN] {
            let (a, b) = (heap.unboxed_real(f), heap.unboxed_real(f));
            assert!(!heap.values_eq(a, b) && !heap.is_immortal(a), "{f:e}");
        }
    }

    /// With the switch on, a flonum of the band has no box and a shared one
    /// has its one, so that two of either are `eq?`, and any other has a box
    /// of its own; with it off, every flonum has.
    #[test]
    fn alloc_real_answers_as_its_switch_says() {
        let heap = Heap::new();
        for f in every_class() {
            let (a, b) = (heap.alloc_real(f), heap.alloc_real(f));
            let one =
                TaggedValue::immediate_flonum(f).is_some() || shared_flonum_place(f).is_some();
            assert_eq!(heap.values_eq(a, b), IMMEDIATE_FLONUMS && one, "{f:e}");
            assert_eq!(
                a.is_immediate_flonum(),
                IMMEDIATE_FLONUMS && TaggedValue::immediate_flonum(f).is_some()
            );
        }
    }
}
