//! The fixed-size kinds that hold a word or two and own no Rust value
//! (`PRD/GC_PRD.md` §6; GC stage 5c.10, #1055): a captured variable's cell,
//! a promise and its box, a prompt tag, the parser's label placeholder and a
//! syntactic keyword's marker. Each is headered under `111`, as the kinds of
//! `heap/block_objects.rs` are, and read through [`Heap::headered_as`], with
//! the checks that module names.
//!
//! **A cell** is 16 B, its header and its value. A cell lives as long as the
//! closures that captured its variable, so it goes where they do, to the
//! apart lane (5c.4).
//!
//! **A promise** is 16 B, its header and its box's word; **the box** is 32 B,
//! its header, `done`, a fixnum that says whether the promise is forced, and
//! its thunk or its value. No program holds a box. Both go to the pairs'
//! lane: a stream's promises are its pairs' cdrs.
//!
//! **A prompt tag** is 32 B, its header, its number and its name's symbol,
//! and **a label placeholder** 16 B, its header and its label, both in the
//! pairs' lane, and written by nothing after they are made.
//!
//! **A syntactic keyword's marker** is immortal, 16 B, its header and its
//! form's place in [`ALL_CORE_FORMS`]. A marker is its form's identity, one a
//! form and heap ([`Heap::core_syntax`]), so the binary bounds how many there
//! are (M1). No major marks one, and their table is no root.

use super::block_objects::{
    CORE_SYNTAX, LABEL_PLACEHOLDER, MUTABLE_CELL, PROMISE, PROMISE_BOX, PROMPT_TAG, kind_bytes,
};
use super::block_pairs::collector_out;
use super::layouts::{
    CoreSyntax, LabelPlaceholder, MutableCell, Promise, PromiseBox, PromptTag as PromptTagLayout,
};
use super::{Heap, PromiseState, check_storable};
use crate::census::Site;
use crate::core_syntax::{ALL_CORE_FORMS, CoreForm};
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, HeapSlot, Word};

pub(crate) const CELL_BYTES: usize = kind_bytes(&MutableCell::LAYOUT);
pub(crate) const PROMISE_BYTES: usize = kind_bytes(&Promise::LAYOUT);
pub(crate) const PROMISE_BOX_BYTES: usize = kind_bytes(&PromiseBox::LAYOUT);
pub(crate) const PROMPT_TAG_BYTES: usize = kind_bytes(&PromptTagLayout::LAYOUT);
pub(crate) const PLACEHOLDER_BYTES: usize = kind_bytes(&LabelPlaceholder::LAYOUT);
pub(crate) const MARKER_BYTES: usize = kind_bytes(&CoreSyntax::LAYOUT);

/// The second field of a box and of a tag.
const SECOND: usize = 16;

// Each kind's first field is the word `Heap::headered` answers beside the
// header; the words `alloc_words` writes are the kind's, in order.
const _: () = {
    assert!(std::mem::offset_of!(MutableCell, value) == 8 && CELL_BYTES == 16);
    assert!(std::mem::offset_of!(Promise, promise_box) == 8 && PROMISE_BYTES == 16);
    assert!(std::mem::offset_of!(PromiseBox, done) == 8 && PROMISE_BOX_BYTES == 32);
    assert!(std::mem::offset_of!(PromiseBox, value) == SECOND);
    assert!(std::mem::offset_of!(PromptTagLayout, id) == 8 && PROMPT_TAG_BYTES == 32);
    assert!(std::mem::offset_of!(PromptTagLayout, name) == SECOND);
    assert!(std::mem::offset_of!(LabelPlaceholder, label) == 8 && PLACEHOLDER_BYTES == 16);
    assert!(std::mem::offset_of!(CoreSyntax, form) == 8 && MARKER_BYTES == 16);
};

/// A box's `done` where the promise is forced, fixnum 1; fixnum 0 where it
/// is not.
const DONE: Word = Word::from_raw(1 << 3);
const NOT_DONE: Word = Word::from_raw(0);

/// The word past a 32 B kind's last field: fixnum 0 (Invariant W).
const PADDING: u64 = 0;

/// Where an allocation goes in the small-object space.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Lane {
    /// Beside the pairs: for what a program keeps as it keeps its pairs.
    Pairs,
    /// Apart, for what mostly dies before the next major
    /// (`MarkRegion::alloc_apart_bound`, 5c.4).
    Apart,
}

impl Heap {
    /// An object of `words`, a whole kind's, header and padding included.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    #[inline(always)]
    fn alloc_words<const N: usize>(&mut self, words: [u64; N], lane: Lane) -> TaggedValue {
        const { assert!(N == 2 || N == 4, "a kind of one granule or two") };
        let bytes = N * 8;
        self.note_alloc(bytes);
        self.block_objects_since_gc += 1;
        self.block_bytes_since_gc += bytes;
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
        // just took: 16-aligned, of the data, reached through the
        // reservation's provenance, and named by no word until this one is
        // made (the raw access `HeapSlot::at`'s contract allows for an
        // object's words written as it is made).
        unsafe { start.cast().write(words) };
        self.object_word(start)
    }

    /// The second field's slot of `tv`, an object of this module's of 32 B,
    /// whose header its caller has read.
    #[inline]
    #[track_caller]
    fn second_slot(&self, tv: TaggedValue) -> &HeapSlot {
        let start = Address::of_word(tv.to_word()).get();
        self.regions().word_slot(Address::new(start + SECOND))
    }

    // =====================================================================
    // Cells (set! on captured variables)
    // =====================================================================

    /// Allocate a `MutableCell` containing `val`.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_mutable_cell(&mut self, val: TaggedValue) -> TaggedValue {
        check_storable(val, "cell");
        let cell = self.alloc_words([MUTABLE_CELL, val.raw()], Lane::Apart);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(cell, crate::census::imp::V_CELL, CELL_BYTES, CELL_BYTES);
        cell
    }

    /// Read the value inside a `MutableCell`.
    ///
    /// Returns `None` if `ptr` does not point to a `MutableCell`.
    ///
    /// Always inlined, as a pair's `car` is: the VM's `ReadCell` called it
    /// out of line under a plain `#[inline]`, about 20 instructions a read.
    #[inline(always)]
    pub fn read_mutable_cell(&self, ptr: TaggedValue) -> Option<TaggedValue> {
        let (_, value) = self.headered_as(ptr, MUTABLE_CELL)?;
        Some(Self::read_object_word(ptr, value))
    }

    /// Write a new value into a `MutableCell`, as the funnel does
    /// ([`CellValue`](crate::CellValue)).
    ///
    /// Returns `false` if `ptr` does not point to a `MutableCell`.
    #[inline(always)]
    pub(crate) fn write_mutable_cell(&mut self, ptr: TaggedValue, val: TaggedValue) -> bool {
        let Some((_, value)) = self.headered_as(ptr, MUTABLE_CELL) else {
            return false;
        };
        check_storable(val, "cell");
        crate::census::store(Site::MutableCell, Some(ptr), val);
        value.store(val.to_word());
        true
    }

    /// Returns `true` if `ptr` is a `MutableCell`.
    #[inline]
    pub fn is_mutable_cell(&self, ptr: TaggedValue) -> bool {
        self.headered_as(ptr, MUTABLE_CELL).is_some()
    }

    // =====================================================================
    // Promises
    // =====================================================================

    /// Allocate a promise in `state`, with a box of its own. Only core
    /// writes the box afterwards (#708). Allocation does not collect, so
    /// the box, held only in a local between the two, cannot be freed.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub fn alloc_promise(&mut self, state: PromiseState) -> TaggedValue {
        let (done, value) = state.words();
        check_storable(value, "promise");
        let words = [PROMISE_BOX, done.raw(), value.raw(), PADDING];
        let promise_box = self.alloc_words(words, Lane::Pairs);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            promise_box,
            crate::census::imp::V_PROMISE_BOX,
            PROMISE_BOX_BYTES,
            PROMISE_BOX_BYTES,
        );
        self.alloc_promise_over(promise_box)
    }

    /// A promise whose box is `promise_box`: a new promise's, or in a test
    /// one another promise has.
    pub(super) fn alloc_promise_over(&mut self, promise_box: TaggedValue) -> TaggedValue {
        let promise = self.alloc_words([PROMISE, promise_box.raw()], Lane::Pairs);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            promise,
            crate::census::imp::V_PROMISE,
            PROMISE_BYTES,
            PROMISE_BYTES,
        );
        promise
    }

    /// Check if value is a promise
    #[inline]
    pub fn is_promise(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, PROMISE).is_some()
    }

    /// The word of the promise `tv`'s box, if `tv` is a promise.
    /// Crate-private, as the funnel's: outside core a promise is read by
    /// value ([`Self::promise_state`]) and written through
    /// [`PromiseBox`](crate::PromiseBox) or
    /// [`MachinePromiseBox`](crate::MachinePromiseBox) (#708).
    #[inline]
    pub(crate) fn promise_box(&self, tv: TaggedValue) -> Option<TaggedValue> {
        let (_, promise_box) = self.headered_as(tv, PROMISE)?;
        Some(Self::read_object_word(tv, promise_box))
    }

    /// The state a promise's box holds. `promise_box` is a box's word.
    #[inline]
    #[track_caller]
    pub(crate) fn promise_box_state(&self, promise_box: TaggedValue) -> PromiseState {
        let done = self.box_done(promise_box).load();
        let value = Self::read_object_word(promise_box, self.second_slot(promise_box));
        if done == DONE {
            PromiseState::Forced(value)
        } else {
            PromiseState::Delayed(value)
        }
    }

    /// The `done` slot of the box `promise_box`.
    ///
    /// # Panics
    ///
    /// If it is no box: every caller has its word from a promise.
    #[inline]
    #[track_caller]
    fn box_done(&self, promise_box: TaggedValue) -> &HeapSlot {
        match self.headered_as(promise_box, PROMISE_BOX) {
            Some((_, done)) => done,
            None => unreachable!("a promise's word names its box"),
        }
    }

    /// The state of the promise `tv`, copied out, or `None` if `tv` is none.
    #[inline]
    pub fn promise_state(&self, tv: TaggedValue) -> Option<PromiseState> {
        let promise_box = self.promise_box(tv)?;
        Some(self.promise_box_state(promise_box))
    }

    /// The one write of a box's state, beneath the funnel's promise writers
    /// (`heap/cx/funnel.rs`), which check the value and count the store.
    #[inline]
    #[track_caller]
    pub(super) fn set_promise_box_state(&mut self, promise_box: TaggedValue, state: PromiseState) {
        let (done, value) = state.words();
        self.box_done(promise_box).store(done);
        self.second_slot(promise_box).store(value.to_word());
    }

    /// The one write of a promise's word, beneath the funnel's
    /// `write_promise_box_word`, which counts it: `promise` takes the box
    /// `promise_box`.
    #[inline]
    #[track_caller]
    pub(super) fn set_promise_box_word(&mut self, promise: TaggedValue, promise_box: TaggedValue) {
        match self.headered_as(promise, PROMISE) {
            Some((_, held)) => held.store(promise_box.to_word()),
            None => unreachable!("re-pointing a promise's box on a non-promise"),
        }
    }

    // =====================================================================
    // Prompt tags and label placeholders
    // =====================================================================

    /// A prompt tag of the number `id` and the name `name`, a symbol
    /// ([`Heap::alloc_prompt_tag`]).
    pub(super) fn alloc_prompt_tag_named(&mut self, id: u64, name: TaggedValue) -> TaggedValue {
        // A process makes fewer tags than a fixnum counts.
        let id = TaggedValue::fixnum(id as i64);
        let tag = self.alloc_words([PROMPT_TAG, id.raw(), name.raw(), PADDING], Lane::Pairs);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            tag,
            crate::census::imp::V_PROMPT_TAG,
            PROMPT_TAG_BYTES,
            PROMPT_TAG_BYTES,
        );
        tag
    }

    /// Check if value is a continuation prompt tag
    #[inline]
    pub fn is_prompt_tag(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, PROMPT_TAG).is_some()
    }

    /// A prompt tag's number and name symbol, if `tv` is a prompt tag.
    pub fn prompt_tag_parts(&self, tv: TaggedValue) -> Option<(u64, TaggedValue)> {
        let (_, id) = self.headered_as(tv, PROMPT_TAG)?;
        let id = Self::read_object_word(tv, id).as_fixnum_unchecked();
        Some((id as u64, Self::read_object_word(tv, self.second_slot(tv))))
    }

    /// Allocate a parser label placeholder
    pub fn alloc_label_placeholder(&mut self, label: usize) -> TaggedValue {
        let placeholder = self.alloc_words([LABEL_PLACEHOLDER, label as u64], Lane::Pairs);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            placeholder,
            crate::census::imp::V_PLACEHOLDER,
            PLACEHOLDER_BYTES,
            PLACEHOLDER_BYTES,
        );
        placeholder
    }

    /// The label a placeholder stands for, if `tv` is one: the parser's
    /// `#n#` before its `#n=` (#704).
    #[inline]
    pub fn label_placeholder(&self, tv: TaggedValue) -> Option<usize> {
        // Raw, not a value: a label may be any `usize`, `GC_POISON`'s bits
        // among them, so the header alone is held to the poison.
        let (_, label) = self.headered_as(tv, LABEL_PLACEHOLDER)?;
        Some(label.load().raw() as usize)
    }

    // =====================================================================
    // Syntactic keywords' markers
    // =====================================================================

    /// The marker bound to a syntactic keyword, interning it on first use.
    ///
    /// One object per form per heap, so `eqv?` answers yes for two references
    /// to the same keyword however they were imported — which is what lets a
    /// renamed `blk` and the original `begin` still be one form.
    ///
    /// # Panics
    ///
    /// On a form's first use, while a collection has the collector out.
    pub fn core_syntax(&mut self, form: CoreForm) -> TaggedValue {
        if let Some(&marker) = self.core_syntax_table.get(&form) {
            return marker;
        }
        let place = (ALL_CORE_FORMS.iter())
            .position(|&listed| listed == form)
            .expect("`ALL_CORE_FORMS` lists every form");
        let place = TaggedValue::fixnum(place as i64);
        let marker = self.alloc_immortal_words([CORE_SYNTAX, place.raw()]);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            marker,
            crate::census::imp::V_CORE_SYNTAX,
            MARKER_BYTES,
            MARKER_BYTES,
        );
        self.core_syntax_table.insert(form, marker);
        marker
    }

    /// The marker of `form` if one has been interned ([`Heap::core_syntax`]),
    /// without interning it: for a comparison by identity, which no marker
    /// not yet made can pass (#704).
    pub fn interned_core_syntax(&self, form: CoreForm) -> Option<TaggedValue> {
        self.core_syntax_table.get(&form).copied()
    }

    /// The form this value denotes, if it is a syntactic-keyword marker.
    #[inline]
    pub fn get_core_syntax(&self, tv: TaggedValue) -> Option<CoreForm> {
        let (_, form) = self.headered_as(tv, CORE_SYNTAX)?;
        let place = Self::read_object_word(tv, form).as_fixnum_unchecked();
        Some(ALL_CORE_FORMS[place as usize])
    }
}

impl PromiseState {
    /// The words of a box in this state: `done`, and the thunk or the value.
    #[inline(always)]
    fn words(self) -> (Word, TaggedValue) {
        match self {
            PromiseState::Delayed(thunk) => (NOT_DONE, thunk),
            PromiseState::Forced(value) => (DONE, value),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::HeapObjectType;

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    /// `done` is a fixnum, as the layout says.
    #[test]
    fn a_boxs_done_is_a_fixnum() {
        assert_eq!(DONE, n(1).to_word());
        assert_eq!(NOT_DONE, n(0).to_word());
    }

    /// A cell's value, as made and as written, and no cell's.
    #[test]
    fn a_cell_holds_its_value() {
        let mut heap = Heap::new();
        let pair = heap.alloc_pair(n(1), n(2));
        let before = heap.bytes_allocated();
        let cell = heap.alloc_mutable_cell(pair);
        assert_eq!(heap.bytes_allocated() - before, CELL_BYTES as u64);
        assert!(cell.is_block_object() && !cell.is_arena_object());
        assert!(heap.is_mutable_cell(cell) && !heap.is_promise(cell));
        assert_eq!(heap.get_object_type(cell), HeapObjectType::MutableCell);
        assert_eq!(heap.type_name(cell), "mutable-cell");
        assert_eq!(heap.read_mutable_cell(cell), Some(pair));
        assert!(heap.write_mutable_cell(cell, TaggedValue::FALSE));
        assert_eq!(heap.read_mutable_cell(cell), Some(TaggedValue::FALSE));
        for other in [pair, n(3), TaggedValue::NULL] {
            assert!(!heap.is_mutable_cell(other));
            assert_eq!(heap.read_mutable_cell(other), None);
            assert!(!heap.write_mutable_cell(other, n(0)));
        }
        assert_eq!(heap.car(pair), n(1), "untouched");
    }

    fn shown(state: Option<PromiseState>) -> (bool, TaggedValue) {
        match state.expect("a promise") {
            PromiseState::Delayed(thunk) => (false, thunk),
            PromiseState::Forced(value) => (true, value),
        }
    }

    /// A promise's two objects, in both states, and `promise-update!`: the
    /// outer promise takes the inner's state, and the inner the outer's box,
    /// so that forcing one is seen through the other (SRFI 45).
    #[test]
    fn a_promise_reads_its_state_through_its_box() {
        let mut heap = Heap::new();
        let before = heap.bytes_allocated();
        let outer = heap.alloc_promise(PromiseState::Delayed(n(1)));
        let charged = (PROMISE_BYTES + PROMISE_BOX_BYTES) as u64;
        assert_eq!(heap.bytes_allocated() - before, charged);
        let inner = heap.alloc_promise(PromiseState::Forced(TaggedValue::FALSE));
        for promise in [outer, inner] {
            assert!(heap.is_promise(promise) && !heap.is_procedure(promise));
            assert_eq!(heap.get_object_type(promise), HeapObjectType::Promise);
            assert_eq!(heap.type_name(promise), "promise");
            let promise_box = heap.promise_box(promise).expect("its box");
            assert!(!heap.is_promise(promise_box));
            assert_eq!(heap.type_name(promise_box), "promise-box");
            assert_eq!(
                heap.get_object_type(promise_box),
                HeapObjectType::PromiseBox
            );
        }
        assert_eq!(shown(heap.promise_state(outer)), (false, n(1)));
        assert_eq!(shown(heap.promise_state(inner)), (true, TaggedValue::FALSE));

        // The inner promise is delayed again under a thunk of its own, as a
        // `delay-force` chain's is.
        let inner = heap.alloc_promise(PromiseState::Delayed(n(2)));
        heap.promise_update(outer, inner);
        assert_eq!(heap.promise_box(inner), heap.promise_box(outer));
        assert_eq!(shown(heap.promise_state(outer)), (false, n(2)));
        let shared = heap.promise_box(outer).expect("its box");
        heap.set_promise_box_state(shared, PromiseState::Forced(n(3)));
        assert_eq!(shown(heap.promise_state(inner)), (true, n(3)));
        assert!(heap.promise_state(n(1)).is_none());
        assert!(heap.promise_state(shared).is_none(), "a box is no promise");
    }

    /// A tag's number and name, and a placeholder's label, the largest a
    /// lexer reads among them.
    #[test]
    fn a_tag_and_a_placeholder_hold_their_words() {
        let mut heap = Heap::new();
        let a = heap.alloc_prompt_tag("a");
        let b = heap.alloc_prompt_tag("a");
        assert!(heap.is_prompt_tag(a) && !heap.values_eq(a, b));
        assert_eq!(heap.get_object_type(a), HeapObjectType::PromptTag);
        assert_eq!(heap.type_name(a), "continuation-prompt-tag");
        let (first, name) = heap.prompt_tag_parts(a).expect("a tag");
        let (second, _) = heap.prompt_tag_parts(b).expect("a tag");
        assert!(second > first);
        assert_eq!(heap.get_symbol_name(name), Some("a"));
        for label in [0, 7, usize::MAX] {
            let placeholder = heap.alloc_label_placeholder(label);
            assert_eq!(heap.label_placeholder(placeholder), Some(label));
            assert_eq!(
                heap.get_object_type(placeholder),
                HeapObjectType::LabelPlaceholder
            );
            assert_eq!(heap.type_name(placeholder), "label-placeholder");
            assert!(heap.prompt_tag_parts(placeholder).is_none());
        }
        assert_eq!(heap.label_placeholder(a), None);
    }

    /// Every form's marker is one immortal object, whose form it reads back.
    #[test]
    fn a_marker_is_its_forms_one_immortal_object() {
        let mut heap = Heap::new();
        assert_eq!(heap.interned_core_syntax(CoreForm::If), None);
        let before = heap.immortal_counts();
        let markers: Vec<TaggedValue> = (ALL_CORE_FORMS.iter())
            .map(|&form| heap.core_syntax(form))
            .collect();
        let after = heap.immortal_counts();
        let forms = ALL_CORE_FORMS.len();
        assert_eq!(
            (after.0 - before.0, after.1 - before.1),
            (forms, forms * MARKER_BYTES)
        );
        for (&form, &marker) in ALL_CORE_FORMS.iter().zip(&markers) {
            assert_eq!(heap.get_core_syntax(marker), Some(form));
            assert_eq!(heap.core_syntax(form), marker);
            assert_eq!(heap.interned_core_syntax(form), Some(marker));
            assert_eq!(heap.get_object_type(marker), HeapObjectType::CoreSyntax);
            assert_eq!(heap.type_name(marker), "syntax");
            assert!(heap.is_immortal(marker));
        }
        assert_eq!(heap.immortal_counts(), after, "made once");
        assert_eq!(heap.get_core_syntax(n(0)), None);
    }
}
