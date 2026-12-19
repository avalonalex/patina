//! The address form of a pair (GC stage 5b.2, #1054; `PRD/GC_PRD.md` §5,
//! §7, §10 and §11.3): a pair in a granule of the heap's small-object space,
//! named by its address, built beside the arena pair until 5b.5 moves every
//! pair into blocks.
//!
//! **The word.** A block pair's word is its granule's address with the
//! transitional pair tag, `011`, in its low bits (bit 3 is clear, since a
//! granule is 16-aligned), and in a check build the granule's stamp in bits
//! 48–63 (5b.1 PR 3, ruling T2-1 (a) on #1052). Only [`Heap::alloc_block_pair`]
//! makes one. It reads as a pair ([`TaggedValue::is_pair`]); an arena
//! accessor refuses it in a check build, its bits 35–47 being set
//! ([`TaggedValue::heap_index`]).
//!
//! **Twins beside** (the owner's ruling of 2026-12-18 on #1054). Each arena
//! pair accessor has a twin here of the same signature, reached by its
//! `block_` name. Production calls the arena names until 5b.5, which
//! deletes them and renames the twins, so `car` and `cdr` test no range in
//! the meantime. The funnel's `PairCar` and `PairCdr` are the exception:
//! they ask [`Heap::is_block_pair`] on the store path, so that their real
//! types are tested on a block pair.
//!
//! **What each twin checks.** It reaches the pair's two words as
//! `HeapSlot`s through `Regions::slot`, whose pointer is the reservation's
//! base with the word's address (§2 decision 4), and which refuses, in
//! every build, an address that is not a word of the data: the release
//! build's range check at the trust boundary (§11.3), where a forged or
//! stale word would otherwise become a pointer. A check build also refuses
//! a word whose stamp is not its granule's (`Regions::check_stamp`), and
//! asserts that no word a twin reads is `GC_POISON`, 5b.1's accessor
//! assertion. A twin makes the arena accessor's other checks, and its
//! `note_alloc` charge, the same; the census's hooks read arena indices,
//! so no twin calls them before 5b.5 teaches them block words.
//!
//! **Allocation.** [`Heap::alloc_block_pair`] takes 16 B from the spaces
//! for a `patina_gc::Mutator` bound to the heap's collector, then writes
//! the car and the cdr as initializing stores: the object is young and no
//! one has seen it (§10), so the stores owe no barrier. The tests bind a
//! mutator of their own; 5b.5 binds the carrier's, as it switches the
//! allocator.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the twins production calls from 5b.5 (#1054), tested until then"
    )
)]

use super::{GC_CHECK, Heap, PAIR_SLOT_BYTES, check_storable};
use crate::tagged_value::TaggedValue;
use patina_gc::space::blocks::Regions;
use patina_gc::{Address, GC_POISON, HeapSlot, Mutator, Word};

/// A pair's tag, in either form: `011`, the transitional tag map's
/// (`PRD/GC_PRD.md` §5), whose bit 2 is clear.
const PAIR_TAG: u64 = 0b011;

/// The panic of a twin that read `GC_POISON`.
#[cold]
#[inline(never)]
#[track_caller]
fn read_poison(ptr: TaggedValue) -> ! {
    panic!(
        "a block pair {:#018x} holds GC_POISON: a stale reference read granules the poisoning \
         sweep freed (5b.1)",
        ptr.raw()
    )
}

impl Heap {
    /// The heap's carved reservation.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out ([`Heap::take_region`]).
    #[inline]
    fn regions(&self) -> &Regions {
        self.region
            .as_ref()
            .expect("the heap's collector is out for a collection")
            .spaces()
            .regions()
    }

    /// Whether `ptr`, a pair, is a block pair: its address is in the data
    /// of the heap's reservation, which is placed above every arena index
    /// (`heap::reservation`; under Miri an allocation with no placement,
    /// whose address the tests' few arena indices stay below). False while
    /// a collection has the collector out, when nothing stores into a pair.
    #[inline]
    pub(crate) fn is_block_pair(&self, ptr: TaggedValue) -> bool {
        debug_assert!(ptr.is_pair());
        self.region.as_ref().is_some_and(|region| {
            region
                .spaces()
                .regions()
                .block_of(Address::of_word(ptr.to_word()))
                .is_some()
        })
    }

    /// The car's and the cdr's slots of the block pair `ptr` names.
    ///
    /// # Panics
    ///
    /// In a check build, where `ptr` is stale; in every build, where its
    /// address is not in the reservation's data.
    #[inline]
    #[track_caller]
    fn block_pair_slots(&self, ptr: TaggedValue) -> (&HeapSlot, &HeapSlot) {
        debug_assert!(ptr.is_pair());
        let regions = self.regions();
        let word = ptr.to_word();
        regions.check_stamp(word);
        let at = Address::of_word(word);
        (regions.slot(at), regions.slot(Address::new(at.get() + 8)))
    }

    /// The value `slot`, a word of the block pair `ptr`, holds; in a check
    /// build, refused where it is `GC_POISON`.
    #[inline]
    #[track_caller]
    fn read_block_word(ptr: TaggedValue, slot: &HeapSlot) -> TaggedValue {
        let word = slot.load();
        if GC_CHECK && word == GC_POISON {
            read_poison(ptr);
        }
        // SAFETY: a word of a pair `alloc_block_pair` made, which only the
        // twins write, each with a value of this heap (`to_word`).
        unsafe { TaggedValue::from_word(word) }
    }

    /// Allocate a pair of `car` and `cdr` in the small-object space, for
    /// `mutator`: [`Heap::alloc_pair`]'s twin. Never collects.
    ///
    /// # Panics
    ///
    /// Where `mutator` is not bound to the heap's collector, or as
    /// `alloc_pair` does.
    #[inline]
    pub(crate) fn alloc_block_pair(
        &mut self,
        mutator: &Mutator,
        car: TaggedValue,
        cdr: TaggedValue,
    ) -> TaggedValue {
        check_storable(car, "pair");
        check_storable(cdr, "pair");
        self.note_alloc(PAIR_SLOT_BYTES);
        let region = self
            .region
            .as_ref()
            .expect("the heap's collector is out for a collection");
        let at = Address::new(region.alloc(mutator, 16).addr().get());
        let regions = region.spaces().regions();
        // Initializing stores: the granule is new and its word unseen.
        regions.slot(at).store(car.to_word());
        regions
            .slot(Address::new(at.get() + 8))
            .store(cdr.to_word());
        let word = regions.stamped(Word::from_raw(at.get() as u64 | PAIR_TAG));
        // SAFETY: the word names the pair just made in this heap's spaces,
        // stamped as its granule is.
        unsafe { TaggedValue::from_word(word) }
    }

    /// The car and the cdr of a block pair: [`Heap::get_pair`]'s twin.
    #[inline]
    #[track_caller]
    pub(crate) fn block_get_pair(&self, ptr: TaggedValue) -> (TaggedValue, TaggedValue) {
        let (car, cdr) = self.block_pair_slots(ptr);
        (
            Self::read_block_word(ptr, car),
            Self::read_block_word(ptr, cdr),
        )
    }

    /// Whether `word` names a live block pair in the generation it was made
    /// in: [`Heap::pair_is_live`]'s twin. False for a stale stamp in a check
    /// build; true in a plain release build, which keeps no generations.
    pub(crate) fn block_pair_is_live(&self, word: TaggedValue) -> bool {
        debug_assert!(word.is_pair());
        self.regions().stale_stamp(word.to_word()).is_none()
    }

    /// A block pair's car: [`Heap::car`]'s twin.
    #[inline]
    #[track_caller]
    pub(crate) fn block_car(&self, ptr: TaggedValue) -> TaggedValue {
        let (car, _) = self.block_pair_slots(ptr);
        Self::read_block_word(ptr, car)
    }

    /// A block pair's cdr: [`Heap::cdr`]'s twin.
    #[inline]
    #[track_caller]
    pub(crate) fn block_cdr(&self, ptr: TaggedValue) -> TaggedValue {
        let (_, cdr) = self.block_pair_slots(ptr);
        Self::read_block_word(ptr, cdr)
    }

    /// Set a block pair's car: [`Heap::set_car`]'s twin, which the funnel's
    /// `PairCar` calls for a block pair.
    #[inline]
    #[track_caller]
    pub(crate) fn set_block_car(&mut self, ptr: TaggedValue, value: TaggedValue) {
        check_storable(value, "pair");
        self.block_pair_slots(ptr).0.store(value.to_word());
    }

    /// Set a block pair's cdr: [`Heap::set_cdr`]'s twin, which the funnel's
    /// `PairCdr` calls for a block pair.
    #[inline]
    #[track_caller]
    pub(crate) fn set_block_cdr(&mut self, ptr: TaggedValue, value: TaggedValue) {
        check_storable(value, "pair");
        self.block_pair_slots(ptr).1.store(value.to_word());
    }

    /// Store `value` into a block binding cell's value word:
    /// [`Heap::store_cell`]'s twin. `site` is the census's, which reads
    /// arena indices until 5b.5.
    #[inline]
    #[track_caller]
    pub(crate) fn block_store_cell(
        &mut self,
        cell: TaggedValue,
        value: TaggedValue,
        site: crate::census::Site,
    ) {
        let _ = site;
        check_storable(value, "binding cell");
        self.block_pair_slots(cell).0.store(value.to_word());
    }

    /// Re-point a block binding record at `cell`:
    /// [`Heap::set_record_cell`]'s twin.
    #[inline]
    #[track_caller]
    pub(crate) fn block_set_record_cell(&mut self, record: TaggedValue, cell: TaggedValue) {
        debug_assert!(cell.is_pair());
        if GC_CHECK {
            self.regions().check_stamp(cell.to_word());
        }
        self.block_pair_slots(record).0.store(cell.to_word());
    }

    /// A block read-through record, or placeholder, becomes a record of its
    /// own over `cell`: [`Heap::adopt_record`]'s twin.
    #[inline]
    #[track_caller]
    pub(crate) fn block_adopt_record(&mut self, record: TaggedValue, cell: TaggedValue) {
        self.block_set_record_cell(record, cell);
        self.block_pair_slots(record)
            .1
            .store(TaggedValue::fixnum(0).to_word());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::cx::{PairCar, PairCdr};
    use crate::heap::new_shared_heap;
    use crate::{GcDriver, Instance, SharedHeap, Value};

    /// A mutator bound to `heap`'s collector for the test's extent, which
    /// the twins allocate for, unbound before the heap goes.
    struct Bound {
        heap: SharedHeap,
        mutator: Mutator,
    }

    impl Bound {
        fn new() -> Self {
            let heap = new_shared_heap();
            let mut mutator = Mutator::new();
            heap.borrow()
                .region
                .as_ref()
                .unwrap()
                .bind_mutator(&mut mutator);
            Self { heap, mutator }
        }

        fn pair(&self, car: TaggedValue, cdr: TaggedValue) -> TaggedValue {
            self.heap
                .borrow_mut()
                .alloc_block_pair(&self.mutator, car, cdr)
        }
    }

    impl Drop for Bound {
        fn drop(&mut self) {
            self.heap
                .borrow()
                .region
                .as_ref()
                .unwrap()
                .unbind_mutator(&mut self.mutator);
        }
    }

    fn fixnum(n: i64) -> TaggedValue {
        TaggedValue::fixnum(n)
    }

    /// `word` with its stamp moved one on: what a reference to a pair freed
    /// and allocated over would carry, in a check build.
    fn restamped(word: TaggedValue) -> TaggedValue {
        // SAFETY: a forged word, read only by a twin that must refuse it.
        unsafe {
            TaggedValue::from_word(Word::from_raw(word.raw() ^ (1 << patina_gc::STAMP_SHIFT)))
        }
    }

    #[test]
    fn a_block_pair_is_a_pair_in_the_reservation_s_data() {
        let bound = Bound::new();
        let pair = bound.pair(fixnum(1), TaggedValue::NULL);
        let heap = bound.heap.borrow();
        assert!(pair.is_pair() && pair.is_heap_pointer());
        assert!(heap.is_block_pair(pair));
        let address = Address::of_word(pair.to_word()).get();
        assert!(heap.reservation_range.contains(&address));
        assert_eq!(address % 16, 0);
        assert_eq!(pair.raw() & 0xF, PAIR_TAG);
        assert_eq!(
            pair.raw() >> patina_gc::STAMP_SHIFT,
            if GC_CHECK { 1 } else { 0 },
            "stamped in a check build only"
        );
        drop(heap);
        let arena = bound
            .heap
            .borrow_mut()
            .alloc_pair(fixnum(2), TaggedValue::NULL);
        assert!(!bound.heap.borrow().is_block_pair(arena));
    }

    #[test]
    fn every_twin_reads_and_writes_a_block_pair() {
        let bound = Bound::new();
        let pair = bound.pair(fixnum(1), fixnum(2));
        let other = bound.pair(fixnum(3), TaggedValue::NULL);
        let mut heap = bound.heap.borrow_mut();
        assert_eq!(heap.block_get_pair(pair), (fixnum(1), fixnum(2)));
        assert_eq!(
            (heap.block_car(other), heap.block_cdr(other)),
            (fixnum(3), TaggedValue::NULL)
        );
        assert!(heap.block_pair_is_live(pair));

        heap.set_block_car(pair, other);
        heap.set_block_cdr(pair, TaggedValue::TRUE);
        assert_eq!(heap.block_get_pair(pair), (other, TaggedValue::TRUE));
        assert_eq!(
            heap.block_get_pair(other),
            (fixnum(3), TaggedValue::NULL),
            "untouched"
        );

        // A record over a cell, both block pairs (#834's shape): the cell's
        // value, the record re-pointed, then adopted.
        let cell = bound_pair(&mut heap, &bound.mutator, fixnum(10), TaggedValue::NULL);
        let record = bound_pair(&mut heap, &bound.mutator, cell, TaggedValue::TRUE);
        heap.block_store_cell(cell, fixnum(11), crate::census::Site::EnvSetSlot);
        assert_eq!(heap.block_car(cell), fixnum(11));
        let next = bound_pair(&mut heap, &bound.mutator, fixnum(12), TaggedValue::NULL);
        heap.block_set_record_cell(record, next);
        assert_eq!(heap.block_get_pair(record), (next, TaggedValue::TRUE));
        heap.block_adopt_record(record, cell);
        assert_eq!(heap.block_get_pair(record), (cell, fixnum(0)));
    }

    fn bound_pair(
        heap: &mut Heap,
        mutator: &Mutator,
        car: TaggedValue,
        cdr: TaggedValue,
    ) -> TaggedValue {
        heap.alloc_block_pair(mutator, car, cdr)
    }

    #[test]
    fn both_funnel_slots_store_into_a_block_pair() {
        let bound = Bound::new();
        let pair = bound.pair(TaggedValue::NULL, TaggedValue::NULL);
        let arena = bound
            .heap
            .borrow_mut()
            .alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        let instance = Instance::default();
        let mut driver = GcDriver::acquire(&bound.heap).unwrap();
        driver.mutate(&instance, |cx| {
            // SAFETY: both words are live in the context's heap for the
            // test's extent.
            let (pair, arena) = unsafe { (Value::from_tagged(pair), Value::from_tagged(arena)) };
            cx.store(PairCar(pair), Value::fixnum(1));
            cx.store(PairCdr(pair), Value::fixnum(2));
            cx.store(PairCar(arena), Value::fixnum(3));
            cx.store(PairCdr(arena), Value::fixnum(4));
        });
        drop(driver);
        let heap = bound.heap.borrow();
        assert_eq!(heap.block_get_pair(pair), (fixnum(1), fixnum(2)));
        assert_eq!(heap.get_pair(arena), (fixnum(3), fixnum(4)));
    }

    /// The release build's range check at the trust boundary (§11.3): a
    /// pair word whose address is outside the reservation's data is refused
    /// where it would become a pointer, in every build. In CI's controls
    /// step on the plain release build.
    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn a_word_outside_the_reservation_is_refused_in_every_build() {
        let bound = Bound::new();
        let heap = bound.heap.borrow();
        let below = heap.regions().data_base().get() as u64 - 64;
        // SAFETY: a forged word, read only by a twin that must refuse it.
        let forged = unsafe { TaggedValue::from_word(Word::from_raw(below | PAIR_TAG)) };
        heap.block_car(forged);
    }

    /// 5b.1's stamp at a twin: a block pair whose word carries a stamp not
    /// its granule's is refused, and not live.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the stamp is a check build's"
    )]
    #[should_panic(expected = "a stale reference")]
    fn a_stale_block_pair_is_refused_by_its_twins() {
        let bound = Bound::new();
        let pair = bound.pair(fixnum(1), fixnum(2));
        let stale = restamped(pair);
        let heap = bound.heap.borrow();
        assert!(heap.block_pair_is_live(pair) && !heap.block_pair_is_live(stale));
        heap.block_car(stale);
    }

    /// 5b.1's accessor assertion: a twin that reads `GC_POISON` panics, in
    /// a check build.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poison is a check build's"
    )]
    #[should_panic(expected = "holds GC_POISON")]
    fn a_twin_refuses_to_read_gc_poison() {
        let bound = Bound::new();
        let pair = bound.pair(fixnum(1), fixnum(2));
        let heap = bound.heap.borrow();
        let at = Address::new(Address::of_word(pair.to_word()).get() + 8);
        heap.regions().slot(at).store(GC_POISON);
        heap.block_cdr(pair);
    }

    /// A block pair's identity hash is a mix of its address (5b.3, #1054),
    /// which `heap_index` would have cut to 32 bits or refused: the same
    /// for every copy, apart for two pairs, and blind to the stamp, so
    /// that a check build hashes as a release build does.
    #[test]
    fn a_block_pair_hashes_by_its_address_and_not_its_stamp() {
        let bound = Bound::new();
        let pair = bound.pair(fixnum(1), fixnum(2));
        let other = bound.pair(fixnum(1), fixnum(2));
        let heap = bound.heap.borrow();
        let hash = |w: TaggedValue| heap.tagged_value_hash_identity(w);
        let address = Address::of_word(pair.to_word()).get() as u64;
        assert_eq!(pair.identity_bits(), address >> 3);
        let mixed = (address >> 3).wrapping_mul(0x9e3779b97f4a7c15);
        assert_eq!(hash(pair), mixed ^ (mixed >> 32), "all of the address");
        assert_eq!(hash(pair), hash(pair));
        assert_ne!(hash(pair), hash(other));
        assert_eq!(hash(restamped(pair)), hash(pair), "the stamp is masked");
        let bare = Word::from_raw(pair.raw() & ((1 << patina_gc::STAMP_SHIFT) - 1));
        // SAFETY: the pair's word without its stamp, only hashed.
        assert_eq!(hash(unsafe { TaggedValue::from_word(bare) }), hash(pair));
    }

    /// A block pair prints what it names, its address over 8, where an
    /// arena pair prints its index: `{:?}` and `{}` read no index, which a
    /// block word has none of, and a check build's `heap_index` would refuse
    /// (5b.5, #1054). `was_swept` reads none either.
    #[test]
    fn a_block_pair_prints_its_address_and_reads_no_index() {
        let bound = Bound::new();
        let pair = bound.pair(fixnum(1), fixnum(2));
        let bits = Address::of_word(pair.to_word()).get() as u64 >> 3;
        assert!(format!("{pair:?}").starts_with(&format!("TaggedValue::pair({bits}")));
        assert_eq!(format!("{pair}"), format!("#<pair:{bits}>"));
        assert!(!bound.heap.borrow().was_swept(pair));
    }

    /// An arena accessor refuses a block pair's word in a check build: its
    /// bits between an index and a stamp are set (`heap_index`, #1053), the
    /// reservation being placed between 2³⁶ and 2⁴⁸. Under Miri it is an
    /// allocation with no placement, whose address may have them clear.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the check is a check build's"
    )]
    #[cfg_attr(miri, ignore = "Miri's reservation is an allocation with no placement")]
    #[should_panic(expected = "is not an arena index")]
    fn an_arena_accessor_refuses_a_block_pair() {
        let bound = Bound::new();
        let pair = bound.pair(fixnum(1), fixnum(2));
        bound.heap.borrow().car(pair);
    }
}
