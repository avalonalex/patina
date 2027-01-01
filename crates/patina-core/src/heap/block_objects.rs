//! The small kinds that a header names, under the tag `1111`, in the collector's blocks (GC stage
//! 5c.5, #1055; `PRD/GC_PRD.md` §5 and §6): a header, whose type code says
//! the kind, then a few fixed words. The procedure kinds and the host
//! handles are here, and what every headered kind shares. A code descriptor
//! (`heap/block_code.rs`), a symbol (`heap/symbols.rs`), a binding's cell
//! and record (`heap/block_records.rs`) and the kinds of a word or two that
//! own nothing in Rust (`heap/block_boxes.rs`, 5c.10), flonums and complex
//! numbers (`heap/block_numbers.rs`, 5c.10), an ephemeron
//! (`heap/block_ephemerons.rs`, 5c.10), an error object
//! (`heap/block_conditions.rs`, 5c.10), a record type
//! (`heap/block_record_types.rs`, 5c.10), an identifier
//! (`heap/block_identifiers.rs`, 5c.10), a bytevector
//! (`heap/block_bytevectors.rs`, 5d.3) and a syntax object
//! (`heap/block_syntax.rs`, #1640), have modules of their own.
//!
//! **The word.** The object's address with the tag `1111`, and in a check
//! build its granule's stamp in bits 48–63, as a pair's. A symbol and a
//! bytevector have a header too, under tags of their own since 5f.3 (#1058).
//! §6 lays the procedure kinds out on `0101`, a descriptor's reference
//! first; they stay headered under `1111` (engineering call E5 on #1055):
//! under `0101` a call through a closure would have to tell a closure's
//! descriptor from the others', and that read is the call path's.
//!
//! **What each accessor checks.** [`Heap::headered`] refuses, in every
//! build, an address that is not a granule of the reservation's data, with
//! one check for the header and the word after it, and answers a kind's
//! object only where the header's type code is the kind's; a check build
//! refuses a stale stamp and a `GC_POISON` word too, as the pair's do. The
//! kind is not validated further, as the marker would: every word read is
//! reached through a range-checked slot, so a word that names no object
//! reads some word of the data and never leaves it.
//!
//! **A primitive** is immortal, 16 B: its header and the fixnum of its index
//! in the heap's table of primitives (`Heap::primitives`), which holds its
//! [`Procedure`] for as long as the heap lives. The immortal space holds
//! only what the binary and the program's text bound (M1), so a primitive
//! made at run time is one of a name the machine shares
//! ([`Heap::shared_primitive`]). It references nothing, no major marks it,
//! and the account counts it live from its allocation on.
//!
//! **A tree-walker closure, a captured continuation and an environment
//! specifier** are 16 B in the small-object space, a header and the id of an
//! entry in the host payload table (`heap/host_payloads.rs`), which holds
//! what the kind is in Rust and records the object's word as its owner. The
//! marker finds the entry through the layout's host field and has
//! `CorePayloads` trace it, once a major. Closures and captures mostly die
//! before the next major, so they go to the apart lane, as the VM's closures
//! do; a specifier goes to the pairs'.
//!
//! **A parameter** is 32 B in the small-object space, in the pairs' lane,
//! since a program keeps its parameters: its header, whose payload says
//! whether it has a converter, its value and its converter. The layout is
//! transitional (§6): stage 9's holds a cell in the value's place.

use std::rc::Rc;

use super::account;
#[cfg(test)]
use super::block_boxes;
#[cfg(test)]
use super::block_numbers;
use super::block_pairs::collector_out;
use super::host_payloads::HostPayload;
use super::layouts::{
    Bignum, BindingRecord, Bytevector, Code, Complex, Condition, CoreSyntax, Ephemeron, Flonum,
    GlobalCell, Identifier, LabelPlaceholder, LoneSymbol, LongSymbol, Macro, MutableCell,
    NegativeBignum, Parameter, Port, Primitive, Promise, PromiseBox, PromptTag, Ratnum, RecordType,
    Specifier, Symbol, Syntax, TwClosure, TwContinuation, Values, VmContinuation,
    VmDelimitedContinuation,
};
use super::{GC_CHECK, Heap, HeapObjectType, PromiseState, check_storable};
use crate::census::{ANY_OBJECT, header_test};
use crate::procedure::{Arity, Procedure};
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, GC_POISON, HeapSlot, HostId, Word};

/// The low 16 bits of a kind's header: its type code over the byte every
/// header ends in. What is above them is the kind's own payload.
const fn header_code(layout: &patina_gc::layout::KindLayout) -> u64 {
    match layout.header_word(0) {
        Some(header) => header.raw(),
        None => panic!("a headered kind"),
    }
}

pub(super) const HEADER_CODE: u64 = 0xFFFF;
pub(super) const PRIMITIVE: u64 = header_code(&Primitive::LAYOUT);
pub(super) const PARAMETER: u64 = header_code(&Parameter::LAYOUT);
pub(super) const CODE: u64 = header_code(&Code::LAYOUT);
pub(super) const TW_CLOSURE: u64 = header_code(&TwClosure::LAYOUT);
pub(super) const TW_CONTINUATION: u64 = header_code(&TwContinuation::LAYOUT);
pub(super) const SPECIFIER: u64 = header_code(&Specifier::LAYOUT);
pub(super) const SYMBOL: u64 = header_code(&Symbol::LAYOUT);
pub(super) const LONG_SYMBOL: u64 = header_code(&LongSymbol::LAYOUT);
pub(super) const LONE_SYMBOL: u64 = header_code(&LoneSymbol::LAYOUT);
pub(super) const GLOBAL_CELL: u64 = header_code(&GlobalCell::LAYOUT);
pub(super) const BINDING_RECORD: u64 = header_code(&BindingRecord::LAYOUT);
pub(super) const MUTABLE_CELL: u64 = header_code(&MutableCell::LAYOUT);
pub(super) const PROMISE: u64 = header_code(&Promise::LAYOUT);
pub(super) const PROMISE_BOX: u64 = header_code(&PromiseBox::LAYOUT);
pub(super) const PROMPT_TAG: u64 = header_code(&PromptTag::LAYOUT);
pub(super) const LABEL_PLACEHOLDER: u64 = header_code(&LabelPlaceholder::LAYOUT);
pub(super) const CORE_SYNTAX: u64 = header_code(&CoreSyntax::LAYOUT);
pub(super) const FLONUM: u64 = header_code(&Flonum::LAYOUT);
pub(super) const COMPLEX: u64 = header_code(&Complex::LAYOUT);
pub(super) const EPHEMERON: u64 = header_code(&Ephemeron::LAYOUT);
pub(super) const CONDITION: u64 = header_code(&Condition::LAYOUT);
pub(super) const RECORD_TYPE: u64 = header_code(&RecordType::LAYOUT);
pub(super) const IDENTIFIER: u64 = header_code(&Identifier::LAYOUT);
pub(super) const PORT: u64 = header_code(&Port::LAYOUT);
pub(super) const MACRO: u64 = header_code(&Macro::LAYOUT);
pub(super) const BYTEVECTOR: u64 = header_code(&Bytevector::LAYOUT);
pub(super) const BIGNUM: u64 = header_code(&Bignum::LAYOUT);
pub(super) const NEGATIVE_BIGNUM: u64 = header_code(&NegativeBignum::LAYOUT);
pub(super) const RATNUM: u64 = header_code(&Ratnum::LAYOUT);
pub(super) const VALUES: u64 = header_code(&Values::LAYOUT);
pub(super) const VM_CONTINUATION: u64 = header_code(&VmContinuation::LAYOUT);
pub(super) const VM_DELIMITED_CONTINUATION: u64 = header_code(&VmDelimitedContinuation::LAYOUT);
pub(super) const SYNTAX: u64 = header_code(&Syntax::LAYOUT);

/// A specifier's header payload where its environment may be written.
const MUTABLE: u64 = 1;

/// The kinds an object can be ([`TaggedValue::is_object`]). Every match names them all, so a
/// kind that moves here has to be given its arm in each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BlockObject {
    /// A VM code descriptor (`heap/block_code.rs`).
    Code,
    Primitive,
    Parameter,
    TwClosure,
    TwContinuation,
    Specifier,
    /// A symbol, interned or not, of a long name or not
    /// (`heap/symbols.rs`).
    Symbol,
    /// A binding's cell and record, never a value
    /// (`heap/block_records.rs`).
    GlobalCell,
    BindingRecord,
    /// The kinds of `heap/block_boxes.rs` (5c.10).
    MutableCell,
    Promise,
    PromiseBox,
    PromptTag,
    LabelPlaceholder,
    CoreSyntax,
    /// The numbers of `heap/block_numbers.rs` (5c.10).
    Flonum,
    Complex,
    /// An ephemeron (`heap/block_ephemerons.rs`, 5c.10).
    Ephemeron,
    /// An error object (`heap/block_conditions.rs`, 5c.10).
    Condition,
    /// A record type (`heap/block_record_types.rs`, 5c.10).
    RecordType,
    /// An identifier (`heap/block_identifiers.rs`, 5c.10).
    Identifier,
    /// A port (`heap/block_ports.rs`, 5c.10).
    Port,
    /// A macro (`heap/block_macros.rs`, 5c.10).
    Macro,
    /// A bytevector (`heap/block_bytevectors.rs`, 5d.3).
    Bytevector,
    /// A bignum, of either sign, and a ratnum (`heap/block_bignums.rs`,
    /// 5d.4).
    Bignum,
    Ratnum,
    /// A record, the one kind here with no header
    /// (`heap/block_record_instances.rs`, 5d.5).
    Record,
    /// Multiple values (`heap/block_values.rs`, 5d.5).
    Values,
    /// A VM continuation, full or delimited
    /// (`heap/block_continuations.rs`, 5d.6).
    VmContinuation,
    VmDelimitedContinuation,
    /// A syntax object (`heap/block_syntax.rs`, #1640).
    Syntax,
}

/// A parameter's header payload where it has a converter; 0 where it has
/// none, and its converter's word is fixnum 0.
const HAS_CONVERTER: u64 = 1;

pub(crate) const PRIMITIVE_BYTES: usize = kind_bytes(&Primitive::LAYOUT);
pub(crate) const PARAMETER_BYTES: usize = kind_bytes(&Parameter::LAYOUT);
/// A closure's, a continuation's and a specifier's.
pub(crate) const HANDLE_BYTES: usize = kind_bytes(&TwClosure::LAYOUT);

pub(super) const fn kind_bytes(layout: &patina_gc::layout::KindLayout) -> usize {
    match layout.size_for(0) {
        Some(bytes) => bytes,
        None => panic!("a fixed-size kind"),
    }
}

const PARAMETER_VALUE: usize = std::mem::offset_of!(Parameter, value);
const PARAMETER_CONVERTER: usize = std::mem::offset_of!(Parameter, converter);

// Each kind's first field is the word `Heap::headered` answers beside the
// header, with the one range check.
const _: () = {
    assert!(std::mem::offset_of!(Primitive, index) == 8 && PRIMITIVE_BYTES == 16);
    assert!(PARAMETER_VALUE == 8 && PARAMETER_CONVERTER == 16 && PARAMETER_BYTES == 32);
    assert!(std::mem::offset_of!(TwClosure, payload) == 8 && HANDLE_BYTES == 16);
    assert!(std::mem::offset_of!(TwContinuation, payload) == 8);
    assert!(std::mem::offset_of!(Specifier, payload) == 8);
    assert!(kind_bytes(&TwContinuation::LAYOUT) == HANDLE_BYTES);
    assert!(kind_bytes(&Specifier::LAYOUT) == HANDLE_BYTES);
};

/// The second field of a kind of 32 B.
pub(super) const SECOND: usize = 16;

/// The word past a 32 B kind's last field: fixnum 0 (Invariant W).
pub(super) const PADDING: u64 = 0;

/// Where an allocation goes in the small-object space.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Lane {
    /// Beside the pairs: for what a program keeps as it keeps its pairs.
    Pairs,
    /// Apart, for what mostly dies before the next major
    /// (`MarkRegion::bump_apart_bound`, 5c.4).
    Apart,
}

/// The panic of an accessor that read `GC_POISON`.
#[cold]
#[inline(never)]
#[track_caller]
fn read_poison(object: TaggedValue) -> ! {
    panic!(
        "an object {:#018x} holds GC_POISON: a stale reference read granules the poisoning \
         sweep freed (5b.1)",
        object.raw()
    )
}

impl Heap {
    /// The header of the object `tv` names under the tag `1111`, and the
    /// slot of the word after it, or `None` for any other word.
    ///
    /// # Panics
    ///
    /// As [`Self::word_0`].
    #[inline(always)]
    #[track_caller]
    pub(super) fn headered(&self, tv: TaggedValue) -> Option<(u64, &HeapSlot)> {
        tv.is_headered().then(|| self.word_0(tv))
    }

    /// Word 0 of the object `tv` names, its header where its tag's kinds have
    /// one, and the slot of the word after it.
    ///
    /// # Panics
    ///
    /// In every build, where `tv`'s address is not in the data; in a check
    /// build, where it is stale.
    #[inline(always)]
    #[track_caller]
    pub(super) fn word_0(&self, tv: TaggedValue) -> (u64, &HeapSlot) {
        let regions = self.regions();
        let word = tv.to_word();
        regions.check_stamp(word);
        let (header, first) = regions.granule_slots_of(word);
        let header = header.load();
        if GC_CHECK && header == GC_POISON {
            read_poison(tv);
        }
        (header.raw(), first)
    }

    /// The header's payload and the first field's slot of `tv`, if it is an
    /// object of the kind whose header ends in `code`.
    #[inline(always)]
    #[track_caller]
    pub(super) fn headered_as(&self, tv: TaggedValue, code: u64) -> Option<(u64, &HeapSlot)> {
        let headered = self.headered(tv);
        let object = headered
            .filter(|(header, _)| header & HEADER_CODE == code)
            .map(|(header, first)| (header >> 16, first));
        header_test(code, headered.is_some(), object.is_some());
        object
    }

    /// The value `slot`, a word of the object `tv`, holds.
    #[inline(always)]
    #[track_caller]
    pub(super) fn read_object_word(tv: TaggedValue, slot: &HeapSlot) -> TaggedValue {
        let word = slot.load();
        if GC_CHECK && word == GC_POISON {
            read_poison(tv);
        }
        // SAFETY: a value or fixnum field of an object that an allocator of
        // this module or of a kind's own (`heap/block_boxes.rs`,
        // `heap/block_numbers.rs`, `heap/block_bignums.rs`, `heap/block_ephemerons.rs`,
        // `heap/block_conditions.rs`, `heap/block_record_types.rs`,
        // `heap/block_identifiers.rs`, `heap/block_syntax.rs`) made, which only those modules write, each time with a value of this heap or a
        // fixnum, and the marker, with `BWP`, an immediate.
        unsafe { TaggedValue::from_word(word) }
    }

    /// An object of `words`, a whole kind's, header and padding included.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    #[inline(always)]
    pub(super) fn alloc_words<const N: usize>(&self, words: [u64; N], lane: Lane) -> TaggedValue {
        const { assert!(N == 2 || N == 4, "a kind of one granule or two") };
        let start = self.alloc_bytes(N * 8, lane);
        // SAFETY: initializing stores into the `bytes` bytes the allocator
        // just took: 16-aligned, of the data, reached through the
        // reservation's provenance, and named by no word until this one is
        // made (the raw access `HeapSlot::at`'s contract allows for an
        // object's words written as it is made).
        unsafe { start.cast().write(words) };
        self.object_word(start)
    }

    /// Take the space of an object of `bytes`, a kind's size for its length,
    /// and charge it: its first word's address. Its caller writes every word
    /// before it makes one that names it. Where the caller unwinds first, no
    /// word names it, and the next collection frees it.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    #[inline(always)]
    pub(super) fn take_words(&self, bytes: usize, lane: Lane) -> std::ptr::NonNull<u64> {
        self.alloc_bytes(bytes, lane).cast()
    }

    /// An object of `words`, a whole kind's, header and padding included,
    /// allocated old in the non-moving space.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub(super) fn alloc_old_words<const N: usize>(&self, words: [u64; N]) -> TaggedValue {
        const { assert!(N > 0 && N.is_multiple_of(2), "a kind of whole granules") };
        let start = self.alloc_old_bytes(N * 8);
        // SAFETY: initializing stores into the `bytes` bytes `alloc_old`
        // just took for this heap's carrier: 16-aligned, of the data,
        // reached through the reservation's provenance, and named by no word
        // until this one is made (the raw access `HeapSlot::at`'s contract
        // allows for an object's words written as it is made).
        unsafe { start.cast().write(words) };
        self.object_word(start)
    }

    /// `bytes` new bytes of the non-moving space, charged where they came
    /// from a refill: the address of an object's first word.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub(super) fn alloc_old_bytes(&self, bytes: usize) -> std::ptr::NonNull<u8> {
        self.count_object();
        let Some(region) = self.region.as_ref() else {
            collector_out()
        };
        let start = region.alloc_old(&self.mutator, bytes);
        self.charge_refills(region);
        start
    }

    /// The second field's slot of `tv`, an object of two granules or more,
    /// whose header its caller has read.
    #[inline]
    #[track_caller]
    pub(super) fn second_slot(&self, tv: TaggedValue) -> &HeapSlot {
        let start = Address::of_word(tv.to_word()).get();
        self.regions().word_slot(Address::new(start + SECOND))
    }

    /// The kind of the object `tv` ([`TaggedValue::is_object`]), by its tag,
    /// or under `1111` by its header's type code: `None` for any other word,
    /// one that names no object of core's among them.
    #[track_caller]
    pub(super) fn block_object(&self, tv: TaggedValue) -> Option<BlockObject> {
        let object = tv.is_object();
        header_test(ANY_OBJECT, tv.is_headered(), object);
        if !object {
            return None;
        }
        // Read under every tag: a check build refuses a stale word.
        let (header, _) = self.word_0(tv);
        if tv.is_symbol_word() {
            return Some(BlockObject::Symbol);
        } else if tv.is_record_word() {
            return Some(BlockObject::Record);
        } else if tv.is_bytevector_word() {
            return Some(BlockObject::Bytevector);
        }
        match header & HEADER_CODE {
            PRIMITIVE => Some(BlockObject::Primitive),
            PARAMETER => Some(BlockObject::Parameter),
            CODE => Some(BlockObject::Code),
            TW_CLOSURE => Some(BlockObject::TwClosure),
            TW_CONTINUATION => Some(BlockObject::TwContinuation),
            SPECIFIER => Some(BlockObject::Specifier),
            GLOBAL_CELL => Some(BlockObject::GlobalCell),
            BINDING_RECORD => Some(BlockObject::BindingRecord),
            MUTABLE_CELL => Some(BlockObject::MutableCell),
            PROMISE => Some(BlockObject::Promise),
            PROMISE_BOX => Some(BlockObject::PromiseBox),
            PROMPT_TAG => Some(BlockObject::PromptTag),
            LABEL_PLACEHOLDER => Some(BlockObject::LabelPlaceholder),
            CORE_SYNTAX => Some(BlockObject::CoreSyntax),
            FLONUM => Some(BlockObject::Flonum),
            COMPLEX => Some(BlockObject::Complex),
            EPHEMERON => Some(BlockObject::Ephemeron),
            CONDITION => Some(BlockObject::Condition),
            RECORD_TYPE => Some(BlockObject::RecordType),
            IDENTIFIER => Some(BlockObject::Identifier),
            PORT => Some(BlockObject::Port),
            MACRO => Some(BlockObject::Macro),
            BIGNUM | NEGATIVE_BIGNUM => Some(BlockObject::Bignum),
            RATNUM => Some(BlockObject::Ratnum),
            VALUES => Some(BlockObject::Values),
            VM_CONTINUATION => Some(BlockObject::VmContinuation),
            VM_DELIMITED_CONTINUATION => Some(BlockObject::VmDelimitedContinuation),
            SYNTAX => Some(BlockObject::Syntax),
            _ => None,
        }
    }

    /// [`Heap::get_object_type`]'s answer, by [`Self::block_object`]: a word
    /// that names none reads as a tombstone, which no live value has.
    #[track_caller]
    pub(super) fn block_object_type(&self, tv: TaggedValue) -> HeapObjectType {
        match self.block_object(tv) {
            Some(BlockObject::Primitive) => HeapObjectType::Procedure,
            Some(BlockObject::Parameter) => HeapObjectType::Parameter,
            Some(BlockObject::Code) => HeapObjectType::VmCode,
            Some(BlockObject::TwClosure) => HeapObjectType::Closure,
            Some(BlockObject::TwContinuation) => HeapObjectType::Continuation,
            Some(BlockObject::Specifier) => HeapObjectType::Environment,
            Some(BlockObject::Symbol) => HeapObjectType::Symbol,
            Some(BlockObject::GlobalCell) => HeapObjectType::GlobalCell,
            Some(BlockObject::BindingRecord) => HeapObjectType::BindingRecord,
            Some(BlockObject::MutableCell) => HeapObjectType::MutableCell,
            Some(BlockObject::Promise) => HeapObjectType::Promise,
            Some(BlockObject::PromiseBox) => HeapObjectType::PromiseBox,
            Some(BlockObject::PromptTag) => HeapObjectType::PromptTag,
            Some(BlockObject::LabelPlaceholder) => HeapObjectType::LabelPlaceholder,
            Some(BlockObject::CoreSyntax) => HeapObjectType::CoreSyntax,
            Some(BlockObject::Flonum) => HeapObjectType::Real,
            Some(BlockObject::Complex) => HeapObjectType::Complex,
            Some(BlockObject::Ephemeron) => HeapObjectType::Ephemeron,
            Some(BlockObject::Condition) => HeapObjectType::Exception,
            Some(BlockObject::RecordType) => HeapObjectType::RecordType,
            Some(BlockObject::Identifier) => HeapObjectType::Identifier,
            Some(BlockObject::Port) => HeapObjectType::Port,
            Some(BlockObject::Macro) => HeapObjectType::Macro,
            Some(BlockObject::Bytevector) => HeapObjectType::Bytevector,
            Some(BlockObject::Bignum) => HeapObjectType::BigInt,
            Some(BlockObject::Ratnum) => HeapObjectType::Rational,
            Some(BlockObject::Record) => HeapObjectType::Record,
            Some(BlockObject::Values) => HeapObjectType::Values,
            Some(BlockObject::VmContinuation) => HeapObjectType::VmContinuation,
            Some(BlockObject::VmDelimitedContinuation) => HeapObjectType::VmDelimitedContinuation,
            Some(BlockObject::Syntax) => HeapObjectType::Syntax,
            None => HeapObjectType::Free,
        }
    }

    /// The word of the object at `start`, just made, whose header names it.
    pub(super) fn object_word(&self, start: std::ptr::NonNull<u8>) -> TaggedValue {
        self.tagged_word(start, TaggedValue::TAG_HEADERED)
    }

    /// The word of the object at `start`, just made, under its kind's `tag`.
    #[inline(always)]
    pub(super) fn tagged_word(&self, start: std::ptr::NonNull<u8>, tag: u64) -> TaggedValue {
        let address = start.addr().get() as u64;
        let word = self.regions().stamped(Word::from_raw(address | tag));
        // SAFETY: the word names the object its allocator just made in this
        // heap's spaces, stamped as its granule is.
        unsafe { TaggedValue::from_word(word) }
    }

    /// Allocate a primitive procedure (5c.5, #1055): `proc` goes into the
    /// heap's table of primitives, for the heap's life, and an immortal
    /// object names it. Each call makes a new procedure, `eq?` to no other,
    /// whatever `Rc` it is handed: identity is the word.
    ///
    /// Nothing ever frees it, so it is for the primitives the binary and
    /// its hosts bound: a library's as it is built, a host's as it is
    /// registered. Code that a running program can reach again and again
    /// takes [`Heap::shared_primitive`]'s.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_procedure(&self, proc: Rc<Procedure>) -> TaggedValue {
        let index = self.primitives.with_mut(|table| {
            table.push(proc);
            table.len() - 1
        });
        let index = TaggedValue::fixnum(index as i64);
        let object = self.alloc_immortal_words([PRIMITIVE, index.raw()]);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            object,
            crate::census::imp::V_PROCEDURE,
            PRIMITIVE_BYTES,
            PRIMITIVE_BYTES,
        );
        object
    }

    /// An object of `words`, a whole kind's, in the immortal space, counted
    /// live from now on: for what the binary bounds and references nothing
    /// (M1).
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub(super) fn alloc_immortal_words(&self, words: [u64; 2]) -> TaggedValue {
        const BYTES: usize = 16;
        self.count_object();
        self.charge_beside(BYTES);
        let (count, bytes) = self.immortals.get();
        self.immortals.set((count + 1, bytes + BYTES));
        let Some(region) = self.region.as_ref() else {
            collector_out()
        };
        let start = region.alloc_immortal(BYTES);
        // SAFETY: initializing stores into the granule `alloc_immortal`
        // just took: 16 bytes of the data, aligned to 16, reached through
        // the reservation's provenance, and named by no word until this one
        // is made (the raw access `HeapSlot::at`'s contract allows for an
        // object's words written as it is made).
        unsafe { start.cast().write(words) };
        self.object_word(start)
    }

    /// The heap's one primitive of the qualified name `qualified_name`
    /// ("library/name") among those a running program can have made again
    /// and again, made on its first use (5c.5, #1055): the constructors a
    /// quasiquote is lowered to, the handler an abort supplies where its
    /// prompt has none, and the two names `null-environment` and
    /// `scheme-report-environment` define in the namespace each call
    /// builds. A primitive is immortal, so a fresh one a call would never be
    /// given back.
    ///
    /// A library's own primitive of the name, made by
    /// [`Heap::alloc_procedure`] as the library was built, is another
    /// object, as it was when each call made one.
    pub fn shared_primitive(
        &self,
        name: &'static str,
        arity: Arity,
        qualified_name: &str,
        registry_index: Option<usize>,
    ) -> TaggedValue {
        if let Some(shared) = self
            .shared_primitives
            .with(|table| table.get(qualified_name).copied())
        {
            return shared;
        }
        let qualified: Rc<str> = Rc::from(qualified_name);
        let proc = Procedure::primitive(name, arity, Rc::clone(&qualified), registry_index);
        let shared = self.alloc_procedure(proc);
        self.shared_primitives
            .with_mut(|table| table.insert(qualified, shared));
        shared
    }

    /// A name that compiled code may take to hold `primitive` still is bound to
    /// something else.
    pub(crate) fn note_hidden_primitive(&self, primitive: TaggedValue) {
        self.hidden_primitives.with_mut(|hidden| {
            if !hidden.contains(&primitive) {
                hidden.push(primitive);
            }
        });
    }

    /// The primitives that definitions, imports and macros have taken names
    /// from since this was last asked, for the VM to tell the code that stands
    /// on them (#1624): none, nearly always.
    pub fn take_hidden_primitives(&self) -> Vec<TaggedValue> {
        self.hidden_primitives.with_mut(std::mem::take)
    }

    /// Whether `tv` is a primitive procedure ([`Heap::get_procedure`]).
    #[inline]
    pub fn is_primitive(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, PRIMITIVE).is_some()
    }

    /// The primitive `tv` is, if it is one. A tree-walker closure is no
    /// `Procedure` since #990: [`Self::closure_parts`] reads one.
    #[inline]
    pub fn get_procedure(&self, tv: TaggedValue) -> Option<Rc<Procedure>> {
        let (_, index) = self.headered_as(tv, PRIMITIVE)?;
        // Its field is the fixnum of its index, which nothing writes again.
        let index = (index.load().raw() >> 3) as usize;
        // SAFETY: the closure clones an `Rc` out of the table and reaches
        // nothing else, this table least of all.
        unsafe {
            self.primitives
                .with_unguarded(|table| table.get(index).cloned())
        }
    }

    /// Allocate a native Parameter object whose value is `init`, with
    /// `converter` if it has one. Only core writes its value afterwards,
    /// through the funnel (#708).
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_parameter(
        &self,
        init: TaggedValue,
        converter: Option<TaggedValue>,
    ) -> TaggedValue {
        check_storable(init, "parameter");
        if let Some(converter) = converter {
            check_storable(converter, "parameter");
        }
        let start = self.alloc_bytes(PARAMETER_BYTES, Lane::Pairs);
        let payload = if converter.is_some() {
            HAS_CONVERTER
        } else {
            0
        };
        // SAFETY: initializing stores into the 32 bytes `alloc_bytes` just
        // took, as `alloc_immortal_words`'s; the last word is padding, and holds
        // fixnum 0, as an absent converter's does (Invariant W).
        unsafe {
            let words = start.cast::<u64>();
            words.write(payload << 16 | PARAMETER);
            words.byte_add(PARAMETER_VALUE).write(init.raw());
            words
                .byte_add(PARAMETER_CONVERTER)
                .write(converter.map_or(0, TaggedValue::raw));
            words.add(PARAMETER_BYTES / 8 - 1).write(0);
        }
        let object = self.object_word(start);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            object,
            crate::census::imp::V_PARAMETER,
            PARAMETER_BYTES,
            PARAMETER_BYTES,
        );
        object
    }

    /// Allocate a handle over the entry `id` (5c.5, #1055), an object of the
    /// kind whose header is `header`, in the apart lane where `apart`. What
    /// the entry holds beside it is the caller's to have charged.
    #[inline]
    fn alloc_handle(&self, header: u64, id: HostId, apart: bool) -> TaggedValue {
        let lane = if apart { Lane::Apart } else { Lane::Pairs };
        let start = self.alloc_bytes(HANDLE_BYTES, lane);
        // SAFETY: initializing stores into the 16 bytes just taken, as
        // `alloc_immortal_words`'s.
        unsafe {
            let words = start.cast::<u64>();
            words.write(header);
            words.add(1).write(id.to_word().raw());
        }
        self.object_word(start)
    }

    /// The payload id the handle `tv` holds, if it is an object of the kind
    /// whose header ends in `code`, beside its header's payload.
    #[inline(always)]
    #[track_caller]
    fn handle(&self, tv: TaggedValue, code: u64) -> Option<(u64, HostId)> {
        let (payload, id) = self.headered_as(tv, code)?;
        Some((payload, HostId::from_word(id.load())?))
    }

    /// Allocate a native Continuation object (first-class continuation),
    /// its payload charged for its own allocation and its stacks
    /// (`account::cps_continuation_payload`), and the frame account for the
    /// continuation levels and frames no capture in this epoch charged,
    /// which this stamps (#991, `CpsContinuation::charge_levels`).
    pub fn alloc_continuation(&self, k: Rc<crate::continuation::CpsContinuation>) -> TaggedValue {
        let payload = account::cps_continuation_payload(&k);
        let levels = k.charge_levels(self.account.frame_epoch);
        self.note_frames(levels.bytes);
        self.charge_beside(payload);
        // The entry first, then the object naming it, whose word the entry
        // records as its owner.
        let id = (self.handles.payloads()).register(HostPayload::Continuation(k));
        let object = self.alloc_handle(TW_CONTINUATION, id, true);
        self.handles.payloads().set_owner(id, object);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            object,
            crate::census::imp::V_TW_CONTINUATION,
            HANDLE_BYTES + payload,
            HANDLE_BYTES,
        );
        object
    }

    /// Allocate a tree-walker closure of `shape` over `env` (#990): an entry
    /// in the host payload table, and the object naming it, whose word the
    /// entry records as its owner. The only way a closure enters the
    /// heap, so the one place a closure's frame is charged: at its first
    /// capture in the epoch, with every ancestor not yet charged
    /// (`Environment::charge_captured`, #991); a closure over a namespace
    /// charges none.
    pub fn alloc_closure(
        &self,
        shape: Rc<crate::cps_expr::LambdaShape>,
        env: Rc<crate::environment::Environment>,
    ) -> TaggedValue {
        let frames = env.charge_captured(self.account.frame_epoch);
        self.note_frames(frames);
        shape.charge_code(self);
        let id = (self.handles.payloads()).register(HostPayload::Closure { shape, env });
        let object = self.alloc_handle(TW_CLOSURE, id, true);
        self.handles.payloads().set_owner(id, object);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            object,
            crate::census::imp::V_TW_CLOSURE,
            HANDLE_BYTES,
            HANDLE_BYTES,
        );
        object
    }

    /// Allocate a native EnvironmentSpecifier object.
    ///
    /// `env` may be any environment of this heap, but the VM's Scheme `eval`
    /// and `load` evaluate only in a namespace: through a specifier over a
    /// frame, each form they would compile in it answers an error naming its
    /// kind
    /// ([`Environment::frame_kind`](crate::environment::Environment::frame_kind)),
    /// which a program's `guard` can catch, where the tree-walker evaluates
    /// in the frame by name (#853). What `eval` and `load` refuse before the
    /// machine compiles, a definition or an `import` through an immutable
    /// specifier, answers its own error (#855), and a `load` of a file with no
    /// forms compiles nothing.
    /// Every specifier the workspace makes holds a namespace.
    ///
    /// The environment is a host payload (#992): an entry in the host
    /// payload table, whose owner is the specifier's word. A
    /// specifier over a frame charges the frame as a closure's capture does
    /// ([`Heap::alloc_closure`]): at its first capture in the epoch, with
    /// every ancestor not yet charged (`Environment::charge_captured`,
    /// #1003), so that marking counts it while the specifier lives; a
    /// specifier over a namespace charges none, its `NamespaceCharge`
    /// covering its tables.
    pub fn alloc_environment_specifier(
        &self,
        env: Rc<crate::environment::Environment>,
        mutable: bool,
    ) -> TaggedValue {
        let frames = env.charge_captured(self.account.frame_epoch);
        self.note_frames(frames);
        let id = (self.handles.payloads()).register(HostPayload::Environment(env));
        let header = if mutable { MUTABLE << 16 } else { 0 } | SPECIFIER;
        let object = self.alloc_handle(header, id, false);
        self.handles.payloads().set_owner(id, object);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            object,
            crate::census::imp::V_SPECIFIER,
            HANDLE_BYTES,
            HANDLE_BYTES,
        );
        object
    }

    /// Is this value a tree-walker continuation? Its header alone, with no
    /// access to the host payload table and no `Rc` clone, for a dispatch
    /// that only tests the kind (#987). Unlike [`Self::is_continuation`] it
    /// answers `false` for the VM's.
    #[inline]
    pub fn is_tree_walker_continuation(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, TW_CONTINUATION).is_some()
    }

    /// Is this value a tree-walker closure? Its header alone, with no access
    /// to the host payload table (#990).
    #[inline]
    pub fn is_tree_walker_closure(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, TW_CLOSURE).is_some()
    }

    /// The shape and frame of the tree-walker closure `tv` is, if it is one,
    /// cloned out of the host payload table (#990).
    #[inline]
    pub fn closure_parts(
        &self,
        tv: TaggedValue,
    ) -> Option<(
        Rc<crate::cps_expr::LambdaShape>,
        Rc<crate::environment::Environment>,
    )> {
        let (_, id) = self.handle(tv, TW_CLOSURE)?;
        Some(self.handles.payloads().closure(id))
    }

    /// Get the CpsContinuation from a TaggedValue, if it is one
    #[inline]
    pub fn get_continuation(
        &self,
        tv: TaggedValue,
    ) -> Option<Rc<crate::continuation::CpsContinuation>> {
        let (_, id) = self.handle(tv, TW_CONTINUATION)?;
        Some(self.handles.payloads().continuation(id))
    }

    /// Check if value is an environment specifier
    #[inline]
    pub fn is_environment(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, SPECIFIER).is_some()
    }

    /// The environment and mutability of `tv`, if it is an environment
    /// specifier: the environment's `Rc` cloned out of the host payload
    /// table under one short access (#992).
    pub fn get_environment_specifier(
        &self,
        tv: TaggedValue,
    ) -> Option<(Rc<crate::environment::Environment>, bool)> {
        let (payload, id) = self.handle(tv, SPECIFIER)?;
        Some((
            self.handles.payloads().environment(id),
            payload & MUTABLE != 0,
        ))
    }

    /// The payload id the handle `tv` of any kind holds.
    #[cfg(test)]
    pub(super) fn payload_id(&self, tv: TaggedValue) -> Option<HostId> {
        [TW_CLOSURE, TW_CONTINUATION, SPECIFIER]
            .into_iter()
            .find_map(|code| self.handle(tv, code))
            .map(|(_, id)| id)
    }

    /// A second handle of `like`'s kind naming `like`'s entry, which no
    /// allocator makes: for the positive controls of the checks that refuse
    /// one.
    #[cfg(test)]
    pub(crate) fn alloc_handle_like(&self, like: TaggedValue) -> TaggedValue {
        let id = self.payload_id(like).expect("a handle");
        let (header, _) = self.headered(like).expect("a handle");
        self.alloc_handle(header, id, false)
    }

    /// Check if value is a parameter
    #[inline]
    pub fn is_parameter(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, PARAMETER).is_some()
    }

    /// The parameter object `tv`'s current value and its converter, or
    /// `None` if `tv` is none. A parameter holds one value since #930.
    #[inline]
    pub fn parameter_parts(&self, tv: TaggedValue) -> Option<(TaggedValue, Option<TaggedValue>)> {
        let (payload, value) = self.headered_as(tv, PARAMETER)?;
        let value = Self::read_object_word(tv, value);
        let converter = (payload & HAS_CONVERTER != 0)
            .then(|| Self::read_object_word(tv, self.converter_slot(tv)));
        Some((value, converter))
    }

    /// The converter's slot of the parameter `tv`.
    #[inline]
    fn converter_slot(&self, tv: TaggedValue) -> &HeapSlot {
        let at = Address::of_word(tv.to_word()).get() + PARAMETER_CONVERTER;
        self.regions().word_slot(Address::new(at))
    }

    /// Write `val` as the parameter object `tv`'s value. Returns `false`
    /// if `tv` is no parameter. Crate-private, as the funnel's: outside
    /// core a parameter is read by value ([`Self::parameter_parts`]) and
    /// written through [`ParamValue`](crate::ParamValue) (#708).
    #[inline]
    pub(crate) fn write_parameter(&self, tv: TaggedValue, val: TaggedValue) -> bool {
        let Some((_, value)) = self.headered_as(tv, PARAMETER) else {
            return false;
        };
        self.store_word(value, val);
        true
    }

    /// The object trace of the object `tv`, for the walks that
    /// trace by `trace_children`: the reference marker's and the verifier's. A major traces it by the layout table instead, which
    /// each arm matches.
    pub(crate) fn trace_block_object<E: super::gc::ObjectEdges + ?Sized>(
        &self,
        edges: &mut E,
        tv: TaggedValue,
    ) {
        match self.block_object(tv) {
            Some(BlockObject::Code) => self.trace_vm_code(edges, tv),
            Some(BlockObject::Parameter) => {
                let (value, converter) = self
                    .parameter_parts(tv)
                    .expect("a parameter, by its header");
                edges.value(value);
                if let Some(converter) = converter {
                    edges.value(converter);
                }
            }
            // The payload edge (#987, #990, #992): what the entry holds,
            // traced by `trace_host`, which a check build holds to this
            // object as the entry's owner.
            Some(BlockObject::TwClosure) => self.trace_handle(edges, tv, TW_CLOSURE),
            Some(BlockObject::TwContinuation) => self.trace_handle(edges, tv, TW_CONTINUATION),
            Some(BlockObject::Specifier) => self.trace_handle(edges, tv, SPECIFIER),
            // It holds no value; a long name's entry holds bytes, and is
            // reported as every payload is.
            Some(BlockObject::Symbol) => {
                if let Some(id) = self.long_name_id(tv) {
                    #[cfg(any(debug_assertions, feature = "gc-check"))]
                    edges.set_tracing(tv);
                    edges.host(id);
                }
            }
            // Its owner is a fixnum.
            Some(BlockObject::GlobalCell) => {
                edges.value(self.cell_value(tv));
                edges.value(self.cell_keyword(tv));
            }
            // Its flags are a fixnum.
            Some(BlockObject::BindingRecord) => {
                edges.value(self.record_cell(tv));
                if let Some(parent) = self.record_parent(tv) {
                    edges.value(parent);
                }
            }
            Some(BlockObject::MutableCell) => {
                edges.value(self.read_mutable_cell(tv).expect("a cell, by its header"));
            }
            // Its box (4g.3, #1021), which a `delay-force` chain shares.
            Some(BlockObject::Promise) => {
                edges.value(self.promise_box(tv).expect("a promise, by its header"));
            }
            // The thunk, or the value once forced.
            Some(BlockObject::PromiseBox) => match self.promise_box_state(tv) {
                PromiseState::Delayed(value) | PromiseState::Forced(value) => edges.value(value),
            },
            // Its name, a symbol no table holds, which this edge alone keeps
            // (4g.2, #1020).
            Some(BlockObject::PromptTag) => {
                // Not traced: a number, for the tag's written form.
                let (_, name) = self.prompt_tag_parts(tv).expect("a tag, by its header");
                edges.value(name);
            }
            Some(BlockObject::Complex) => {
                let (real, imag) = self.get_complex(tv).expect("a complex, by its header");
                edges.value(real);
                edges.value(imag);
            }
            // Each a fixnum or a bignum.
            Some(BlockObject::Ratnum) => {
                let (num, den) = self.ratnum_parts(tv).expect("a ratnum, by its header");
                edges.value(num);
                edges.value(den);
            }
            // Its type's object (4g.4, #1022), which a record keeps alive,
            // and its fields.
            Some(BlockObject::Record) => {
                let (record_type, fields) = self.get_record(tv).expect("a record, by its word");
                edges.value(record_type);
                fields.iter().for_each(|field| edges.value(field));
            }
            Some(BlockObject::Values) => {
                let values = self.get_values(tv).expect("values, by their header");
                values.iter().for_each(|value| edges.value(value));
            }
            // The VM's head, its extents' vectors and fixnums, and its copy
            // of the register stack, frames' code words and closures and
            // registers among fixnums (#945). Every word, as a vector's: a
            // fixnum and a retired register are no reference, and `edges`
            // passes over them.
            Some(BlockObject::VmContinuation) => {
                let words = self.vm_continuation_words(tv).expect("by its header");
                words.iter().for_each(|word| edges.value(word));
            }
            Some(BlockObject::VmDelimitedContinuation) => {
                let words = self
                    .vm_delimited_continuation_words(tv)
                    .expect("by its header");
                words.iter().for_each(|word| edges.value(word));
            }
            // Weak key, SRFI 124: neither field is an edge. Tracing the key
            // would make the pair strong, and tracing the datum would let a
            // dead key keep it alive, so the marking resolves the two.
            Some(BlockObject::Ephemeron) => {
                let pair = self
                    .ephemeron_state(tv)
                    .expect("an ephemeron, by its header");
                edges.ephemeron_pair(tv, pair);
            }
            // Its message, its irritants' list, and a custom kind's name.
            // Not traced: which kind it is, in its header.
            Some(BlockObject::Condition) => {
                let (message, irritants, extra) = self
                    .condition_words(tv)
                    .expect("a condition, by its header");
                edges.value(message);
                edges.value(irritants);
                edges.value(extra);
            }
            // Its name, a symbol, and its fields' names, a vector of them
            // (4g.5, #1023), which these edges keep, the intern table being
            // weak (5c.6). Its parent and its uid are `#f`, and its other
            // words fixnums.
            Some(BlockObject::RecordType) => {
                let (name, fields) = self
                    .record_type_words(tv)
                    .expect("a record type, by its header");
                edges.value(name);
                edges.value(fields);
            }
            // Its name's symbol (#790), which this edge keeps: the intern
            // table is weak (5c.6), and holds no relinked one's. Its set's
            // id and its location's are no values, and are recorded so that
            // the sweep keeps their entries (#788, #791): an identifier with
            // no location sets bit 0, which is no entry's and is never
            // read. Not traced: its two flags, in its header.
            Some(BlockObject::Identifier) => {
                let super::IdentifierData {
                    name,
                    scopes,
                    source,
                    // A flag.
                    written: _,
                    // A flag: whether `name` is a relinked spelling's symbol.
                    relinked: _,
                } = self.identifier(tv).expect("an identifier, by its header");
                edges.value(name);
                edges.scope_set(scopes.index());
                edges.source(source.index());
            }
            // Its datum and its home's specifier, or an immediate for none;
            // and its two sets and its location, no values, recorded as an
            // identifier's are.
            Some(BlockObject::Syntax) => {
                let super::block_syntax::SyntaxData {
                    datum,
                    home,
                    scopes,
                    pending,
                    source,
                } = self
                    .syntax_data(tv)
                    .expect("a syntax object, by its header");
                edges.value(datum);
                edges.value(home);
                edges.syntax_set(scopes.index());
                edges.syntax_set(pending.index());
                edges.source(source.index());
            }
            // Its literals (#718), a vector or `#f`; the payload edge (#1026),
            // its body and its carried relinks' records (#837); and its
            // template scopes' set, no value, recorded as an identifier's is
            // so that the sweep keeps it while the macro lives (#789). Not
            // traced: how many relinks the payload carries, in its header.
            Some(BlockObject::Macro) => {
                let (
                    id,
                    literals,
                    scopes,
                    // A count.
                    _,
                ) = self.macro_words(tv).expect("a macro, by its header");
                #[cfg(any(debug_assertions, feature = "gc-check"))]
                edges.set_tracing(tv);
                edges.host(id);
                edges.value(literals);
                edges.scope_set(scopes.index());
            }
            // A primitive's index, a datum label's number, which syntactic
            // keyword, an `f64`, and the number of a port's entry in the
            // `PortTable`, which holds a Rust port, buffers, a file handle,
            // a position and flags (#785), a bytevector's bytes and a
            // bignum's digits: no value.
            Some(
                BlockObject::Primitive
                | BlockObject::LabelPlaceholder
                | BlockObject::CoreSyntax
                | BlockObject::Flonum
                | BlockObject::Port
                | BlockObject::Bytevector
                | BlockObject::Bignum,
            ) => {}
            // A word that names no object holds nothing the walk can reach.
            None => {}
        }
    }

    /// Report the payload of the handle `tv`, of the kind whose header ends
    /// in `code`.
    fn trace_handle<E: super::gc::ObjectEdges + ?Sized>(
        &self,
        edges: &mut E,
        tv: TaggedValue,
        code: u64,
    ) {
        #[cfg(any(debug_assertions, feature = "gc-check"))]
        edges.set_tracing(tv);
        if let Some((_, id)) = self.handle(tv, code) {
            edges.host(id);
        }
    }

    /// The bytes the object `tv` is charged, a code descriptor's
    /// apart: its granules, and a captured continuation's payload, as a
    /// major counts them.
    #[cfg(test)]
    pub(crate) fn block_object_size(&self, tv: TaggedValue) -> usize {
        match self.block_object(tv) {
            Some(BlockObject::Primitive) => PRIMITIVE_BYTES,
            Some(BlockObject::Parameter) => PARAMETER_BYTES,
            Some(BlockObject::TwClosure | BlockObject::Specifier) => HANDLE_BYTES,
            Some(BlockObject::TwContinuation) => {
                let k = self.get_continuation(tv).expect("a continuation");
                HANDLE_BYTES + account::cps_continuation_payload(&k)
            }
            Some(BlockObject::Symbol) => {
                super::symbols::charged_bytes(self.get_symbol_name(tv).expect("a symbol").len())
            }
            Some(BlockObject::GlobalCell | BlockObject::BindingRecord) => {
                super::block_records::RECORD_BYTES
            }
            Some(BlockObject::MutableCell) => block_boxes::CELL_BYTES,
            Some(BlockObject::Promise) => block_boxes::PROMISE_BYTES,
            Some(BlockObject::PromiseBox) => block_boxes::PROMISE_BOX_BYTES,
            Some(BlockObject::PromptTag) => block_boxes::PROMPT_TAG_BYTES,
            Some(BlockObject::LabelPlaceholder) => block_boxes::PLACEHOLDER_BYTES,
            Some(BlockObject::CoreSyntax) => block_boxes::MARKER_BYTES,
            Some(BlockObject::Flonum) => block_numbers::FLONUM_BYTES,
            Some(BlockObject::Complex) => block_numbers::COMPLEX_BYTES,
            Some(BlockObject::Ephemeron) => super::block_ephemerons::EPHEMERON_BYTES,
            Some(BlockObject::Condition) => super::block_conditions::CONDITION_BYTES,
            Some(BlockObject::RecordType) => super::block_record_types::RECORD_TYPE_BYTES,
            Some(BlockObject::Identifier) => super::block_identifiers::IDENTIFIER_BYTES,
            Some(BlockObject::Syntax) => super::block_syntax::SYNTAX_BYTES,
            Some(BlockObject::Port) => super::block_ports::PORT_BYTES,
            Some(BlockObject::Bytevector) => {
                super::bytevector_bytes(self.bytevector_len(tv).expect("a bytevector"))
            }
            Some(BlockObject::Bignum) => self.limbs(tv).expect("a bignum").bytes(),
            Some(BlockObject::Ratnum) => super::block_bignums::RATNUM_BYTES,
            Some(BlockObject::Record) => {
                let (_, fields) = self.get_record(tv).expect("a record");
                super::block_record_instances::record_bytes(fields.len())
            }
            Some(BlockObject::Values) => {
                super::block_values::values_bytes(self.get_values(tv).expect("values").len())
            }
            Some(BlockObject::VmContinuation) => {
                let words = self.vm_continuation_words(tv).expect("a continuation");
                super::vm_continuation_bytes(words.len())
            }
            Some(BlockObject::VmDelimitedContinuation) => {
                let words = self.vm_delimited_continuation_words(tv);
                super::vm_continuation_bytes(words.expect("a continuation").len())
            }
            Some(BlockObject::Macro) => {
                let (.., carried) = self.macro_words(tv).expect("a macro, by its header");
                super::block_macros::MACRO_BYTES
                    + super::block_macros::relink_bytes(carried as usize)
            }
            Some(BlockObject::Code) | None => unreachable!("sized elsewhere, or no object"),
        }
    }

    /// Whether `tv` is an immortal object, which is live whatever a marking
    /// reaches: the reference marking notes none.
    pub(crate) fn is_immortal(&self, tv: TaggedValue) -> bool {
        tv.is_object() && self.regions().is_immortal(tv.to_word())
    }

    /// How many immortal objects the heap holds, primitives and since 5c.10
    /// syntactic keywords' markers, and their bytes: for the tests that a
    /// running program makes no more of them.
    #[doc(hidden)]
    pub fn immortal_counts(&self) -> (usize, usize) {
        self.immortals.get()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn primitive(name: &'static str) -> Rc<Procedure> {
        Procedure::primitive(name, Arity::Exact(1), Rc::from(name), Some(7))
    }

    /// A primitive's word, its payload read back, its identity and its
    /// bytes.
    #[test]
    fn a_primitive_is_an_immortal_object_naming_its_table_entry() {
        let heap = Heap::new();
        let before = heap.immortal_counts();
        let proc = primitive("car");
        // One `Rc` in two procedures: two words, so not `eq?` (#1025).
        let a = heap.alloc_procedure(Rc::clone(&proc));
        let b = heap.alloc_procedure(proc);
        assert!(a.is_object() && !a.is_record_word());
        assert!(!heap.values_eq(a, b) && heap.values_eq(a, a));
        assert!(Rc::ptr_eq(
            &heap.get_procedure(a).unwrap(),
            &heap.get_procedure(b).unwrap()
        ));
        assert_eq!(heap.get_object_type(a), HeapObjectType::Procedure);
        assert!(heap.is_procedure(a) && !heap.is_parameter(a));
        assert_eq!(heap.type_name(a), "procedure");
        let after = heap.immortal_counts();
        assert_eq!((after.0 - before.0, after.1 - before.1), (2, 32));
        assert!(heap.get_procedure(TaggedValue::fixnum(7)).is_none());
    }

    /// The primitives a running program can ask for again are one a name.
    #[test]
    fn a_shared_primitive_is_made_once() {
        let heap = Heap::new();
        let cons = heap.shared_primitive("cons", Arity::Exact(2), "scheme.base/cons", Some(3));
        let count = heap.immortal_counts();
        for _ in 0..10 {
            let again = heap.shared_primitive("cons", Arity::Exact(2), "scheme.base/cons", Some(3));
            assert!(heap.values_eq(cons, again));
        }
        assert_eq!(heap.immortal_counts(), count);
        let list = heap.shared_primitive("list", Arity::Min(0), "scheme.base/list", Some(4));
        assert!(!heap.values_eq(cons, list));
    }

    /// A parameter's words, with a converter and without, `#f` as one, and
    /// the store of its value.
    #[test]
    fn a_parameter_holds_its_value_and_its_converter() {
        let heap = Heap::new();
        let pair = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        for converter in [None, Some(TaggedValue::FALSE), Some(pair)] {
            let parameter = heap.alloc_parameter(TaggedValue::fixnum(1), converter);
            assert!(heap.is_parameter(parameter) && heap.is_procedure(parameter));
            assert_eq!(heap.get_object_type(parameter), HeapObjectType::Parameter);
            assert_eq!(heap.type_name(parameter), "parameter");
            assert_eq!(
                heap.parameter_parts(parameter),
                Some((TaggedValue::fixnum(1), converter))
            );
            assert!(heap.write_parameter(parameter, pair));
            assert_eq!(heap.parameter_parts(parameter), Some((pair, converter)));
            assert!(heap.get_procedure(parameter).is_none());
        }
        assert!(!heap.write_parameter(pair, pair));
        assert_eq!(heap.parameter_parts(TaggedValue::FALSE), None);
    }

    /// A word whose address is outside the data is refused in every build,
    /// at the trust boundary (§11.3).
    #[test]
    #[should_panic(expected = "not a word of the data")]
    fn an_object_word_outside_the_data_is_refused_in_every_build() {
        let heap = Heap::new();
        // SAFETY: deliberately a word no object has: an address past every
        // reservation's end; the accessor refuses it before it reads
        // anything.
        let past = unsafe { TaggedValue::from_word(Word::from_raw(((1 << 47) - 16) | 0b1111)) };
        heap.get_procedure(past);
    }
}
