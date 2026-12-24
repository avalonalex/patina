//! What the kinds of an array of units share, the string
//! (`heap/block_strings.rs`) and the bytevector
//! (`heap/block_bytevectors.rs`), in the collector's blocks since GC stage
//! 5d.3 (#1056; `PRD/GC_PRD.md` §6): a header, which counts the units, then
//! the units, four bytes each or one, in the heap's small-object space, or,
//! over its 8 KiB, in a run of the large-object space's pages.
//! A bignum (`heap/block_bignums.rs`, 5d.4) is allocated here too, its units
//! its limbs, and read by views of its own.
//!
//! **Pointer-free.** The collector sizes such an object by its header and
//! reads no unit, and a store into one owes no barrier and has no slot of
//! the funnel.
//!
//! **What an accessor checks.** Every build refuses a word of another kind
//! (#1196; a bytevector's answers `None`), and one whose address is
//! not in the reservation's data, at the trust boundary (§11.3), and an
//! index past the length, and reaches each unit through a slot that is
//! range-checked too. A check build also refuses a stale stamp, #621's block
//! side, and a header that is `GC_POISON`, as a vector's do.
//!
//! **No accessor lends a slice of units.** A reader takes one unit, an owned
//! copy, or a view that reads each unit as it is asked for: a `&[char]` or a
//! `&[u8]` into an object's words would be undefined behaviour beside a
//! store through the object's slots, which stage 5e's `&Cx` allows (#1057).
//!
//! **Allocation.** Every constructor takes its bytes from the spaces for the
//! heap's carrier ([`Heap::take_units`]) and writes every byte once, as an
//! initializing store: the header, the units, and 0 in what is left of the
//! last granule. The units come from a slice, a fill or a function, or
//! straight from other objects' slots. It charges the account the object's
//! bytes, a large one's pages' slack apart.

use super::block_objects::Lane;
use super::block_pairs::collector_out;
use super::{GC_CHECK, Heap, add};
use patina_gc::layout::KindLayout;
use patina_gc::{Address, GC_POISON, Unit, UnitSlot};
use std::ops::Range;

/// The offset of the first unit.
const UNITS: usize = 8;

/// The bytes an object of `len` units of the kind `layout` takes: §6's
/// `8 + n` units, rounded up to a granule.
///
/// # Panics
///
/// For more units than an address space holds.
#[inline(always)]
pub(super) const fn unit_array_bytes(layout: &KindLayout, len: usize) -> usize {
    match layout.size_for(len) {
        Some(bytes) => bytes,
        None => panic!("more characters or bytes than a header counts"),
    }
}

/// The header of an object of `len` units of the kind `layout`.
#[inline(always)]
pub(super) const fn unit_array_header(layout: &KindLayout, len: usize) -> u64 {
    match layout.header_word(len as u64) {
        Some(header) => header.raw(),
        None => panic!("more characters or bytes than a header counts"),
    }
}

/// The units of an object: how many, and the first one's address.
pub(super) type Extent = (usize, Address);

/// The panic of an accessor whose object's header is `GC_POISON`.
#[cold]
#[inline(never)]
#[track_caller]
pub(super) fn read_poison(what: &str) -> ! {
    panic!(
        "a {what} holds GC_POISON: a stale reference read granules the poisoning sweep freed \
         (5b.1)"
    )
}

/// The panic of an index past the end of a `what`.
#[cold]
#[inline(never)]
#[track_caller]
pub(super) fn past_the_end(what: &str, index: usize, len: usize) -> ! {
    panic!("index out of bounds: the {what}'s length is {len} but the index is {index}")
}

/// Whether two runs hold the same units: a run of 16 at a time, with no exit
/// inside it, so that the compiler reads them in vector registers.
#[inline]
pub(super) fn units_equal<U: Unit>(a: &[UnitSlot<U>], b: &[UnitSlot<U>]) -> bool {
    const STEP: usize = 16;
    if a.len() != b.len() {
        return false;
    }
    let (a, b) = (a.chunks_exact(STEP), b.chunks_exact(STEP));
    let mut rest = a.remainder().iter().zip(b.remainder());
    let all = |a: &[UnitSlot<U>], b: &[UnitSlot<U>]| {
        (a.iter().zip(b)).fold(true, |same, (a, b)| same & (a.get() == b.get()))
    };
    a.zip(b).all(|(a, b)| all(a, b)) && rest.all(|(a, b)| a.get() == b.get())
}

/// Copy the units of `from` into `to`, of as many: right where the two
/// overlap, as two ranges of one object do.
#[inline]
pub(super) fn copy_units<U: Unit>(to: &[UnitSlot<U>], from: &[UnitSlot<U>]) {
    let forward = to.as_ptr() <= from.as_ptr();
    let units = to.iter().zip(from);
    if forward {
        units.for_each(|(to, from)| to.set(from.get()));
    } else {
        units.rev().for_each(|(to, from)| to.set(from.get()));
    }
}

/// Write the units of `run` as the units from `at` of the object being made
/// whose units are at `units`.
///
/// # Safety
///
/// `units` is [`Heap::take_units`]'s answer, its object not named yet, and
/// of `at + run.len()` units at least.
#[inline]
pub(super) unsafe fn write_run<U: Unit>(units: *mut U, at: usize, run: &[UnitSlot<U>]) {
    for (i, unit) in run.iter().enumerate() {
        // SAFETY: unit `at + i` of the object being made (this function's
        // contract), an initializing store as `take_units`'.
        unsafe { units.add(at + i).write(unit.get()) };
    }
}

/// The address of the object whose units are at `units`, `take_units`'
/// answer.
#[inline(always)]
pub(super) fn start_of<U>(units: *mut U) -> std::ptr::NonNull<u8> {
    let start = units.cast::<u8>().wrapping_sub(UNITS);
    std::ptr::NonNull::new(start).expect("an object is at no address 0")
}

impl Heap {
    /// Take the space of an object of `len` units of the kind `layout`,
    /// charge it, and write its header and what the units leave of its last
    /// granule: the address of its units, which the caller writes before it
    /// makes the object's word. Where the caller unwinds first, no word
    /// names it, and the next collection frees it.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    #[inline(always)]
    pub(super) fn take_units<U: Copy>(
        &mut self,
        layout: &KindLayout,
        len: usize,
        lane: Lane,
    ) -> *mut U {
        let bytes = unit_array_bytes(layout, len);
        self.note_sized_alloc(bytes);
        add(&self.block_bytes_since_gc, bytes);
        let Some(region) = self.region.as_ref() else {
            collector_out()
        };
        // SAFETY: the heap's carrier, bound to this collector when the heap
        // was made (`Carrier::new_bound`), and never unbound.
        let start = unsafe {
            match lane {
                Lane::Pairs => region.alloc_bound(&self.mutator, bytes),
                Lane::Apart => region.alloc_apart_bound(&self.mutator, bytes),
            }
        };
        // SAFETY: initializing stores into the `bytes` bytes the allocator
        // just took for this heap's carrier: 16-aligned, of the data,
        // reached through the reservation's provenance, and named by no word
        // until the caller makes one (the raw access `HeapSlot::at`'s
        // contract allows for an object's words written as it is made).
        // `bytes` is the layout's size for `len` units, a multiple of a
        // granule, so the header and the units are inside it, and what is
        // past the units is inside the last granule, whose two words are
        // zeroed before the header, which may be one of them, is written.
        unsafe {
            start.add(bytes - 16).cast::<[u64; 2]>().write([0; 2]);
            start.cast::<u64>().write(unit_array_header(layout, len));
            start.add(UNITS).cast::<U>().as_ptr()
        }
    }

    /// The units of `range` of the `what` whose units `extent` says. Panics
    /// past the end.
    #[inline]
    #[track_caller]
    pub(super) fn units_in<U: Unit>(
        &self,
        what: &str,
        (len, first): Extent,
        range: Range<usize>,
    ) -> &[UnitSlot<U>] {
        if range.start > range.end || range.end > len {
            past_the_end(what, range.end, len);
        }
        let at = Address::new(first.get() + size_of::<U>() * range.start);
        self.regions().units(at, range.len())
    }

    /// Unit `index` of those `extent` says, or `None` past the end.
    #[inline(always)]
    #[track_caller]
    pub(super) fn unit_in<U: Unit>(
        &self,
        (len, first): Extent,
        index: usize,
    ) -> Option<&UnitSlot<U>> {
        if index >= len {
            return None;
        }
        let at = Address::new(first.get() + size_of::<U>() * index);
        Some(self.regions().unit(at))
    }

    /// The extent of the object at `at`, a granule, whose header is
    /// `header`, already read.
    #[inline(always)]
    pub(super) fn extent(at: Address, header: u64) -> Extent {
        ((header >> 16) as usize, Address::new(at.get() + UNITS))
    }
}

/// The refusal of a header that is `GC_POISON`, in a check build.
#[inline(always)]
#[track_caller]
pub(super) fn check_header(what: &str, header: patina_gc::Word) {
    if GC_CHECK && header == GC_POISON {
        read_poison(what);
    }
}

/// The bytes of units the tests of both kinds make objects of: the granule's
/// rounding, the inline bump's last and the slow path's first (256 B, 257),
/// the small-object space's last (8 KiB) and the large-object space's
/// first, more than one page of it, and more than a block. A string of a
/// length between takes the units that fit. Under Miri, which runs the
/// tests' loops some thousand times slower, the fewest that take each path.
#[cfg(all(test, not(miri)))]
pub(super) const LENGTHS_OF_BYTES: [usize; 18] = [
    0, 1, 4, 8, 9, 12, 13, 240, 248, 249, 256, 4_000, 8_180, 8_184, 8_185, 8_192, 16_400, 70_000,
];
#[cfg(all(test, miri))]
pub(super) const LENGTHS_OF_BYTES: [usize; 5] = [0, 1, 12, 249, 8_192];

/// Whether `object` is in the large-object space.
#[cfg(test)]
pub(super) fn is_large(heap: &Heap, object: crate::TaggedValue) -> bool {
    let regions = heap.regions();
    let block = regions.block_of(Address::of_word(object.to_word()));
    let block = block.expect("of the data");
    regions.entry(block).space() == patina_gc::space::blocks::space_id::LOS
}

/// What `access` is refused with.
#[cfg(test)]
pub(super) fn refusal(access: impl FnOnce()) -> String {
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(access));
    let refused = refused.expect_err("the access is refused");
    let message = refused.downcast_ref::<String>().cloned();
    message
        .or(refused.downcast_ref::<&str>().map(|s| s.to_string()))
        .expect("a message")
}
