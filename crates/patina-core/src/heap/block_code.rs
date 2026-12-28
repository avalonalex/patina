//! A VM code descriptor (GC stage 5c.3, #1055; `PRD/GC_PRD.md` §6 and
//! §9.7): a `T_CODE` object in the heap's non-moving space, named by its
//! address. Every descriptor is here since 5c.3, which deleted its arena
//! variant.
//!
//! **The object.** [`Code`]'s words, then its constants: the header (the
//! constants held inline), the body's address, the link table's, the first
//! constant's, `meta` (a fixnum: the constants' number, and what a closure
//! of the code holds, [`ClosureCounts`]; 5c.4), the unit, and the host
//! word naming the descriptor's entry in the code store
//! (`heap/code_store.rs`), which holds the body, the link table and, for a
//! descriptor too large for the space, the constants. Every word is written
//! as the object is made, as initializing stores of an object no one has
//! seen (§10), and the kind is `never_barrier`: only a release, and step 8
//! of a descriptor found dead, write it again, and then only raw words
//! (a release's body, links and unit) and the host word, none a value.
//!
//! **The word.** The object's address with the tag `1111`, and in a check
//! build its granule's stamp in bits 48–63. The marker follows it into the
//! blocks, reads the kind from its header, scans the constants, and traces
//! the entry through the host field (`CorePayloads::trace`).
//!
//! **What each accessor checks.** The safe ones validate the word as the
//! marker does (`Regions::object_start`: a block of a swept space, a
//! `T_CODE` header, an extent inside its block), in every build, and a
//! check build refuses a stale stamp; they then read the host word, which
//! a released descriptor, and one step 8 found dead, no longer hold, so
//! that neither is read as a live one. [`Heap::vm_code_parts_unchecked`]
//! checks nothing in a plain release build, as before the move: the VM
//! calls it for a word it knows is a live descriptor.
//!
//! **What keeps a stale word from reading as a new descriptor** (O4 on
//! #1055, PRD §19). No other object's place becomes a descriptor's while
//! anything lives beside it, by the non-moving space's blocks: the descriptors have a class of their
//! own in it (`Regions`' `space_id::CODE`,
//! [`patina_gc::MarkRegion::alloc_code`]; 5c.6), so that no other kind's
//! object leaves a hole a descriptor is allocated in. Only a block with
//! nothing live left passes from another kind to the descriptors, over the
//! one free list. A stale word of a pair (`0100`) or of a VM closure
//! (`0101`) is of another tag than a descriptor's. A stale
//! word of a descriptor whose entry step 8 took reads as no live descriptor
//! (its host word); one whose granules a new descriptor took reads as the
//! new one.

use std::ptr::NonNull;
use std::rc::Rc;

use super::account::CodeCharge;
use super::code_store::entry_index;
use super::layouts::{CORE_LAYOUT, Code};
use super::{GC_CHECK, Heap, ReleasedCode, VmCodeParts, check_storable};
use crate::link_table::LinkTable;
use crate::tagged_value::TaggedValue;
use patina_gc::layout::KindLayout;
use patina_gc::space::blocks::SMALL_MAX;
use patina_gc::{Address, HeapSlot, HostId, Word};

/// A descriptor's tag, a headered object's.
const CODE_TAG: u64 = TaggedValue::TAG_HEADERED;

/// The byte offsets of [`Code`]'s words, and of its tail.
const BODY: usize = std::mem::offset_of!(Code, body);
const LINKS: usize = std::mem::offset_of!(Code, links);
const CONSTANTS: usize = std::mem::offset_of!(Code, constants);
pub(super) const META: usize = std::mem::offset_of!(Code, meta);
const UNIT: usize = std::mem::offset_of!(Code, unit);
const STORE: usize = std::mem::offset_of!(Code, store);
const TAIL: usize = size_of::<Code>();
/// The compiled tier's words (#1432), which only the VM and its compiled code
/// write: the address a call jumps to; what a caller checks and needs, the
/// arguments the code takes in the low half and its frame's bytes in the high
/// one; and the entries left until the code is compiled.
pub const CODE_ENTRY: usize = std::mem::offset_of!(Code, entry);
pub const CODE_SHAPE: usize = std::mem::offset_of!(Code, shape);
pub const CODE_COUNT: usize = std::mem::offset_of!(Code, count);

/// The layout the table holds for [`Code`].
const LAYOUT: &KindLayout = &Code::LAYOUT;

// The structure is the table's: its words where the table says, its tail
// after them.
const _: () = {
    // The header is the first of the table's fields.
    let fields = LAYOUT.fields;
    assert!(fields.len() == 10 && fields[0].offset == 0);
    assert!(fields[1].offset as usize == BODY && fields[2].offset as usize == LINKS);
    assert!(fields[3].offset as usize == CONSTANTS && fields[4].offset as usize == META);
    assert!(fields[5].offset as usize == UNIT && fields[6].offset as usize == STORE);
    match LAYOUT.tail {
        Some(tail) => assert!(tail.offset as usize == TAIL),
        None => panic!("a descriptor's constants are its tail"),
    }
};

/// The bits of a descriptor's `meta` (`PRD/GC_PRD.md` §6's `w4`), raw,
/// past the fixnum's tag: the constants' number in 3 to 23, then a closure
/// of the code's two counts ([`ClosureCounts`]): its words after the
/// descriptor's in 23 to 39, which core's layout table reads to size it
/// (the closure kind's `length:` clause, `heap/layouts.rs`), and the free
/// variables it holds in place in 39 to 55.
const NCONST_BITS: (u32, u32) = (3, 20);
pub(super) const CLOSURE_WORDS_BITS: (u32, u32) = (23, 16);
const CLOSURE_INLINE_BITS: (u32, u32) = (39, 16);

/// Bits `(shift, width)` of `raw`.
#[inline(always)]
const fn bits(raw: u64, (shift, width): (u32, u32)) -> u64 {
    (raw >> shift) & ((1 << width) - 1)
}

/// What a closure of a descriptor's code holds, from the number of free
/// variables its code captures (5c.4, #1055): `words` after the
/// descriptor's word, which the collector counts to size it, and `inline`
/// free variables in place, which the accessors read. They are the number
/// of free variables, unless the closure would pass the small-object
/// space's 8 KiB (more than [`ClosureCounts::MAX_INLINE`]): then it holds
/// one word, a vector of every free variable, and none in place, until the
/// large-object space (#1056).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClosureCounts {
    /// The closure's words after the descriptor's.
    pub(crate) words: usize,
    /// Its free variables held in place, the first `inline` of them.
    pub(crate) inline: usize,
}

impl ClosureCounts {
    /// The most free variables a closure holds in place: its words in the
    /// space's 8 KiB, the descriptor's among them.
    pub(crate) const MAX_INLINE: usize = (SMALL_MAX - TAIL_OF_CLOSURE) / 8;

    /// The counts of a closure of `nfree` free variables.
    pub(crate) const fn of(nfree: usize) -> Self {
        if nfree <= Self::MAX_INLINE {
            Self {
                words: nfree,
                inline: nfree,
            }
        } else {
            Self {
                words: 1,
                inline: 0,
            }
        }
    }

    /// Whether the closure keeps its free variables in a vector.
    pub(crate) const fn spills(self) -> bool {
        self.words != self.inline
    }
}

/// A closure's fixed words: its descriptor's.
const TAIL_OF_CLOSURE: usize = size_of::<super::layouts::Closure>();

// The closure kind reads its length where `alloc_vm_code` writes it, and
// the most a closure holds in place fills the space's largest object.
const _: () = {
    let rule = match super::layouts::Closure::LAYOUT.tail {
        Some(patina_gc::layout::Tail {
            length: patina_gc::layout::TailLength::Referent(rule),
            ..
        }) => rule,
        _ => panic!("a closure's length is in its descriptor"),
    };
    assert!(rule.of.index() == Code::KIND.index() && rule.offset as usize == META);
    assert!(rule.shift as u32 == CLOSURE_WORDS_BITS.0 && rule.width as u32 == CLOSURE_WORDS_BITS.1);
    assert!(NCONST_BITS.0 + NCONST_BITS.1 == CLOSURE_WORDS_BITS.0);
    assert!(CLOSURE_WORDS_BITS.0 + CLOSURE_WORDS_BITS.1 == CLOSURE_INLINE_BITS.0);
    // A fixnum's payload, below its sign bit.
    assert!(CLOSURE_INLINE_BITS.0 + CLOSURE_INLINE_BITS.1 <= 63);
    match super::layouts::Closure::LAYOUT.size_for(ClosureCounts::MAX_INLINE) {
        Some(bytes) => assert!(bytes == SMALL_MAX),
        None => panic!("a closure of the most in place has a size"),
    }
    assert!(ClosureCounts::MAX_INLINE < 1 << CLOSURE_INLINE_BITS.1);
};

/// The host word of a descriptor the VM released before it died
/// ([`Heap::release_vm_code`]): a special immediate, no entry's id, which
/// a check build's payload table refuses where marking meets it
/// (`CorePayloads::id_of`, #943's poison check).
pub(crate) const RELEASED_STORE: Word = Word::from_raw(0xF0 | 0b001);

/// The host word step 8 leaves in a descriptor it found dead
/// ([`Heap::forget_dead_descriptors`]): a special immediate, no entry's id.
pub(crate) const DEAD_STORE: Word = Word::from_raw(0xF8 | 0b001);

/// What a check build writes for a released descriptor's body address
/// (#943, `PRD/GC_PRD.md` §9.7): an address no allocation has, so that a
/// read through a released descriptor that skipped every check faults
/// rather than reading a freed body.
const POISONED_BODY: u64 = 0xDEAD_C0DE_DEAD_C0D0;

/// The bytes a descriptor of `n` constants takes in the non-moving space,
/// and whether its constants are its tail: they are, unless the space's
/// largest object, 8 KiB, cannot hold them, about 1,015 constants. Such a
/// descriptor's constants are its code store entry's until the large-object
/// space (#1056).
fn descriptor_size(n: usize) -> (usize, bool) {
    match LAYOUT.size_for(n) {
        Some(bytes) if bytes <= SMALL_MAX => (bytes, true),
        _ => (
            LAYOUT.size_for(0).expect("a descriptor of no constants"),
            false,
        ),
    }
}

impl Heap {
    /// The first byte of the descriptor `desc` names, validated as the
    /// marker validates a word (`Regions::object_start`), and its stamp in
    /// a check build; `None` for any word that names no descriptor. While a collection has the region out
    /// (the VM's walk of its frames reads their bodies then), by the code
    /// store instead ([`Self::code_start_in_collection`]).
    #[inline(always)]
    fn code_start(&self, desc: TaggedValue) -> Option<NonNull<u8>> {
        if !desc.is_headered() {
            return None;
        }
        let Some(region) = self.region.as_ref() else {
            return self.code_start_in_collection(desc);
        };
        let regions = region.spaces().regions();
        let word = desc.to_word();
        let Some((kind, start)) = regions.object_start(&CORE_LAYOUT, word) else {
            // A check build names a stale word of a descriptor the
            // poisoning sweep freed, as the marker does (5b.1).
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            regions.refuse_poisoned_target(word);
            return None;
        };
        if kind != Code::KIND {
            return None;
        }
        if GC_CHECK {
            regions.check_stamp(word);
        }
        Some(start)
    }

    /// [`Self::code_start`] while a collection has the region out, which
    /// only the trusted crates' root providers reach the heap during (the
    /// visitor's `heap()`): `desc`'s address 16-aligned and its fixed words
    /// in the reservation, read through its base, and the word confirmed
    /// by the code store, whose entry its host word names and which records
    /// `desc` as that entry's owner. A word that names no descriptor reads a
    /// word of the reservation and finds no entry that names it.
    #[cold]
    #[inline(never)]
    fn code_start_in_collection(&self, desc: TaggedValue) -> Option<NonNull<u8>> {
        // A collection that panicked dropped the region, and unmapped the
        // reservation with it.
        if !self.region_lent.get() {
            return None;
        }
        let address = Address::of_word(desc.to_word()).get();
        let range = &self.reservation_range;
        if address < range.start || address.checked_add(TAIL)? > range.end {
            return None;
        }
        // SAFETY: an address of the reservation, 16-aligned
        // (`Address::of_word`), with the descriptor's fixed words inside it.
        let start = unsafe {
            self.reservation_base
                .with_addr(std::num::NonZeroUsize::new_unchecked(address))
        };
        // SAFETY: a word of the reservation, read through its base; it is
        // judged by the code store before anything else of it is read.
        let store = Word::from_raw(unsafe { Self::code_word(start, STORE) });
        let id = HostId::from_word(store)?;
        self.handles.code().owns(id, desc).then_some(start)
    }

    /// The word at byte `offset` of the descriptor at `start`.
    ///
    /// # Safety
    ///
    /// `start` is the first byte of a descriptor of this heap's blocks
    /// ([`Self::code_start`], or a word the VM knows is a live one), with
    /// the reservation's provenance, and `offset` is one of [`Code`]'s
    /// words: a read through a raw pointer derived from the reservation's
    /// base, which `HeapSlot::at`'s contract allows beside slots, as no
    /// write races it while a read borrows the heap.
    #[inline(always)]
    unsafe fn code_word(start: NonNull<u8>, offset: usize) -> u64 {
        // SAFETY: the caller's.
        unsafe { start.byte_add(offset).cast::<u64>().read() }
    }

    /// The slot at byte `offset` of the descriptor at `start`, for a write
    /// after it was made: a release, or step 8.
    ///
    /// # Safety
    ///
    /// As [`Self::code_word`]'s.
    unsafe fn code_slot<'a>(&self, start: NonNull<u8>, offset: usize) -> &'a HeapSlot {
        let address = Address::new(start.addr().get() + offset);
        // SAFETY: the caller's: a word of a descriptor in the data.
        unsafe { HeapSlot::at(self.reservation_base, address) }
    }

    /// The address at byte `offset` of the descriptor at `start`, read as
    /// the pointer [`Heap::alloc_vm_code`] wrote there, so with the
    /// provenance of the allocation it points into (a body's box, a link
    /// table's `Rc`, the constants), as a field of pointer type would keep
    /// it.
    ///
    /// # Safety
    ///
    /// As [`Self::code_word`]'s, for one of [`Code`]'s raw words.
    #[inline(always)]
    unsafe fn code_pointer(start: NonNull<u8>, offset: usize) -> *const () {
        // SAFETY: the caller's.
        unsafe { start.byte_add(offset).cast::<*const ()>().read() }
    }

    /// The parts of the descriptor at `start`, read with no test.
    ///
    /// # Safety
    ///
    /// As [`Self::code_word`]'s.
    #[inline(always)]
    unsafe fn parts_of(start: NonNull<u8>) -> VmCodeParts {
        // SAFETY: the caller's, for each of the descriptor's words.
        unsafe {
            VmCodeParts {
                body: Self::code_pointer(start, BODY),
                constants: Self::code_pointer(start, CONSTANTS).cast(),
                len: bits(Self::code_word(start, META), NCONST_BITS) as usize,
                unit: Self::code_word(start, UNIT),
                links: Self::code_pointer(start, LINKS).cast(),
            }
        }
    }

    /// The parts of the descriptor at `start`, if it names an entry: a
    /// released descriptor, and one step 8 found dead, name none.
    ///
    /// # Safety
    ///
    /// As [`Self::code_word`]'s.
    #[inline(always)]
    unsafe fn parts_at(start: NonNull<u8>) -> Option<VmCodeParts> {
        // A live entry's id is a fixnum; the released and dead words are
        // special immediates.
        // SAFETY: the caller's.
        if unsafe { Self::code_word(start, STORE) } & 0b111 != 0 {
            return None;
        }
        // SAFETY: the caller's.
        Some(unsafe { Self::parts_of(start) })
    }

    /// Allocate a VM code descriptor (#942, 5c.3): `body`, `links`, its
    /// unit's link table, and, past what the non-moving space can hold
    /// inline, `constants`, go into an entry of the heap's code store,
    /// which the descriptor names; the descriptor, in the non-moving space,
    /// holds its constants and traces them (#943), and `unit`, the number
    /// the VM gives the code, is what step 8 reports with its body once it
    /// finds the descriptor dead.
    ///
    /// `nfree` is the number of free variables a closure of the code
    /// captures, which its descriptor counts for the collector and the
    /// accessors ([`ClosureCounts`]; 5c.4, #1055).
    ///
    /// `body_bytes` is what the body holds in Rust, its box included, which
    /// is charged as external bytes until it leaves the entry (#1354).
    ///
    /// The body is the VM's, and the entry its one owner. It leaves the entry
    /// once, by whichever comes first: the VM's release of the code's unit
    /// ([`Heap::release_vm_code`]), which answers it, or the major whose
    /// step 8 finds the descriptor dead, which moves it to the store's
    /// pending list for the VM's drain after the collection
    /// ([`Heap::take_dead_vm_code`]): never dropped in the collection.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out, or for 2²⁰ constants or
    /// more, which no code's operands index.
    pub fn alloc_vm_code(
        &self,
        body: Box<dyn std::any::Any>,
        body_bytes: usize,
        constants: Box<[TaggedValue]>,
        unit: u64,
        links: Rc<LinkTable>,
        nfree: u16,
    ) -> TaggedValue {
        if GC_CHECK {
            constants
                .iter()
                .for_each(|&v| check_storable(v, "code's constant"));
        }
        debug_assert_ne!(unit, Self::RELEASED_VM_CODE_UNIT);
        let n = constants.len();
        assert!(n < 1 << NCONST_BITS.1, "a descriptor of {n} constants");
        let closure = ClosureCounts::of(nfree.into());
        let meta = (n as u64) << NCONST_BITS.0
            | (closure.words as u64) << CLOSURE_WORDS_BITS.0
            | (closure.inline as u64) << CLOSURE_INLINE_BITS.0;
        let (bytes, inline) = descriptor_size(n);
        // The entry's constants are the descriptor's too: charged with it.
        let spilled_bytes = if inline {
            0
        } else {
            n * size_of::<TaggedValue>()
        };
        self.count_object();
        self.charge_uncounted(spilled_bytes);
        let store = Rc::clone(self.handles.code());
        let (tail, spilled) = if inline {
            (constants, None)
        } else {
            (Box::default(), Some(constants))
        };
        // The addresses from the pointers the entry keeps, never from the
        // boxes before they move (`code_store`'s module docs).
        let charge = CodeCharge::new(self, body_bytes);
        let entry = store.insert(body, unit, links, spilled, bytes + spilled_bytes, charge);
        let Some(region) = self.region.as_ref() else {
            super::block_pairs::collector_out()
        };
        let start = region.alloc_code(&self.mutator, bytes);
        // The descriptor's own bytes are its store's to count.
        let blocks = self.block_bytes_since_gc.get().wrapping_sub(bytes);
        self.block_bytes_since_gc.set(blocks);
        self.charge_refills(region);
        let header = LAYOUT
            .header_word(tail.len() as u64)
            .expect("a descriptor's header");
        let constants_address = if inline {
            start.as_ptr().wrapping_add(TAIL) as *const TaggedValue
        } else {
            entry.constants
        };
        let words = start.cast::<u64>();
        // SAFETY: initializing stores into the `bytes` bytes `alloc_code`
        // just took for this heap's carrier: 16-aligned, of the data,
        // reached through the reservation's provenance, and named by no word
        // until this one is made (the raw access `HeapSlot::at`'s contract
        // allows for an object's words written as it is made). `bytes` is
        // the layout's size for `tail.len()` constants, so every word below
        // is inside it; a word past the last constant is padding, which
        // `size_for` rounded up to a granule, and holds fixnum 0.
        unsafe {
            words.write(header.raw());
            // The addresses as pointers, so that each keeps its
            // allocation's provenance (`code_pointer`).
            let pointer = |offset: usize| words.byte_add(offset).cast::<*const ()>();
            pointer(BODY).write(entry.body);
            pointer(LINKS).write(entry.links.cast());
            pointer(CONSTANTS).write(constants_address.cast());
            words.byte_add(META).write(meta);
            words.byte_add(UNIT).write(unit);
            words.byte_add(STORE).write(entry.id.to_word().raw());
            words.byte_add(CODE_ENTRY).write(0);
            words.byte_add(CODE_SHAPE).write(0);
            words.byte_add(CODE_COUNT).write(u64::MAX);
            let tail_words = words.byte_add(TAIL);
            for (i, constant) in tail.iter().enumerate() {
                tail_words.add(i).write(constant.raw());
            }
            for i in tail.len()..(bytes - TAIL) / 8 {
                tail_words.add(i).write(0);
            }
        }
        let address = start.addr().get() as u64;
        let word = region
            .spaces()
            .regions()
            .stamped(Word::from_raw(address | CODE_TAG));
        // SAFETY: the word names the descriptor just made in this heap's
        // spaces, stamped as its granule is.
        let desc = unsafe { TaggedValue::from_word(word) };
        store.set_owner(entry.index, desc);
        #[cfg(feature = "gc-census")]
        self.census_alloc_code(desc, n, bytes + spilled_bytes);
        desc
    }

    /// Whether `tv` is a VM code descriptor (#942), whether or not it still
    /// names its entry.
    #[inline]
    pub fn is_vm_code(&self, tv: TaggedValue) -> bool {
        self.code_start(tv).is_some()
    }

    /// [`Heap::vm_code_parts`] for a word known to be a live descriptor
    /// whose body is held: no validation in a release build, for the
    /// dispatch loop's switch of code and a call through a closure (#942's
    /// tuning rules, `PRD/GC_PRD.md` §9.7).
    ///
    /// # Safety
    /// `desc` is a live descriptor of this heap, which names its entry: a
    /// frame's code word, or a closure's, which keeps the descriptor
    /// marked, and whose unit escaped if the frame or the closure outlives
    /// its form, so the VM has not released it (#943). A check build checks
    /// it.
    #[inline(always)]
    pub unsafe fn vm_code_parts_unchecked(&self, desc: TaggedValue) -> VmCodeParts {
        // A check build, release `gc-check` included, names a stale or
        // released descriptor here; the plain release build tests nothing.
        if GC_CHECK {
            assert!(
                self.vm_code_parts(desc).is_some(),
                "{desc:?} is not a live descriptor that names its entry"
            );
        }
        let address = Address::of_word(desc.to_word()).get();
        // SAFETY: the caller's contract: a live descriptor of this heap's
        // blocks, so its address is in the reservation, and not 0. Through
        // the base the heap keeps, so that this reads while a collection
        // has the region out (the VM's walk of its frames).
        let start = unsafe {
            self.reservation_base
                .with_addr(std::num::NonZeroUsize::new_unchecked(address))
        };
        // SAFETY: as above; and it names its entry, so its parts are held.
        unsafe { Self::parts_of(start) }
    }

    /// Panic, in a check build, where the heap word `word` is stale: for
    /// compiled code, which reads objects without core's accessors (#1432).
    pub fn check_word(&self, word: TaggedValue) {
        self.regions().check_stamp(word.to_word());
    }

    /// The compiled tier's word at `offset` of the descriptor `desc`, one of
    /// [`CODE_ENTRY`], [`CODE_SHAPE`] and [`CODE_COUNT`].
    ///
    /// # Safety
    /// As [`Self::vm_code_parts_unchecked`]'s.
    #[inline(always)]
    pub unsafe fn vm_code_tier(&self, desc: TaggedValue, offset: usize) -> &std::cell::Cell<u64> {
        debug_assert!((CODE_ENTRY..TAIL).contains(&offset));
        let address = Address::of_word(desc.to_word()).get();
        // SAFETY: the caller's: a live descriptor of the reservation, whose
        // raw word this is. Only this and compiled code, on the same thread,
        // reach it, so a cell is what it is.
        unsafe {
            let start = self
                .reservation_base
                .with_addr(std::num::NonZeroUsize::new_unchecked(address));
            start
                .byte_add(offset)
                .cast::<std::cell::Cell<u64>>()
                .as_ref()
        }
    }

    /// The unit a code descriptor was made with, the number the VM gives its
    /// code, or [`Heap::RELEASED_VM_CODE_UNIT`] for one that was released;
    /// `None` for anything but a descriptor. For a formatter, which prints
    /// the number and reads nothing else of the descriptor (#1053).
    pub fn vm_code_unit(&self, desc: TaggedValue) -> Option<u64> {
        let start = self.code_start(desc)?;
        // SAFETY: `code_start` found a descriptor at it.
        Some(unsafe { Self::code_word(start, UNIT) })
    }

    /// A VM code descriptor's parts, for the dispatch loop's cache (#942):
    /// its body's address, its constants' first word and their number, its
    /// unit and its link table's address. `None` if `desc` is not a
    /// descriptor, or is one whose body has been released, or whose entry
    /// step 8 took. The body, the constants and the table hold while the
    /// descriptor lives and names its entry.
    #[inline(always)]
    pub fn vm_code_parts(&self, desc: TaggedValue) -> Option<VmCodeParts> {
        let start = self.code_start(desc)?;
        // SAFETY: `code_start` found a descriptor at it.
        unsafe { Self::parts_at(start) }
    }

    /// The code store entry a live descriptor names, and its id.
    fn code_entry(&self, desc: TaggedValue) -> Option<(NonNull<u8>, HostId)> {
        let start = self.code_start(desc)?;
        // SAFETY: `code_start` found a descriptor at it.
        let store = unsafe { Self::code_word(start, STORE) };
        Some((start, HostId::from_word(Word::from_raw(store))?))
    }

    /// The link table of the unit whose descriptor `desc` is (#943), or
    /// `None` if `desc` is not a descriptor, or is one whose body has been
    /// released. For the VM's cold paths, which read a table by the code
    /// word they hold; the dispatch loop reads the running code's through
    /// [`VmCodeParts::links`] (#946). It answers a count of the table, not
    /// a borrow of the descriptor (5a.0.5, #1053).
    pub fn vm_code_links(&self, desc: TaggedValue) -> Option<Rc<LinkTable>> {
        let (_, id) = self.code_entry(desc)?;
        self.handles.code().links(entry_index(id), desc)
    }

    /// Whether the descriptor `desc` and the code store agree: it names an
    /// entry that it owns and that holds a `T` at the descriptor's body
    /// address. For a check build's test of the address the VM caches, and
    /// of the type it casts that address to: `alloc_vm_code` takes any body.
    pub fn vm_code_is_stored<T: std::any::Any>(&self, desc: TaggedValue) -> bool {
        let Some((start, id)) = self.code_entry(desc) else {
            return false;
        };
        // SAFETY: `code_entry` found a descriptor at it.
        let body = unsafe { Self::code_pointer(start, BODY) };
        self.handles.code().holds::<T>(entry_index(id), desc, body)
    }

    /// Release the body of the descriptor `desc` before the descriptor
    /// dies (#942): the VM's eager release of a unit whose form has
    /// finished and that never escaped (#338, #943, `PRD/GC_PRD.md` §9.7).
    /// Answers the body and the link table, taken out of the code store,
    /// for the caller to drop once its heap borrow has ended, and leaves
    /// `desc` poisoned: no entry ([`RELEASED_STORE`]), no table, and
    /// [`Heap::RELEASED_VM_CODE_UNIT`] for its unit, so that every reader
    /// refuses it. In a check build its body address is poisoned, and
    /// marking it panics: a unit that never escaped has nothing left that
    /// references it (`CorePayloads::id_of`). Its granules stay until the
    /// non-moving space's sweep frees them.
    ///
    /// `None`, and nothing changed, unless `desc` is a descriptor that names
    /// its entry and whose body is at `body`: a descriptor step 8 found dead
    /// names no entry any more, so whichever of the two comes first takes
    /// the body, and the other finds nothing to take. The body at `body` is
    /// alive while its entry holds it, so no other body is at that address.
    pub fn release_vm_code(&self, desc: TaggedValue, body: *const ()) -> Option<ReleasedCode> {
        let (start, id) = self.code_entry(desc)?;
        // SAFETY: `code_entry` found a descriptor at it.
        if !std::ptr::addr_eq(unsafe { Self::code_pointer(start, BODY) }, body) {
            return None;
        }
        let (body, links) = self.handles.code().release(entry_index(id), desc, body)?;
        let poisoned_body = if GC_CHECK { POISONED_BODY } else { 0 };
        // SAFETY: a descriptor `code_entry` found, and its own words.
        unsafe {
            self.code_slot(start, STORE).store(RELEASED_STORE);
            self.code_slot(start, UNIT)
                .store(Word::from_raw(Self::RELEASED_VM_CODE_UNIT));
            self.code_slot(start, BODY)
                .store(Word::from_raw(poisoned_body));
            self.code_slot(start, LINKS).store(Word::from_raw(0));
        }
        Some(ReleasedCode { body, links })
    }

    /// Whether `desc` is a descriptor the VM released before it died
    /// ([`Heap::release_vm_code`]): poisoned, naming no entry.
    pub fn is_released_vm_code(&self, desc: TaggedValue) -> bool {
        self.code_start(desc).is_some_and(|start| {
            // SAFETY: `code_start` found a descriptor at it.
            let store = unsafe { Self::code_word(start, STORE) };
            store == RELEASED_STORE.raw()
        })
    }

    /// Step 8's part after the code store's pass: each of `dead`, a
    /// descriptor whose entry the pass took, made to name none
    /// ([`DEAD_STORE`]), so that a stale word of it reads as no live
    /// descriptor rather than as addresses the drain is about to free.
    /// `base` is the reservation's, which a major holds while the heap's
    /// collector is out: step 8 runs before step 9 frees, poisons or
    /// protects the descriptor's granules.
    pub(crate) fn forget_dead_descriptors(base: NonNull<u8>, dead: &[TaggedValue]) {
        for &desc in dead {
            let address = Address::new(Address::of_word(desc.to_word()).get() + STORE);
            // SAFETY: a word the code store recorded for an entry it held,
            // so a descriptor of this heap's blocks, in the reservation
            // `base` is the base of, and its own host word; nothing reads
            // or writes it otherwise during step 8.
            unsafe { HeapSlot::at(base, address) }.store(DEAD_STORE);
        }
    }
}

impl Heap {
    /// What a closure of the code whose descriptor `desc` is holds
    /// ([`ClosureCounts`]), read from its `meta`; `None` for any word that
    /// names no descriptor ([`Self::code_start`]'s validation).
    pub(crate) fn closure_counts(&self, desc: TaggedValue) -> Option<ClosureCounts> {
        let start = self.code_start(desc)?;
        // SAFETY: `code_start` found a descriptor at it.
        Some(Self::counts_in(unsafe { Self::code_word(start, META) }))
    }

    /// [`Self::closure_counts`] of a descriptor known to be live, with no
    /// validation in a plain release build: a closure's word 0, or the
    /// descriptor `MakeClosure` takes from its running code's constants.
    ///
    /// # Safety
    ///
    /// `desc` is a live descriptor of this heap. A check build checks it.
    #[inline(always)]
    pub(crate) unsafe fn closure_counts_unchecked(&self, desc: TaggedValue) -> ClosureCounts {
        if GC_CHECK {
            assert!(
                self.code_start(desc).is_some(),
                "{desc:?} is not a live descriptor"
            );
        }
        let address = Address::of_word(desc.to_word()).get();
        // SAFETY: the caller's contract: a live descriptor of this heap's
        // blocks, so its address is in the reservation, and not 0.
        let start = unsafe {
            self.reservation_base
                .with_addr(std::num::NonZeroUsize::new_unchecked(address))
        };
        // SAFETY: as above, its `meta` word.
        Self::counts_in(unsafe { Self::code_word(start, META) })
    }

    /// The closure counts a `meta` word holds.
    #[inline(always)]
    pub(super) const fn counts_in(meta: u64) -> ClosureCounts {
        ClosureCounts {
            words: bits(meta, CLOSURE_WORDS_BITS) as usize,
            inline: bits(meta, CLOSURE_INLINE_BITS) as usize,
        }
    }

    /// The object trace of the descriptor `desc`, for the walks that trace
    /// by `trace_children`: the reference marker's and the verifier's. A major of the heap's collector traces a descriptor by
    /// the layout table instead, its constants as the kind's tail and its
    /// entry through the host field (`CorePayloads::trace`), which these
    /// walks match: each constant, inline or the entry's; the entry's link
    /// table; and the descriptor's bytes, live with it. A released
    /// descriptor is refused in a check build, as the payload table refuses
    /// it in a major (#943).
    pub(crate) fn trace_vm_code<E: super::gc::ObjectEdges + ?Sized>(
        &self,
        edges: &mut E,
        desc: TaggedValue,
    ) {
        let Some(start) = self.code_start(desc) else {
            return;
        };
        // SAFETY: `code_start` found a descriptor at it.
        let store = Word::from_raw(unsafe { Self::code_word(start, STORE) });
        if GC_CHECK && store == RELEASED_STORE {
            released_code_reached();
        }
        let Some(id) = HostId::from_word(store) else {
            return;
        };
        // SAFETY: as above; it names its entry, which holds its constants
        // if the descriptor does not.
        let parts = unsafe { Self::parts_of(start) };
        for i in 0..parts.len {
            // SAFETY: the descriptor's constants, `len` words at the
            // address it holds: its tail, or its entry's, held while the
            // entry is; nothing writes them while a walk borrows the heap.
            edges.value(unsafe { parts.constants.add(i).read() });
        }
        let traced = self.handles.code().traced(id);
        if let Some(links) = &traced.links {
            edges.link_table(links);
        }
        edges.payload(traced.bytes);
    }
}

/// A check build's refusal of a released VM code descriptor that marking
/// reached (#943, `PRD/GC_PRD.md` §9.7): the VM released its unit at its
/// form's end because the unit never escaped, so nothing can reference it,
/// and whatever marked it holds a descriptor with no body.
#[cold]
#[inline(never)]
#[track_caller]
pub(crate) fn released_code_reached() -> ! {
    panic!(
        "GC check: marking reached a code descriptor which the VM released at its form's end: \
         a reference to a unit that never escaped outlived its form (#943)"
    )
}
