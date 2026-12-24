//! One word of the heap as a cell, and one unit of a pointer-free object's
//! tail as one.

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
    /// register stack do from 5a.12a (#1053), in place of the cell cast to
    /// a slot that the plain build had until then.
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

    /// Hold `new` in this slot if it holds `current`, with no other thread's
    /// write between the test and the store (addition C5, `PRD/GC_PRD.md`
    /// §18.6; D2 (a) on #1056): `Ok(current)` where it did, and otherwise
    /// `Err` of the word it holds, which is left as it is. For the updates
    /// that carriers of one heap will race to make (stage 9); nothing calls
    /// it before then.
    ///
    /// Words are compared by their bits, so two that name one object under
    /// different stamps, in a check build, differ, as they do under `eq?`;
    /// and one that changed and changed back is not told from one that did
    /// not.
    ///
    /// Like [`Self::store`] it runs no barrier: a store into the heap goes
    /// through the funnel, which owes one for `new` where this answers `Ok`.
    /// The threaded body is stronger than `store`'s, a release where it
    /// writes and an acquire where it reads (§18.2, rule 4): it publishes
    /// what `new` names and may answer a reference another thread published,
    /// and a caller that loops on it has no other place to order the two.
    #[inline(always)]
    pub fn compare_exchange(&self, current: Word, new: Word) -> Result<Word, Word> {
        #[cfg(not(feature = "threaded"))]
        {
            let held = self.word.get();
            if held == current.raw() {
                self.word.set(new.raw());
                Ok(current)
            } else {
                Err(Word::from_raw(held))
            }
        }
        #[cfg(feature = "threaded")]
        self.word
            .compare_exchange(
                current.raw(),
                new.raw(),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map(Word::from_raw)
            .map_err(Word::from_raw)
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
        debug_assert!(address.get() != 0, "a slot at address 0");
        // SAFETY: the caller's contract puts `address` inside an allocation
        // `base` points into, and no allocation holds address 0. Checked,
        // the test cost every pair accessor two instructions (5b.5, #1054).
        let addr = unsafe { std::num::NonZeroUsize::new_unchecked(address.get()) };
        let slot = base.with_addr(addr).cast::<HeapSlot>();
        // SAFETY: the caller's contract: the pointer is aligned and inside
        // what `base`'s provenance covers, with write permission; for `'s`
        // the bytes stay mapped and are reached only through slots, from
        // one thread in the plain build; and a `HeapSlot` is valid for any
        // 8 bytes of a word.
        unsafe { slot.as_ref() }
    }

    /// The `len` slots from `address`, inside the allocation `base` points
    /// into: an object's tail, for an embedder's accessor that reads it
    /// whole (5d.2, #1056).
    ///
    /// # Safety
    ///
    /// As [`Self::at`]'s, for each of the `len` words from `address`.
    #[inline(always)]
    pub unsafe fn slice_at<'s>(base: NonNull<u8>, address: Address, len: usize) -> &'s [HeapSlot] {
        debug_assert!(address.is_aligned(8), "slots at an unaligned address");
        debug_assert!(
            address.get() as u64 >> crate::word::STAMP_SHIFT == 0,
            "slots at an address with stamp bits set"
        );
        let first = (base.as_ptr() as *const HeapSlot).with_addr(address.get());
        // SAFETY: the caller's contract, for every word: aligned, inside what
        // `base`'s provenance covers, mapped for `'s`, and reached only
        // through slots meanwhile; a `HeapSlot` is valid for any 8 bytes of
        // a word, and has interior mutability, so the slices may overlap.
        unsafe { std::slice::from_raw_parts(first, len) }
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

/// What a pointer-free object's tail is an array of: `u8`, a bytevector's
/// byte, or `u32`, a string's UTF-32 unit (`PRD/GC_PRD.md` §6). Sealed: each
/// is valid for any bits, which [`UnitSlot::slice_at`] rests on.
pub trait Unit: sealed::Unit + Eq {}

impl Unit for u8 {}
impl Unit for u32 {}

mod sealed {
    use crate::cells;

    /// A unit's cell, of the unit's size and alignment and valid for any
    /// bits, and how it is read and written.
    pub trait Unit: Copy + 'static {
        type Cell;
        fn get(cell: &Self::Cell) -> Self;
        fn set(cell: &Self::Cell, unit: Self);
    }

    macro_rules! unit {
        ($unit:ty, $cell:ty) => {
            const _: () = {
                assert!(size_of::<$cell>() == size_of::<$unit>());
                assert!(align_of::<$cell>() == align_of::<$unit>());
            };

            impl Unit for $unit {
                type Cell = $cell;

                #[inline(always)]
                fn get(cell: &$cell) -> $unit {
                    cell.get()
                }

                #[inline(always)]
                fn set(cell: &$cell, unit: $unit) {
                    cell.set(unit);
                }
            }
        };
    }

    unit!(u8, cells::U8);
    unit!(u32, cells::U32);
}

/// One unit of a pointer-free object's tail, shared: a character of a string
/// or a byte of a bytevector (5d.3, #1056). A `Cell` in the plain build, and
/// under `threaded` an atomic read and written relaxed, as a [`HeapSlot`] is.
/// The collector reads none: it sizes such an object by its header.
///
/// `repr(transparent)` over the cell, so a run of units is a slice of them.
#[repr(transparent)]
pub struct UnitSlot<U: Unit>(U::Cell);

impl<U: Unit> UnitSlot<U> {
    /// The unit this slot holds.
    #[inline(always)]
    pub fn get(&self) -> U {
        U::get(&self.0)
    }

    /// Hold `unit` in this slot.
    #[inline(always)]
    pub fn set(&self, unit: U) {
        U::set(&self.0, unit);
    }

    /// The `len` units from `address`, inside the allocation `base` points
    /// into.
    ///
    /// # Safety
    ///
    /// As [`HeapSlot::at`]'s, for the bytes of the `len` units, but that
    /// `address` is aligned for a unit, and that every other access to them
    /// is through a `UnitSlot`, a `HeapSlot` or a raw pointer derived from
    /// `base`. In the threaded build no other thread reaches them through a
    /// slot of another width while this one may.
    #[inline(always)]
    pub unsafe fn slice_at<'s>(
        base: NonNull<u8>,
        address: Address,
        len: usize,
    ) -> &'s [UnitSlot<U>] {
        debug_assert!(
            address.is_aligned(size_of::<U>()),
            "units at an unaligned address"
        );
        debug_assert!(
            address.get() as u64 >> crate::word::STAMP_SHIFT == 0,
            "units at an address with stamp bits set"
        );
        let first = (base.as_ptr() as *const UnitSlot<U>).with_addr(address.get());
        // SAFETY: the caller's contract, for every unit: aligned, inside what
        // `base`'s provenance covers, mapped for `'s`, and reached only
        // through cells and `base`'s own pointers meanwhile; a `UnitSlot` is
        // valid for any bits (`Unit` is sealed), and has interior
        // mutability, so the slices may overlap each other and a slot.
        unsafe { std::slice::from_raw_parts(first, len) }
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

    /// A slot takes the new word only over the one expected, and answers the
    /// word it held either way; a stamp or a tag is part of the word.
    #[test]
    fn a_slot_is_exchanged_only_over_the_word_expected() {
        let [a, b, c] = [0x7000_0000_0013, 0x7000_0000_0023, 6].map(Word::from_raw);
        let slot = HeapSlot::new(a);
        assert_eq!(slot.compare_exchange(a, b), Ok(a));
        assert_eq!(slot.load(), b);
        assert_eq!(slot.compare_exchange(a, c), Err(b), "it was taken already");
        assert_eq!(slot.load(), b, "a refused exchange writes nothing");
        let stamped = Word::from_raw(b.raw() | 1 << crate::STAMP_SHIFT);
        assert_eq!(slot.compare_exchange(stamped, c), Err(b), "another stamp");
        assert_eq!(slot.compare_exchange(b, b), Ok(b), "the word it holds");
        assert_eq!(slot.compare_exchange(b, c), Ok(b));
        assert_eq!(slot.load(), c);
    }

    /// Of threads that race to exchange one slot, each step is one thread's:
    /// none is lost, and what the winner wrote before it is seen by the one
    /// that reads its word, the value each links to the last.
    #[cfg(feature = "threaded")]
    #[test]
    fn threads_that_race_for_a_slot_lose_no_exchange() {
        const THREADS: u64 = 4;
        const EACH: u64 = if cfg!(miri) { 20 } else { 10_000 };
        // A stack of nodes: the slot holds the top's number, and a node, once
        // it is pushed, the number of the one below. 0 is no node.
        let nodes: Vec<HeapSlot> = (0..=THREADS * EACH)
            .map(|_| HeapSlot::new(Word::from_raw(0)))
            .collect();
        let top = HeapSlot::new(Word::from_raw(0));
        std::thread::scope(|scope| {
            for thread in 0..THREADS {
                let (nodes, top) = (&nodes, &top);
                scope.spawn(move || {
                    for i in 1..=EACH {
                        let number = thread * EACH + i;
                        let mut below = top.load();
                        loop {
                            nodes[number as usize].store(Word::from_raw(below.raw() + (1 << 32)));
                            match top.compare_exchange(below, Word::from_raw(number)) {
                                Ok(_) => break,
                                Err(held) => below = held,
                            }
                        }
                        // The node below was written before it was the top.
                        if below.raw() != 0 {
                            let link = nodes[below.raw() as usize].load().raw();
                            assert_eq!(link >> 32, 1, "node {} read unwritten", below.raw());
                        }
                    }
                });
            }
        });
        let (mut number, mut pushed) = (top.load().raw(), 0);
        while number != 0 {
            pushed += 1;
            number = nodes[number as usize].load().raw() & u64::from(u32::MAX);
        }
        assert_eq!(pushed, THREADS * EACH, "an exchange was lost");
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

    /// A run of units is the bytes of the words it lies in, whichever way
    /// each is written.
    #[test]
    fn units_are_the_parts_of_the_words_they_lie_in() {
        let mut words = [0u64; 3];
        let base = NonNull::new(words.as_mut_ptr()).unwrap().cast::<u8>();
        let second = Address::new(base.addr().get() + 8);
        // SAFETY: words 1 and 2 of `words`, aligned for each unit, which
        // lives and is reached only through these slots until the last use
        // of them.
        let (slots, wide, bytes) = unsafe {
            (
                HeapSlot::slice_at(base, second, 2),
                UnitSlot::<u32>::slice_at(base, second, 4),
                UnitSlot::<u8>::slice_at(base, second, 16),
            )
        };
        wide[1].set(7);
        bytes[8].set(9);
        assert_eq!((wide[1].get(), wide[2].get(), bytes[4].get()), (7, 9, 7));
        assert_eq!(slots[0].load().raw(), 7 << 32);
        slots[1].store(Word::from_raw(5 << 32));
        assert_eq!((wide[2].get(), wide[3].get(), bytes[8].get()), (0, 5, 0));
        assert_eq!(words, [0, 7 << 32, 5 << 32]);
    }

    #[test]
    fn a_slot_is_a_word_wide() {
        assert_eq!(size_of::<HeapSlot>(), 8);
        assert_eq!(align_of::<HeapSlot>(), 8);
    }
}
