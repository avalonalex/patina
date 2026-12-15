//! One word of the heap as a cell.

use crate::word::{Address, Word};
use std::ptr::NonNull;

#[cfg(not(feature = "threaded"))]
use std::cell::Cell;
#[cfg(feature = "threaded")]
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(feature = "threaded")]
const _: () = {
    assert!(size_of::<AtomicU64>() == size_of::<u64>());
    assert!(align_of::<AtomicU64>() == align_of::<u64>());
};
#[cfg(not(target_pointer_width = "64"))]
compile_error!("patina-gc's words and addresses are 64-bit");

/// One word of the heap, shared: the slot a root provider reports, a payload
/// word the marker reads, the place the funnel stores into
/// (`PRD/GC_PRD.md` §14). A `Cell<u64>` in the plain build; in the threaded
/// build's bodies (`threaded`, §18.1) an `AtomicU64` read and written relaxed,
/// since ordering between mutators is the barrier's and the safe point's,
/// not the slot's.
///
/// `repr(transparent)` over the word, so that a slice of words is a slice of
/// slots ([`Self::from_mut_slice`]) and a slot is at a word's address
/// ([`Self::at`]).
#[repr(transparent)]
pub struct HeapSlot {
    #[cfg(not(feature = "threaded"))]
    word: Cell<u64>,
    #[cfg(feature = "threaded")]
    word: AtomicU64,
}

impl HeapSlot {
    /// A slot of its own, holding `word`: root storage the embedder keeps
    /// and reports by reference, as core's `ValueSlot` and the VM's
    /// register stack do from 5a.12a (#1053), in place of a cell cast to a
    /// slot ([`Self::from_cell`]).
    #[inline(always)]
    pub const fn new(word: Word) -> Self {
        Self {
            #[cfg(not(feature = "threaded"))]
            word: Cell::new(word.raw()),
            #[cfg(feature = "threaded")]
            word: AtomicU64::new(word.raw()),
        }
    }

    /// The word this slot holds.
    #[inline(always)]
    pub fn load(&self) -> Word {
        #[cfg(not(feature = "threaded"))]
        let bits = self.word.get();
        #[cfg(feature = "threaded")]
        let bits = self.word.load(Ordering::Relaxed);
        Word::from_raw(bits)
    }

    /// Hold `word` in this slot.
    #[inline(always)]
    pub fn store(&self, word: Word) {
        #[cfg(not(feature = "threaded"))]
        self.word.set(word.raw());
        #[cfg(feature = "threaded")]
        self.word.store(word.raw(), Ordering::Relaxed);
    }

    /// The word `word` as a slot, for as long as it is borrowed.
    #[inline(always)]
    pub fn from_mut(word: &mut Word) -> &HeapSlot {
        &Self::from_mut_slice(std::slice::from_mut(word))[0]
    }

    /// The words `words` as slots, for as long as they are borrowed: the
    /// shape of `Cell::from_mut(..).as_slice_of_cells()`, which the plain
    /// build is.
    #[inline(always)]
    pub fn from_mut_slice(words: &mut [Word]) -> &[HeapSlot] {
        #[cfg(not(feature = "threaded"))]
        {
            // `Word` is `repr(transparent)` over `u64`.
            let len = words.len();
            let bits = words.as_mut_ptr().cast::<u64>();
            // SAFETY: `Word` is `repr(transparent)` over `u64`, so `words`
            // is `len` initialised `u64`s, and the exclusive borrow is
            // handed on whole for the same lifetime.
            let bits: &mut [u64] = unsafe { std::slice::from_raw_parts_mut(bits, len) };
            let cells = Cell::from_mut(bits).as_slice_of_cells();
            // SAFETY: `HeapSlot` is `repr(transparent)` over `Cell<u64>`, so
            // a slice of cells is a slice of slots of the same length and
            // lifetime.
            unsafe { &*(std::ptr::from_ref(cells) as *const [HeapSlot]) }
        }
        #[cfg(feature = "threaded")]
        {
            // `AtomicU64::from_mut_slice` is unstable on 1.97.1.
            let len = words.len();
            let slots = words.as_mut_ptr().cast::<HeapSlot>();
            // SAFETY: `HeapSlot` is `repr(transparent)` over `AtomicU64`,
            // which has `u64`'s size and alignment (asserted above), and
            // `Word` is `repr(transparent)` over `u64`; the exclusive borrow
            // of `len` initialised words becomes a shared borrow of `len`
            // atomics for the same lifetime, which nothing else can reach.
            unsafe { std::slice::from_raw_parts(slots, len) }
        }
    }

    /// The plain build's slot over a cell its owner keeps (D3 (a), #1053):
    /// a transparent cast, at the cell's address, for the embedder's root
    /// storage until 5a.12a makes that storage `HeapSlot`, which deletes
    /// this. What the visitor stores through the slot the cell holds, and
    /// what the owner sets the visitor sees.
    ///
    /// Absent under `threaded`, where `HeapSlot` is `Sync` and a cast from
    /// a `&Cell` would let safe code race the cell's owner from another
    /// thread.
    #[cfg(not(feature = "threaded"))]
    #[inline(always)]
    pub fn from_cell(cell: &Cell<u64>) -> &HeapSlot {
        // SAFETY: `HeapSlot` is `repr(transparent)` over `Cell<u64>` in the
        // plain build, so the pointer names a valid slot; the shared borrow
        // is handed on for the same lifetime, and both types are `!Sync`, so
        // no other thread reaches either.
        unsafe { &*std::ptr::from_ref(cell).cast::<HeapSlot>() }
    }

    /// [`Self::from_cell`] for a run of cells: the slots at the cells'
    /// addresses, as many as there are cells. Absent under `threaded`, as
    /// `from_cell` is.
    #[cfg(not(feature = "threaded"))]
    #[inline(always)]
    pub fn from_cells(cells: &[Cell<u64>]) -> &[HeapSlot] {
        // SAFETY: as `from_cell`'s, element by element: `HeapSlot` is
        // `repr(transparent)` over `Cell<u64>`, so a slice of cells is a
        // slice of slots of the same length, layout and lifetime.
        unsafe { &*(std::ptr::from_ref(cells) as *const [HeapSlot]) }
    }

    /// The slot at `address`, inside the allocation `base` points into.
    ///
    /// # Safety
    ///
    /// - `address` is 8-aligned, and `base`'s provenance covers the 8 bytes
    ///   from it with write permission: `base` is the pointer the heap's
    ///   reservation was mapped or allocated as, not a reference narrowed
    ///   to part of it, nor one derived from a shared reference.
    /// - For `'s` those bytes are neither decommitted nor released.
    /// - For `'s` every other access to them is through a `HeapSlot`, or
    ///   through a raw pointer derived from `base` (an object's words
    ///   written as it is made): no `&mut`, and no shared reference to a
    ///   type without interior mutability (a `&u64`, a `&[Word]`), covers
    ///   them.
    /// - In the plain build, for `'s` no other thread reaches them: a
    ///   `HeapSlot` there is a `Cell`, and each call makes a new reference
    ///   from `base`, which `!Sync` cannot police. In the threaded build,
    ///   no other thread reads or writes them except through a `HeapSlot`,
    ///   and a raw access, which is not atomic, races no other thread's:
    ///   it happens before the object is published to one.
    ///
    /// The pointer is made as `base.with_addr(address)`, so it carries
    /// `base`'s provenance; nothing is cast from an integer.
    #[inline(always)]
    pub unsafe fn at<'s>(base: NonNull<u8>, address: Address) -> &'s HeapSlot {
        debug_assert!(address.is_aligned(8), "a slot at an unaligned address");
        debug_assert!(
            address.get() as u64 >> crate::word::STAMP_SHIFT == 0,
            "a slot at an address with stamp bits set"
        );
        let Some(addr) = std::num::NonZeroUsize::new(address.get()) else {
            panic!("a slot at address 0");
        };
        let slot = base.with_addr(addr).cast::<HeapSlot>();
        // SAFETY: the caller's contract: the pointer is aligned and inside
        // what `base`'s provenance covers, with write permission; for `'s`
        // the bytes stay mapped and are reached only through slots, from
        // one thread in the plain build; and a `HeapSlot` is valid for any
        // 8 bytes of a word.
        unsafe { slot.as_ref() }
    }

    /// The slot a block reference's word names: [`Self::at`] the word's
    /// address, its tag and stamp masked ([`Address::of_word`]; ruling T2-1
    /// (a) on #1052: the stamp is masked in `HeapSlot`).
    ///
    /// # Safety
    ///
    /// As [`Self::at`], for `Address::of_word(word)`.
    #[inline(always)]
    pub unsafe fn of_word<'s>(base: NonNull<u8>, word: Word) -> &'s HeapSlot {
        // SAFETY: the caller's contract is `at`'s, for this address.
        unsafe { Self::at(base, Address::of_word(word)) }
    }
}

impl std::fmt::Debug for HeapSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("HeapSlot").field(&self.load()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slot_of_its_own_holds_what_it_was_made_with_and_given() {
        let slot = HeapSlot::new(Word::from_raw(8));
        assert_eq!(slot.load(), Word::from_raw(8));
        slot.store(Word::from_raw(16));
        assert_eq!(slot.load(), Word::from_raw(16));
        // A run of them is a run of slots, at their own addresses.
        let run = [
            HeapSlot::new(Word::from_raw(1)),
            HeapSlot::new(Word::from_raw(2)),
        ];
        assert_eq!(size_of_val(&run), 2 * size_of::<u64>());
        assert_eq!(run[1].load(), Word::from_raw(2));
    }

    #[test]
    fn a_slice_of_words_is_a_slice_of_slots() {
        let mut words: Vec<Word> = (0..4).map(Word::from_raw).collect();
        {
            let slots = HeapSlot::from_mut_slice(&mut words);
            assert_eq!(slots.len(), 4);
            assert_eq!(slots[2].load(), Word::from_raw(2));
            slots[1].store(Word::from_raw(10));
            slots[3].store(slots[1].load());
        }
        let bits: Vec<u64> = words.iter().map(|w| w.raw()).collect();
        assert_eq!(bits, [0, 10, 2, 10]);
    }

    #[test]
    fn one_word_is_one_slot() {
        let mut word = Word::from_raw(5);
        HeapSlot::from_mut(&mut word).store(Word::from_raw(6));
        assert_eq!(word, Word::from_raw(6));
    }

    #[test]
    fn a_slot_at_an_address_is_the_word_there() {
        let mut words = vec![0u64; 8];
        let base = NonNull::new(words.as_mut_ptr()).unwrap().cast::<u8>();
        let start = base.addr().get();
        // The fourth or fifth word, whichever is 16-aligned, as a block
        // reference's address is; its word tagged and, as a check build's
        // would be, stamped, which `of_word` masks.
        let k = if start.is_multiple_of(16) { 4 } else { 5 };
        let address = Address::new(start + k * 8);
        assert!(address.is_aligned(16));
        // SAFETY: the address is 8-aligned and inside `words`, which lives
        // and is not otherwise borrowed while the slot is.
        let slot = unsafe { HeapSlot::at(base, address) };
        slot.store(Word::from_raw(41));
        let word = Word::from_raw(address.get() as u64 | 0b111 | (3 << crate::STAMP_SHIFT));
        // SAFETY: as above: `of_word` names the same 8 bytes.
        let again = unsafe { HeapSlot::of_word(base, word) };
        assert_eq!(again.load(), Word::from_raw(41));
        assert_eq!(words[k], 41);
    }

    /// A slot over a cell is the cell, not a copy of it: at the cell's
    /// address, and what either side writes the other reads.
    #[cfg(not(feature = "threaded"))]
    #[test]
    fn from_cell_is_the_cell_s_address_and_word() {
        let cell = Cell::new(7u64);
        let slot = HeapSlot::from_cell(&cell);
        assert_eq!(
            std::ptr::from_ref(slot).addr(),
            std::ptr::from_ref(&cell).addr(),
            "the slot is at the cell's address"
        );
        assert_eq!(slot.load(), Word::from_raw(7));
        slot.store(Word::from_raw(8));
        assert_eq!(cell.get(), 8, "a store through the slot is the cell's");
        cell.set(9);
        assert_eq!(
            slot.load(),
            Word::from_raw(9),
            "and the cell's set the slot's"
        );
    }

    /// A run of cells is a run of slots of the same length, each at its
    /// cell's address and each the cell's word.
    #[cfg(not(feature = "threaded"))]
    #[test]
    fn from_cells_is_the_slice_s_addresses_and_length() {
        let cells: Vec<Cell<u64>> = (0..5).map(Cell::new).collect();
        let slots = HeapSlot::from_cells(&cells);
        assert_eq!(slots.len(), cells.len());
        for (i, (slot, cell)) in slots.iter().zip(&cells).enumerate() {
            assert_eq!(
                std::ptr::from_ref(slot).addr(),
                std::ptr::from_ref(cell).addr()
            );
            assert_eq!(slot.load(), Word::from_raw(i as u64));
            slot.store(Word::from_raw(10 + i as u64));
        }
        let bits: Vec<u64> = cells.iter().map(Cell::get).collect();
        assert_eq!(bits, [10, 11, 12, 13, 14]);
    }

    #[test]
    fn a_slot_is_a_word_wide() {
        assert_eq!(size_of::<HeapSlot>(), 8);
        assert_eq!(align_of::<HeapSlot>(), 8);
    }
}
