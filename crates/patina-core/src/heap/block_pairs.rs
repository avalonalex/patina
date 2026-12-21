//! A pair (GC stage 5b, #1054; `PRD/GC_PRD.md` §5, §7, §10 and §11.3): two
//! words in a granule of the heap's small-object space, named by its
//! address. Every pair is here since 5b.5, which deleted the pair arena;
//! the accessors were built beside the arena's at 5b.2, as twins, and took
//! their names at the move.
//!
//! **The word.** A pair's word is its granule's address with the
//! transitional pair tag, `011`, in its low bits (bit 3 is clear, since a
//! granule is 16-aligned), and in a check build the granule's stamp in bits
//! 48–63 (5b.1 PR 3, ruling T2-1 (a) on #1052). Only [`Heap::alloc_pair`]
//! makes one. Core's layout table aliases `011` to its pair kind
//! (`heap/layouts.rs`, 5b.5), so the marker follows it into the blocks.
//!
//! **What each accessor checks.** It reaches the pair's two words as
//! `HeapSlot`s through `Regions::granule_slots_of`, whose pointers are the
//! reservation's base with the word's address (§2 decision 4), and which
//! refuses, in every build, an address that is not a granule of the data,
//! with one check for both words: the release
//! build's range check at the trust boundary (§11.3), where a forged or
//! stale word would otherwise become a pointer. A check build also refuses
//! a word whose stamp is not its granule's (`Regions::check_stamp`), the
//! block side of #621's slot checks, and asserts that no word an accessor
//! reads is `GC_POISON`, 5b.1's accessor assertion.
//!
//! **Allocation.** [`Heap::alloc_pair`] takes 16 B from the spaces for the
//! heap's carrier, bound to its collector when the heap was made
//! (`Carrier::new_bound`), then writes the car and the cdr as initializing
//! stores: the object is young and no one has seen it (§10), so the stores
//! owe no barrier. It charges the account 16 B, as the arena's slot did:
//! core counts every pair in Rust, so the trigger needs no slow path of
//! the region's (5b.5).

use super::{GC_CHECK, Heap, PAIR_SLOT_BYTES, check_storable};
use crate::tagged_value::TaggedValue;
use patina_gc::space::blocks::Regions;
use patina_gc::{GC_POISON, HeapSlot, Word};

/// A pair's tag: `011`, the transitional tag map's (`PRD/GC_PRD.md` §5),
/// whose bit 2 is clear, aliased to the pair kind in core's layout table.
const PAIR_TAG: u64 = 0b011;

/// The panic of an accessor that read `GC_POISON`.
#[cold]
#[inline(never)]
#[track_caller]
fn read_poison(ptr: TaggedValue) -> ! {
    panic!(
        "a pair {:#018x} holds GC_POISON: a stale reference read granules the poisoning sweep \
         freed (5b.1)",
        ptr.raw()
    )
}

impl Heap {
    /// The heap's carved reservation.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out ([`Heap::take_region`]).
    #[inline(always)]
    pub(crate) fn regions(&self) -> &Regions {
        match self.region.as_ref() {
            Some(region) => region.spaces().regions(),
            None => collector_out(),
        }
    }

    /// The car's and the cdr's slots of the pair `ptr` names.
    ///
    /// # Panics
    ///
    /// In a check build, where `ptr` is stale; in every build, where its
    /// address is not in the reservation's data.
    #[inline(always)]
    #[track_caller]
    fn pair_slots(&self, ptr: TaggedValue) -> (&HeapSlot, &HeapSlot) {
        debug_assert!(ptr.is_pair());
        let regions = self.regions();
        let word = ptr.to_word();
        regions.check_stamp(word);
        regions.granule_slots_of(word)
    }

    /// The value `slot`, a word of the pair `ptr`, holds; in a check build,
    /// refused where it is `GC_POISON`.
    #[inline(always)]
    #[track_caller]
    fn read_pair_word(ptr: TaggedValue, slot: &HeapSlot) -> TaggedValue {
        let word = slot.load();
        if GC_CHECK && word == GC_POISON {
            read_poison(ptr);
        }
        // SAFETY: a word of a pair `alloc_pair` made, which only these
        // accessors write, each with a value of this heap (`to_word`).
        unsafe { TaggedValue::from_word(word) }
    }

    /// Allocate a new pair (cons cell) in the small-object space.
    ///
    /// Callers may hold partial structures in Rust locals across `alloc_*`
    /// calls: collection runs only at the backend loops' safe points, never
    /// inside allocation (see `docs/GC_DESIGN.md` §6), so such partials
    /// need no GC root.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out, which allocates nothing.
    #[inline]
    pub fn alloc_pair(&mut self, car: TaggedValue, cdr: TaggedValue) -> TaggedValue {
        check_storable(car, "pair");
        check_storable(cdr, "pair");
        self.note_alloc(PAIR_SLOT_BYTES);
        self.pairs_since_gc += 1;
        let Some(region) = self.region.as_ref() else {
            collector_out()
        };
        // SAFETY: the heap's carrier, bound to this collector when the heap
        // was made (`Carrier::new_bound`), and never unbound.
        let granule = unsafe { region.alloc_bound(&self.mutator, 16) }.cast::<Word>();
        // SAFETY: initializing stores into the granule `alloc` just took
        // for this heap's carrier: 16 bytes of the data, aligned to 16,
        // reached through the reservation's provenance, and named by no
        // word until this one is made (the raw access `HeapSlot::at`'s
        // contract allows for an object's words written as it is made).
        // Through slots, the range check was a tenth of `cons` (5b.5).
        unsafe {
            granule.write(car.to_word());
            granule.add(1).write(cdr.to_word());
        }
        let regions = region.spaces().regions();
        let word = regions.stamped(Word::from_raw(granule.addr().get() as u64 | PAIR_TAG));
        // SAFETY: the word names the pair just made in this heap's spaces,
        // stamped as its granule is.
        let pair = unsafe { TaggedValue::from_word(word) };
        #[cfg(feature = "gc-census")]
        self.census_alloc(pair);
        pair
    }

    /// Get pair contents
    #[inline(always)]
    #[track_caller]
    pub fn get_pair(&self, ptr: TaggedValue) -> (TaggedValue, TaggedValue) {
        let (car, cdr) = self.pair_slots(ptr);
        (
            Self::read_pair_word(ptr, car),
            Self::read_pair_word(ptr, cdr),
        )
    }

    /// Whether `word` names a live pair in the generation it was made in
    /// (#621): false for a stale stamp in a check build, a granule freed
    /// and maybe reused since; true in a plain release build, which keeps
    /// no generations. For a check build's own checks that a table outside
    /// the heap names no freed pair (`PlaceholderList::check_swept`, #836),
    /// which report with their own message where the accessors would panic
    /// with the stale-reference check's.
    pub(crate) fn pair_is_live(&self, word: TaggedValue) -> bool {
        debug_assert!(word.is_pair());
        self.regions().stale_stamp(word.to_word()).is_none()
    }

    /// Get car of a pair
    #[inline(always)]
    #[track_caller]
    pub fn car(&self, ptr: TaggedValue) -> TaggedValue {
        let (car, _) = self.pair_slots(ptr);
        Self::read_pair_word(ptr, car)
    }

    /// Get cdr of a pair
    #[inline(always)]
    #[track_caller]
    pub fn cdr(&self, ptr: TaggedValue) -> TaggedValue {
        let (_, cdr) = self.pair_slots(ptr);
        Self::read_pair_word(ptr, cdr)
    }

    /// Set car of a pair (for set-car!)
    #[inline(always)]
    #[track_caller]
    pub(crate) fn set_car(&mut self, ptr: TaggedValue, value: TaggedValue) {
        check_storable(value, "pair");
        crate::census::store(crate::census::Site::SetCar, Some(ptr), value);
        self.pair_slots(ptr).0.store(value.to_word());
    }

    /// Set cdr of a pair (for set-cdr!)
    #[inline(always)]
    #[track_caller]
    pub(crate) fn set_cdr(&mut self, ptr: TaggedValue, value: TaggedValue) {
        check_storable(value, "pair");
        crate::census::store(crate::census::Site::SetCdr, Some(ptr), value);
        self.pair_slots(ptr).1.store(value.to_word());
    }

    /// Store `value` into a binding cell's value word (#834,
    /// `binding_record.rs`): the funnel's checks, then the census at `site`
    /// with the cell as holder. Every store into a cell names its site: the
    /// cell may be old and the value young, an old-to-young edge stage 7's
    /// barrier must see. A cell is a pair, but this is not `set-car!`, so it
    /// never counts as `SetCar`.
    #[inline(always)]
    #[track_caller]
    pub(crate) fn store_cell(
        &mut self,
        cell: TaggedValue,
        value: TaggedValue,
        site: crate::census::Site,
    ) {
        check_storable(value, "binding cell");
        crate::census::store(site, Some(cell), value);
        self.pair_slots(cell).0.store(value.to_word());
    }

    /// Re-point a binding record at `cell` (#834, `binding_record.rs`).
    /// Logged at `EnvRecordRepoint` with the record as holder: the record
    /// may be old and the cell young, an old-to-young edge stage 7's barrier
    /// must see.
    #[inline]
    #[track_caller]
    pub(crate) fn set_record_cell(&mut self, record: TaggedValue, cell: TaggedValue) {
        debug_assert!(crate::binding_record::BindingCell::is_cell(cell));
        if GC_CHECK {
            self.regions().check_stamp(cell.to_word());
        }
        crate::census::store(crate::census::Site::EnvRecordRepoint, Some(record), cell);
        self.pair_slots(record).0.store(cell.to_word());
    }

    /// A read-through record (#835), or a placeholder (#836), becomes a
    /// record of its own over `cell` (`Record::adopt`): the cell in its car,
    /// logged at `EnvRecordRepoint` as any re-point is, then the flags fixnum
    /// 0 in its cdr where its parent's record or its placeholder flag was,
    /// logged at the same site as an immediate store.
    #[inline]
    #[track_caller]
    pub(crate) fn adopt_record(&mut self, record: TaggedValue, cell: TaggedValue) {
        self.set_record_cell(record, cell);
        let flags = TaggedValue::fixnum(0);
        crate::census::store(crate::census::Site::EnvRecordRepoint, Some(record), flags);
        self.pair_slots(record).1.store(flags.to_word());
    }
}

/// The panic of a pair read while a collection has the collector out, out
/// of line so that the accessors inline into the VM's dispatch (5b.5).
#[cold]
#[inline(never)]
#[track_caller]
pub(super) fn collector_out() -> ! {
    panic!("the heap's collector is out for a collection")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::cx::{PairCar, PairCdr};
    use crate::heap::new_shared_heap;
    use crate::{GcDriver, Instance, Value};
    use patina_gc::Address;

    fn fixnum(n: i64) -> TaggedValue {
        TaggedValue::fixnum(n)
    }

    /// `word` with its stamp moved one on: what a reference to a pair freed
    /// and allocated over would carry, in a check build.
    fn restamped(word: TaggedValue) -> TaggedValue {
        // SAFETY: a forged word, read only by an accessor that must refuse
        // it.
        unsafe {
            TaggedValue::from_word(Word::from_raw(word.raw() ^ (1 << patina_gc::STAMP_SHIFT)))
        }
    }

    #[test]
    fn a_pair_is_a_granule_of_the_reservation_s_data() {
        let mut heap = Heap::new();
        let pair = heap.alloc_pair(fixnum(1), TaggedValue::NULL);
        assert!(pair.is_pair() && pair.is_heap_pointer());
        let address = Address::of_word(pair.to_word()).get();
        assert!(heap.reservation_range.contains(&address));
        assert!(heap.regions().block_of(Address::new(address)).is_some());
        assert_eq!(address % 16, 0);
        assert_eq!(pair.raw() & 0xF, PAIR_TAG);
        assert_eq!(
            pair.raw() >> patina_gc::STAMP_SHIFT,
            if GC_CHECK { 1 } else { 0 },
            "stamped in a check build only"
        );
    }

    #[test]
    fn every_accessor_reads_and_writes_a_pair() {
        let mut heap = Heap::new();
        let pair = heap.alloc_pair(fixnum(1), fixnum(2));
        let other = heap.alloc_pair(fixnum(3), TaggedValue::NULL);
        assert_eq!(heap.get_pair(pair), (fixnum(1), fixnum(2)));
        assert_eq!(
            (heap.car(other), heap.cdr(other)),
            (fixnum(3), TaggedValue::NULL)
        );
        assert!(heap.pair_is_live(pair));

        heap.set_car(pair, other);
        heap.set_cdr(pair, TaggedValue::TRUE);
        assert_eq!(heap.get_pair(pair), (other, TaggedValue::TRUE));
        assert_eq!(
            heap.get_pair(other),
            (fixnum(3), TaggedValue::NULL),
            "untouched"
        );

        // A record over a cell, both pairs (#834's shape): the cell's
        // value, the record re-pointed, then adopted.
        let cell = heap.alloc_pair(fixnum(10), TaggedValue::NULL);
        let record = heap.alloc_pair(cell, TaggedValue::TRUE);
        heap.store_cell(cell, fixnum(11), crate::census::Site::EnvSetSlot);
        assert_eq!(heap.car(cell), fixnum(11));
        let next = heap.alloc_pair(fixnum(12), TaggedValue::NULL);
        heap.set_record_cell(record, next);
        assert_eq!(heap.get_pair(record), (next, TaggedValue::TRUE));
        heap.adopt_record(record, cell);
        assert_eq!(heap.get_pair(record), (cell, fixnum(0)));
    }

    #[test]
    fn both_funnel_slots_store_into_a_pair() {
        let heap = new_shared_heap();
        let pair = heap
            .borrow_mut()
            .alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        let instance = Instance::default();
        let mut driver = GcDriver::acquire(&heap).unwrap();
        driver.mutate(&instance, |cx| {
            // SAFETY: the word is live in the context's heap for the
            // test's extent.
            let pair = unsafe { Value::from_tagged(pair) };
            cx.store(PairCar(pair), Value::fixnum(1));
            cx.store(PairCdr(pair), Value::fixnum(2));
        });
        drop(driver);
        assert_eq!(heap.borrow().get_pair(pair), (fixnum(1), fixnum(2)));
    }

    /// The release build's range check at the trust boundary (§11.3): a
    /// pair word whose address is outside the reservation's data is refused
    /// where it would become a pointer, in every build. In CI's controls
    /// step on the plain release build.
    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn a_word_outside_the_reservation_is_refused_in_every_build() {
        let heap = Heap::new();
        let below = heap.regions().data_base().get() as u64 - 64;
        // SAFETY: a forged word, read only by an accessor that must refuse
        // it.
        let forged = unsafe { TaggedValue::from_word(Word::from_raw(below | PAIR_TAG)) };
        heap.car(forged);
    }

    /// 5b.1's stamp at an accessor: a pair whose word carries a stamp not
    /// its granule's is refused, and not live.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the stamp is a check build's"
    )]
    #[should_panic(expected = "a stale reference")]
    fn a_stale_pair_is_refused_by_its_accessors() {
        let mut heap = Heap::new();
        let pair = heap.alloc_pair(fixnum(1), fixnum(2));
        let stale = restamped(pair);
        assert!(heap.pair_is_live(pair) && !heap.pair_is_live(stale));
        heap.car(stale);
    }

    /// 5b.1's accessor assertion: an accessor that reads `GC_POISON`
    /// panics, in a check build.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the poison is a check build's"
    )]
    #[should_panic(expected = "holds GC_POISON")]
    fn an_accessor_refuses_to_read_gc_poison() {
        let mut heap = Heap::new();
        let pair = heap.alloc_pair(fixnum(1), fixnum(2));
        let at = Address::new(Address::of_word(pair.to_word()).get() + 8);
        heap.regions().slot(at).store(GC_POISON);
        heap.cdr(pair);
    }

    /// A pair's identity hash is a mix of its address (5b.3, #1054), which
    /// `heap_index` would have cut to 32 bits or refused: the same for
    /// every copy, apart for two pairs, and blind to the stamp, so that a
    /// check build hashes as a release build does.
    #[test]
    fn a_pair_hashes_by_its_address_and_not_its_stamp() {
        let mut heap = Heap::new();
        let pair = heap.alloc_pair(fixnum(1), fixnum(2));
        let other = heap.alloc_pair(fixnum(1), fixnum(2));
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

    /// A pair prints what it names, its address over 8, where an arena
    /// object prints its index: `{:?}` and `{}` read no index, which a pair
    /// has none of, and a check build's `heap_index` would refuse (5b.5,
    /// #1054).
    #[test]
    fn a_pair_prints_its_address_and_reads_no_index() {
        let mut heap = Heap::new();
        let pair = heap.alloc_pair(fixnum(1), fixnum(2));
        let bits = Address::of_word(pair.to_word()).get() as u64 >> 3;
        assert!(format!("{pair:?}").starts_with(&format!("TaggedValue::pair({bits}")));
        assert_eq!(format!("{pair}"), format!("#<pair:{bits}>"));
    }

    /// `heap_index` refuses a pair's word in a check build: its bits
    /// between an index and a stamp are set (#1053), the reservation being
    /// placed between 2³⁶ and 2⁴⁸. Under Miri it is an allocation with no
    /// placement, whose address may have them clear.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "the check is a check build's"
    )]
    #[cfg_attr(miri, ignore = "Miri's reservation is an allocation with no placement")]
    #[should_panic(expected = "is not an arena index")]
    fn an_index_read_refuses_a_pair() {
        let mut heap = Heap::new();
        let pair = heap.alloc_pair(fixnum(1), fixnum(2));
        pair.heap_index();
    }
}
