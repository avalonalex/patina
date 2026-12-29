//! A VM closure (GC stage 5c.4, #1055; `PRD/GC_PRD.md` §5 and §6): its
//! code descriptor's word, then its free variables, in the heap's
//! small-object space, with no header, named by its address. Every closure
//! is here since 5c.4, which deleted its arena variant.
//!
//! **The word.** The object's address with the tag `0101`, §5's
//! procedure tag, and in a check build its granule's stamp in bits 48–63, as
//! a pair's (`heap/block_pairs.rs`). Only the allocation makes one.
//!
//! **The length.** A closure has as many words after its descriptor's as
//! the descriptor's `meta` counts (`ClosureCounts`, `heap/block_code.rs`),
//! which the collector reads to size it (the kind's `length:` clause). So
//! a closure is made only of a descriptor whose counts are its own, which
//! the allocation asserts in every build. Past the space's 8 KiB, 1,023
//! free variables, a closure keeps them all in a vector, its one word after
//! the descriptor's: its descriptor counts one word and none in place, and
//! the accessors read the vector.
//!
//! **What each accessor checks.** Every build refuses a word whose address
//! is not in the reservation's data, at the trust boundary (§11.3), and
//! reads the descriptor's `meta` and each free variable through slots that
//! are range-checked too; a free variable it reads in place is below its
//! descriptor's count. A check build also refuses a stale stamp, #621's
//! block side, and a word that is `GC_POISON`, as the pair accessors do.
//!
//! **Allocation.** [`Heap::alloc_vm_closure`] validates the descriptor in
//! every build (`Heap::code_start`); [`Heap::alloc_vm_closure_unchecked`],
//! the VM's `MakeClosure`, reads its counts unchecked in a plain release
//! build, as the VM's other reads of a descriptor it knows is live. Either
//! takes the bytes from the spaces for the heap's carrier and writes every
//! word as an initializing store: the descriptor, the free variables, and
//! fixnum 0 in the padding (Invariant W). The closure is young and no one
//! has seen it (§10), so the stores owe no barrier. It charges the account
//! the closure's bytes, and core counts its closures as it counts its
//! pairs, kept by a major (the marker's count by kind) and made since.

use super::block_code::{ClosureCounts, META};
use super::block_objects::Lane;
use super::layouts::Closure;
use super::{GC_CHECK, Heap, check_storable};
use crate::census::Site;
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, GC_POISON, HeapSlot, Word};

const CLOSURE_TAG: u64 = TaggedValue::TAG_CLOSURE;

/// The bytes a closure of `words` words after its descriptor's takes: §6's
/// `8 + 8n`, rounded up to a granule.
#[inline(always)]
pub(crate) const fn closure_bytes(words: usize) -> usize {
    match Closure::LAYOUT.size_for(words) {
        Some(bytes) => bytes,
        None => panic!("a closure of more words than a header holds"),
    }
}

/// The panic of a closure made of a descriptor whose count is not its own.
#[cold]
#[inline(never)]
#[track_caller]
fn closure_of_another_count(nfree: usize, counts: ClosureCounts) -> ! {
    panic!("a closure of {nfree} free variables of a descriptor that counts {counts:?}")
}

/// The panic of an accessor that read `GC_POISON`.
#[cold]
#[inline(never)]
#[track_caller]
fn read_poison(closure: TaggedValue) -> ! {
    panic!(
        "a closure {:#018x} holds GC_POISON: a stale reference read granules the poisoning \
         sweep freed (5b.1)",
        closure.raw()
    )
}

/// The value `slot`, a word of the closure `closure`, holds; in a check
/// build, refused where it is `GC_POISON`.
#[inline(always)]
#[track_caller]
fn read_closure_word(closure: TaggedValue, slot: &HeapSlot) -> TaggedValue {
    let word = slot.load();
    if GC_CHECK && word == GC_POISON {
        read_poison(closure);
    }
    // SAFETY: a word of a closure the allocation made, which only these
    // accessors write, each with a value of this heap (`to_word`).
    unsafe { TaggedValue::from_word(word) }
}

impl Heap {
    /// Allocate a VM closure of the code whose descriptor is `code`, with
    /// `free_vars`: as many as the code captures, which its descriptor
    /// counts (5c.4, #1055).
    ///
    /// Callers may hold partial structures in Rust locals across `alloc_*`
    /// calls: collection runs only at the backend loops' safe points, never
    /// inside allocation (`docs/GC_DESIGN.md` §6).
    ///
    /// # Panics
    ///
    /// Where `code` is not a live descriptor of this heap, or its count is
    /// not `free_vars.len()`; while a collection has the collector out.
    pub fn alloc_vm_closure(&self, code: TaggedValue, free_vars: &[TaggedValue]) -> TaggedValue {
        let counts = self
            .closure_counts(code)
            .unwrap_or_else(|| panic!("a closure of {code:?}, which is no live descriptor"));
        self.alloc_closure_with(code, counts, free_vars.len(), |i| free_vars[i])
    }

    /// [`Heap::alloc_vm_closure`] of a descriptor known to be live, which
    /// it reads with no validation in a plain release build, and of the
    /// `nfree` free variables `free_var` answers, in order, written into
    /// the closure as it is made: the VM's `MakeClosure`, whose descriptor
    /// is one of its running code's constants, and whose free variables are
    /// its frame's registers.
    ///
    /// # Safety
    ///
    /// `code` is a live descriptor of this heap. A check build checks it.
    ///
    /// # Panics
    ///
    /// Where the descriptor's count is not `nfree`; while a collection has
    /// the collector out.
    #[inline]
    pub unsafe fn alloc_vm_closure_unchecked(
        &self,
        code: TaggedValue,
        nfree: usize,
        free_var: impl FnMut(usize) -> TaggedValue,
    ) -> TaggedValue {
        // SAFETY: the caller's.
        let counts = unsafe { self.closure_counts_unchecked(code) };
        self.alloc_closure_with(code, counts, nfree, free_var)
    }

    /// The allocation both makers share, of `code`, whose counts are
    /// `counts`, and the `nfree` free variables `free_var` answers.
    #[inline(always)]
    fn alloc_closure_with(
        &self,
        code: TaggedValue,
        counts: ClosureCounts,
        nfree: usize,
        mut free_var: impl FnMut(usize) -> TaggedValue,
    ) -> TaggedValue {
        // The collector sizes the closure by its descriptor's count: one
        // that is not its own would have it trace past the closure, or stop
        // short of its free variables.
        if counts != ClosureCounts::of(nfree) {
            closure_of_another_count(nfree, counts);
        }
        // Past the space's largest object, every free variable in a vector,
        // the closure's one word after its descriptor's.
        let spill = if counts.spills() {
            Some(self.alloc_vector_with(nfree, |i| {
                let value = free_var(i);
                if GC_CHECK {
                    check_storable(value, "closure's free variable");
                }
                value
            }))
        } else {
            None
        };
        let bytes = closure_bytes(counts.words);
        let regions = self.regions();
        let start = self.alloc_bytes(bytes, Lane::Apart).cast::<u64>();
        // SAFETY: initializing stores into the `bytes` bytes `alloc_bytes`
        // just took for this heap's carrier: 16-aligned, of the data,
        // reached through the reservation's provenance, and named by no word
        // until this one is made (the raw access `HeapSlot::at`'s contract
        // allows for an object's words written as it is made). `bytes` is
        // the layout's size for `counts.words` words after the descriptor's,
        // so every word below is inside it; a word past the last is
        // padding, which `size_for` rounded up to a granule, and holds
        // fixnum 0.
        unsafe {
            start.write(code.raw());
            match spill {
                Some(vector) => start.add(1).write(vector.raw()),
                None => {
                    for i in 0..counts.words {
                        let value = free_var(i);
                        if GC_CHECK {
                            check_storable(value, "closure's free variable");
                        }
                        start.add(1 + i).write(value.raw());
                    }
                }
            }
            if counts.words.is_multiple_of(2) {
                start.add(1 + counts.words).write(0);
            }
        }
        let word = regions.stamped(Word::from_raw(start.addr().get() as u64 | CLOSURE_TAG));
        // SAFETY: the word names the closure just made in this heap's
        // spaces, stamped as its granule is.
        let closure = unsafe { TaggedValue::from_word(word) };
        #[cfg(feature = "gc-census")]
        self.census_alloc_closure(closure, nfree, bytes);
        closure
    }

    /// The descriptor's slot of the closure `closure` names, and its
    /// address: its address checked to be in the data in every build, and
    /// its stamp in a check build. `None` for any other word.
    ///
    /// # Panics
    ///
    /// In a check build, where `closure` is stale; in every build, where a
    /// closure's word has an address outside the data.
    #[inline(always)]
    #[track_caller]
    fn closure_start(&self, closure: TaggedValue) -> Option<(&HeapSlot, Address)> {
        if !closure.is_closure() {
            return None;
        }
        let regions = self.regions();
        let word = closure.to_word();
        regions.check_stamp(word);
        let (code, _) = regions.granule_slots_of(word);
        Some((code, Address::of_word(word)))
    }

    /// The counts the descriptor `desc`, a closure's word 0, holds, read
    /// through a range-checked slot of its `meta`.
    #[inline(always)]
    pub(super) fn counts_of_code(&self, desc: TaggedValue) -> ClosureCounts {
        let at = Address::new(Address::of_word(desc.to_word()).get() + META);
        Heap::counts_in(self.regions().word_slot(at).load().raw())
    }

    /// Whether `tv` is a VM closure.
    #[inline]
    pub fn is_vm_closure(&self, tv: TaggedValue) -> bool {
        self.closure_start(tv).is_some()
    }

    /// The code descriptor of a VM closure, without its free variables: the
    /// call path's accessor. `None` for anything but a closure.
    #[inline(always)]
    #[track_caller]
    pub fn get_vm_closure_code(&self, closure: TaggedValue) -> Option<TaggedValue> {
        let (code, _) = self.closure_start(closure)?;
        Some(read_closure_word(closure, code))
    }

    /// A VM closure's descriptor and free variables, copied out: for the
    /// cold readers, the formatters and the tracer. `None` for anything but
    /// a closure.
    pub fn get_vm_closure(&self, closure: TaggedValue) -> Option<(TaggedValue, Vec<TaggedValue>)> {
        let (code_slot, start) = self.closure_start(closure)?;
        let code = read_closure_word(closure, code_slot);
        let counts = self.counts_of_code(code);
        let free = if counts.spills() {
            let vector = self.closure_spill(closure, start);
            self.vector_elements(vector).to_vec()
        } else {
            let regions = self.regions();
            (0..counts.inline)
                .map(|i| {
                    let at = Address::new(start.get() + 8 * (1 + i));
                    read_closure_word(closure, regions.word_slot(at))
                })
                .collect()
        };
        Some((code, free))
    }

    /// Read one free variable of a VM closure: `None` if `closure` is not
    /// a closure or `slot` is past its last.
    ///
    /// Inlined always: the VM's dispatch reads a free variable through it
    /// on every closure reference (5a.12c's budget, #1053).
    #[inline(always)]
    #[track_caller]
    pub fn get_vm_closure_free_var(
        &self,
        closure: TaggedValue,
        slot: usize,
    ) -> Option<TaggedValue> {
        let (code, start) = self.closure_start(closure)?;
        let counts = self.counts_of_code(read_closure_word(closure, code));
        if slot < counts.inline {
            let at = Address::new(start.get() + 8 * (1 + slot));
            return Some(read_closure_word(closure, self.regions().word_slot(at)));
        }
        self.spilled_free_var(closure, start, counts, slot)
    }

    /// Free variable `slot` of the closure `closure`, whose code captures
    /// `nfree`: [`Heap::get_vm_closure_free_var`] for one known to be live,
    /// with no validation in a plain release build. The VM's `LoadClosure`,
    /// whose closure its frame roots, and whose slot was checked when the
    /// code was loaded (#1422).
    ///
    /// # Safety
    ///
    /// `closure` is a live VM closure of this heap, of code that captures
    /// `nfree` free variables, and `slot < nfree`. A check build checks it.
    #[inline(always)]
    #[track_caller]
    pub unsafe fn vm_closure_free_var_unchecked(
        &self,
        closure: TaggedValue,
        nfree: usize,
        slot: usize,
    ) -> TaggedValue {
        let start = Address::of_word(closure.to_word());
        if GC_CHECK {
            let of = self.closure_start(closure).map(|(code, _)| {
                let counts = self.counts_of_code(read_closure_word(closure, code));
                (counts == ClosureCounts::of(nfree), slot < nfree)
            });
            assert_eq!(
                of,
                Some((true, true)),
                "free variable {slot} of {nfree} of {closure:?}"
            );
        }
        if nfree > ClosureCounts::MAX_INLINE {
            let counts = ClosureCounts::of(nfree);
            return (self.spilled_free_var(closure, start, counts, slot))
                .expect("a slot of the closure's");
        }
        let at = Address::new(start.get() + 8 * (1 + slot));
        // SAFETY: the caller's contract: word `1 + slot` of a live closure of
        // this heap's blocks, reached through the reservation's provenance,
        // and read as every accessor of the blocks reads a word.
        read_closure_word(closure, unsafe { HeapSlot::at(self.reservation_base, at) })
    }

    /// How far from its closure's address free variable `slot` is, where the
    /// closure's code captures `nfree` and so holds them in place: for compiled
    /// code (#1441), which reads it there.
    pub fn free_variable_offset(nfree: usize, slot: usize) -> Option<usize> {
        (nfree <= ClosureCounts::MAX_INLINE && slot < nfree).then(|| 8 * (1 + slot))
    }

    /// [`Heap::get_vm_closure_free_var`] past the free variables in place:
    /// a spilled closure's, from its vector; `None` for any other.
    #[cold]
    #[inline(never)]
    fn spilled_free_var(
        &self,
        closure: TaggedValue,
        start: Address,
        counts: ClosureCounts,
        slot: usize,
    ) -> Option<TaggedValue> {
        if !counts.spills() {
            return None;
        }
        let vector = self.closure_spill(closure, start);
        self.vector_get(vector, slot)
    }

    /// A spilled closure's vector, its one word after its descriptor's.
    fn closure_spill(&self, closure: TaggedValue, start: Address) -> TaggedValue {
        let vector = read_closure_word(
            closure,
            self.regions().word_slot(Address::new(start.get() + 8)),
        );
        assert!(
            vector.is_vector(),
            "a spilled closure {:#018x} holds no vector",
            closure.raw()
        );
        vector
    }

    /// The bytes the closure `closure` takes in the blocks: its size by its
    /// descriptor's count, as the marker's count by kind sees it.
    ///
    /// # Panics
    ///
    /// Where `closure` is not a closure.
    #[cfg(test)]
    pub(crate) fn closure_size(&self, closure: TaggedValue) -> usize {
        let code = self
            .get_vm_closure_code(closure)
            .expect("the size of a closure");
        closure_bytes(self.counts_of_code(code).words)
    }

    /// The object trace of the closure `closure`, for the walks that trace
    /// by `trace_children`: the reference marker's and the verifier's. A major of the heap's collector traces a closure by the
    /// layout table instead, its descriptor as its one field and its free
    /// variables as its tail, sized by the descriptor's count (the kind's
    /// `length:` clause), which this matches: the descriptor, then every
    /// word after it, a spilled closure's vector among them.
    pub(crate) fn trace_vm_closure<E: super::gc::ObjectEdges + ?Sized>(
        &self,
        edges: &mut E,
        closure: TaggedValue,
    ) {
        let Some((code_slot, start)) = self.closure_start(closure) else {
            return;
        };
        let code = read_closure_word(closure, code_slot);
        edges.value(code);
        let regions = self.regions();
        for i in 0..self.counts_of_code(code).words {
            let at = Address::new(start.get() + 8 * (1 + i));
            edges.value(read_closure_word(closure, regions.word_slot(at)));
        }
    }

    /// Write one free variable of a VM closure, through the store funnel
    /// (`Cx::store`'s `ClosureFree`). `false` if `closure` is not a closure
    /// or `slot` is past its last.
    #[inline]
    pub(crate) fn set_vm_closure_free_var(
        &self,
        closure: TaggedValue,
        slot: usize,
        val: TaggedValue,
    ) -> bool {
        let Some((code, start)) = self.closure_start(closure) else {
            return false;
        };
        let counts = self.counts_of_code(read_closure_word(closure, code));
        if slot < counts.inline {
            check_storable(val, "closure's free variable");
            crate::census::store(Site::ClosureFreeVar, Some(closure), val);
            let at = Address::new(start.get() + 8 * (1 + slot));
            self.store_word(self.regions().word_slot(at), val);
            return true;
        }
        if !counts.spills() {
            return false;
        }
        let vector = self.closure_spill(closure, start);
        if slot >= self.vector_len(vector) {
            return false;
        }
        self.vector_store(Site::ClosureFreeVar, vector, slot, val);
        true
    }
}

#[cfg(all(test, any(debug_assertions, feature = "gc-check")))]
impl Heap {
    /// The vector that a closure of too many free variables keeps them in.
    pub(super) fn closure_spilled(&self, closure: TaggedValue) -> Option<TaggedValue> {
        let (code, start) = self.closure_start(closure)?;
        let counts = self.counts_of_code(read_closure_word(closure, code));
        counts.spills().then(|| self.closure_spill(closure, start))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link_table::LinkTable;

    /// A descriptor of no constants whose closures capture `nfree`.
    fn code(heap: &mut Heap, nfree: u16) -> TaggedValue {
        heap.alloc_vm_code(Box::new(()), 0, Box::new([]), 1, LinkTable::empty(), nfree)
    }

    /// A closure's words, its free variables read back one by one and as a
    /// whole, its descriptor, and its bytes in the space and the account.
    #[test]
    fn a_closure_holds_its_free_variables_after_its_descriptor() {
        let mut heap = Heap::new();
        for n in [0usize, 1, 2, 3, 7] {
            let desc = code(&mut heap, n as u16);
            let free: Vec<TaggedValue> = (0..n).map(|k| TaggedValue::fixnum(k as i64)).collect();
            let closure = heap.alloc_vm_closure(desc, &free);
            assert!(closure.is_closure() && heap.is_vm_closure(closure));
            assert_eq!(closure.raw() & 0xF, 0b0101, "{n}");
            assert_eq!(heap.get_vm_closure_code(closure), Some(desc));
            for (k, &v) in free.iter().enumerate() {
                assert_eq!(heap.get_vm_closure_free_var(closure, k), Some(v));
                // SAFETY: a live closure of `n`, and one of them.
                let read = unsafe { heap.vm_closure_free_var_unchecked(closure, n, k) };
                assert_eq!(read, v);
            }
            assert_eq!(heap.get_vm_closure_free_var(closure, n), None);
            assert_eq!(heap.get_vm_closure(closure), Some((desc, free)));
            assert_eq!(closure_bytes(n), (8 + 8 * n).next_multiple_of(16));
        }
        assert!(!heap.is_vm_closure(TaggedValue::fixnum(3)));
        assert_eq!(heap.get_vm_closure_code(TaggedValue::NULL), None);
    }

    /// A store through the funnel's slot writes the word in place, and one
    /// past the last free variable writes nothing.
    #[test]
    fn a_free_variable_is_written_in_place() {
        let mut heap = Heap::new();
        let desc = code(&mut heap, 2);
        let closure = heap.alloc_vm_closure(desc, &[TaggedValue::TRUE, TaggedValue::FALSE]);
        let pair = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        assert!(heap.set_vm_closure_free_var(closure, 1, pair));
        assert_eq!(heap.get_vm_closure_free_var(closure, 1), Some(pair));
        assert!(!heap.set_vm_closure_free_var(closure, 2, pair));
        assert!(!heap.set_vm_closure_free_var(TaggedValue::NULL, 0, pair));
    }

    /// A closure of more free variables than the space's 8 KiB holds keeps
    /// them in a vector, one word after its descriptor's, until the
    /// large-object space (#1056); read and written as any other.
    #[test]
    fn a_closure_past_the_space_s_largest_object_spills_into_a_vector() {
        let mut heap = Heap::new();
        let n = ClosureCounts::MAX_INLINE + 2;
        let desc = code(&mut heap, n as u16);
        let free: Vec<TaggedValue> = (0..n).map(|k| TaggedValue::fixnum(k as i64)).collect();
        let closure = heap.alloc_vm_closure(desc, &free);
        assert_eq!(
            heap.get_vm_closure_free_var(closure, n - 1),
            Some(free[n - 1])
        );
        // SAFETY: a live closure of `n`, and the last of them.
        let read = unsafe { heap.vm_closure_free_var_unchecked(closure, n, n - 1) };
        assert_eq!(read, free[n - 1]);
        assert_eq!(heap.get_vm_closure_free_var(closure, n), None);
        assert!(heap.set_vm_closure_free_var(closure, 0, TaggedValue::TRUE));
        assert_eq!(
            heap.get_vm_closure_free_var(closure, 0),
            Some(TaggedValue::TRUE)
        );
        let (_, all) = heap.get_vm_closure(closure).unwrap();
        assert_eq!((all.len(), all[1]), (n, free[1]));
        // The closure itself is its descriptor and the vector.
        assert_eq!(closure_bytes(ClosureCounts::of(n).words), 16);
        // The most in place fills the space's largest object, and spills
        // nothing.
        let most = ClosureCounts::MAX_INLINE;
        let desc = code(&mut heap, most as u16);
        let closure = heap.alloc_vm_closure(desc, &free[..most]);
        assert_eq!(
            heap.get_vm_closure_free_var(closure, most - 1),
            Some(free[most - 1])
        );
        assert!(!ClosureCounts::of(most).spills());
    }

    /// Closures are made in blocks apart from the pairs', which stay a
    /// granule apart however many closures come between them (5c.4,
    /// #1055): closures mostly die young, and their garbage would otherwise
    /// leave the pairs a program keeps spread thin.
    #[test]
    fn closures_leave_no_gaps_between_pairs() {
        let mut heap = Heap::new();
        let desc = code(&mut heap, 2);
        let mut last: Option<Address> = None;
        for k in 0..200 {
            let pair = heap.alloc_pair(TaggedValue::fixnum(k), TaggedValue::NULL);
            let closure = heap.alloc_vm_closure(desc, &[pair, TaggedValue::NULL]);
            let at = Address::of_word(pair.to_word());
            if let Some(last) = last
                && at.get() / patina_gc::space::blocks::BLOCK
                    == last.get() / patina_gc::space::blocks::BLOCK
            {
                assert_eq!(at.get() - last.get(), 16, "pair {k}");
            }
            assert_ne!(
                Address::of_word(closure.to_word()).get() / patina_gc::space::blocks::BLOCK,
                at.get() / patina_gc::space::blocks::BLOCK
            );
            last = Some(at);
        }
    }

    /// The count a descriptor holds is the closure's: a closure of another
    /// number of free variables is refused, in every build.
    #[test]
    #[should_panic(expected = "free variables of a descriptor that counts")]
    fn a_closure_of_another_count_is_refused() {
        let mut heap = Heap::new();
        let desc = code(&mut heap, 2);
        heap.alloc_vm_closure(desc, &[TaggedValue::TRUE]);
    }

    /// A word that is no descriptor makes no closure.
    #[test]
    #[should_panic(expected = "which is no live descriptor")]
    fn a_closure_of_no_descriptor_is_refused() {
        let heap = Heap::new();
        heap.alloc_vm_closure(TaggedValue::FALSE, &[]);
    }
}
