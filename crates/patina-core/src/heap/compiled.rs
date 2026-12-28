//! What machine code that the VM makes (#1441) knows of the heap: the words it
//! tests, and where in an object it reads and writes. It goes by these where
//! Rust goes by an accessor, so whatever changes one of them is to change what
//! `patina-vm`'s `jit::translate` does with it.
//!
//! An offset is in bytes from the object's address, which is its word less the
//! tag, and in a check build less the stamp too.

use super::Heap;
use super::layouts::{BindingRecord, Closure, Code, GlobalCell, MutableCell};
use crate::tagged_value::TaggedValue;
use std::mem::offset_of;

/// The bits that say what an object is.
pub const TAG: u64 = 0b1111;
pub const PAIR: u64 = TaggedValue::TAG_PAIR;
pub const CLOSURE: u64 = TaggedValue::TAG_CLOSURE;
pub const VECTOR: u64 = TaggedValue::TAG_VECTOR;
pub const SYMBOL: u64 = TaggedValue::TAG_SYMBOL;
/// A binding's record and cell have it, and every kind that has no tag.
pub const HEADERED: u64 = TaggedValue::TAG_HEADERED;

/// A fixnum has none of these bits, and is its number shifted past them.
pub const FIXNUM_TAG: u64 = 0b111;
pub const FIXNUM_SHIFT: u32 = 3;

/// A flonum with no box has the second of these two bits alone. Its word is
/// its bits less [`FLONUM_BIAS`], turned left by [`FLONUM_TURN`].
pub const FLONUM_TAG: u64 = 0b110;
pub const FLONUM: u64 = 0b010;
pub const FLONUM_BIAS: u64 = TaggedValue::FLONUM_BIAS;
pub const FLONUM_TURN: u32 = 4;

/// What a cell holds that names no binding.
pub const UNBOUND: u64 = TaggedValue::UNBOUND.raw();

/// The bits of an object's word that are its address and tag. A check build
/// has a stamp in the others ([`Heap::stamps`]).
pub const ADDRESS_AND_TAG: u64 = (1 << STAMP_SHIFT) - 1;
pub const STAMP_SHIFT: u32 = patina_gc::STAMP_SHIFT;

pub const CAR: usize = 0;
pub const CDR: usize = 8;
pub const PAIR_BYTES: usize = super::PAIR_SLOT_BYTES;

/// A vector's first word, less its low [`VECTOR_LENGTH_SHIFT`] bits, is its
/// length.
pub const VECTOR_HEADER: usize = 0;
pub const VECTOR_LENGTH_SHIFT: u32 = 16;
pub const VECTOR_ELEMENTS: usize = super::block_vectors::ELEMENTS;

/// A closure's code, and where a code's body is, as an address.
pub const CLOSURE_CODE: usize = offset_of!(Closure, code);
pub const CODE_BODY: usize = offset_of!(Code, body);

/// The first word of a variable's cell, which no other kind's is, and where the
/// cell has the variable's value.
pub const VARIABLE: u64 = super::block_objects::MUTABLE_CELL;
pub const VARIABLE_VALUE: usize = offset_of!(MutableCell, value);

pub const RECORD_CELL: usize = offset_of!(BindingRecord, cell);
pub const CELL_VALUE: usize = offset_of!(GlobalCell, value);

impl Heap {
    /// The words of `0.0` and `-0.0`, which every flonum zero of this heap is:
    /// boxes that are there for as long as it is.
    pub fn flonum_zeros(&self) -> [TaggedValue; 2] {
        [0.0, -0.0].map(|zero| self.alloc_real(zero))
    }

    /// Where a check build keeps the stamps of the objects in blocks; `None`
    /// in a plain build, which has none.
    pub fn stamps(&self) -> Option<patina_gc::StampTable> {
        self.regions().stamp_table()
    }
}
