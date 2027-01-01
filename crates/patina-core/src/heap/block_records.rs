//! A global cell and a binding record (`PRD/GC_PRD.md` §6; GC stage 5c.8,
//! #1055), in the non-moving space: what `binding_record.rs` makes and reads
//! a namespace's bindings through. Neither is ever a program's value.
//!
//! **The layouts.** Each is 32 B, headered under `1111` as the kinds of
//! `heap/block_objects.rs` are. A cell is its header, its value, the keyword
//! that it is bound to where it is no variable, and its owner, a fixnum. A
//! record is its header, its cell, its parent's record where it is a host
//! namespace's read-through record (fixnum 0 where it is not), and its flags,
//! a fixnum. What a linked global
//! reads, a record's cell and a cell's value, is the word after the header,
//! so [`Regions::granule_slots_of`](patina_gc::space::blocks::Regions) reaches
//! it with one range check, as it reached a pair's car while both were pairs.
//!
//! **A keyword has a word of its own** (#1624), a macro or the marker of a
//! form of the language, and the value word beside it holds
//! `TaggedValue::UNBOUND` then. So a linked read of a variable takes a keyword
//! for a name that is not bound, by the one test it makes, and its cold path
//! tells the two apart.
//!
//! §6 gives each a word for its name's symbol. Nothing would read one, and to
//! fill it would intern a name at each define and import: a cell's is the
//! keyword's, and a record's the parent's.
//!
//! **What each accessor checks.** In every build, that the address is in the
//! reservation's data. A check build also refuses a stale stamp and a header
//! that is not the kind's; a release build reads no header, since a linked
//! read is two of these and every word that reaches one is a [`Record`]'s or
//! a [`BindingCell`]'s, which only `binding_record.rs` makes.
//!
//! [`Record`]: crate::binding_record::Record
//! [`BindingCell`]: crate::binding_record::BindingCell

use super::block_objects::{BINDING_RECORD, CORE_SYNTAX, GLOBAL_CELL, HEADER_CODE, MACRO};
use super::layouts::{BindingRecord, GlobalCell};
use super::{GC_CHECK, Heap, check_storable};
use crate::census::Site;
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, HeapSlot};

/// What a cell takes in the blocks, and a record.
pub(crate) const RECORD_BYTES: usize = match BindingRecord::LAYOUT.size_for(0) {
    Some(bytes) => bytes,
    None => panic!("a fixed-size kind"),
};

const KEYWORD: usize = std::mem::offset_of!(GlobalCell, keyword);
const OWNER: usize = std::mem::offset_of!(GlobalCell, owner);
/// A cell's keyword word where it is bound to none.
const NO_KEYWORD: TaggedValue = TaggedValue::FALSE;
const PARENT: usize = std::mem::offset_of!(BindingRecord, parent);
const FLAGS: usize = std::mem::offset_of!(BindingRecord, flags);

const _: () = {
    assert!(matches!(GlobalCell::LAYOUT.size_for(0), Some(RECORD_BYTES)) && RECORD_BYTES == 32);
    // The word a linked read takes is the one beside the header.
    assert!(std::mem::offset_of!(GlobalCell, value) == 8);
    assert!(std::mem::offset_of!(BindingRecord, cell) == 8);
    // The four words `alloc_record_words` writes, in order.
    assert!(KEYWORD == 16 && OWNER == 24);
    assert!(PARENT == 16 && FLAGS == 24);
};

/// A check build's failure: a word read as a cell or a record whose object
/// is another kind's.
#[cold]
#[inline(never)]
#[track_caller]
fn not_the_kind(word: TaggedValue, kind: &str, header: u64) -> ! {
    panic!(
        "{:#018x} is no {kind}: its header is {header:#x} (5c.8, #1055)",
        word.raw()
    )
}

impl Heap {
    /// Whether `value` is what a keyword is bound to: a macro, or the marker of
    /// a form of the language. A program never has one as a value (#1624). One
    /// load, and for an object with a header alone: the tree-walker asks it of
    /// each variable it reads.
    #[inline]
    pub fn is_keyword(&self, value: TaggedValue) -> bool {
        self.headered(value)
            .is_some_and(|(header, _)| matches!(header & HEADER_CODE, MACRO | CORE_SYNTAX))
    }

    /// What both backends say of a read of `name`, or an assignment to it,
    /// where it is bound to `bound`, if that is a keyword (#1624): what the
    /// desugarer says where it finds one in the place of a variable. `None` if
    /// it is none.
    #[cold]
    pub fn syntax_as_a_value(&self, name: &str, bound: TaggedValue) -> Option<String> {
        self.is_keyword(bound).then(|| {
            let kind = if self.is_macro(bound) {
                "a macro"
            } else {
                "a syntactic keyword"
            };
            format!("invalid use of syntax as a value: `{name}` is {kind}")
        })
    }

    /// The value word and the keyword word of a cell bound to `value`.
    fn cell_words(&self, value: TaggedValue) -> (TaggedValue, TaggedValue) {
        if self.is_keyword(value) {
            (TaggedValue::UNBOUND, value)
        } else {
            (value, NO_KEYWORD)
        }
    }

    /// A cell bound to `value`, whose owner word is `owner`
    /// (`BindingCell::new_own`, `BindingCell::free`).
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub(crate) fn alloc_global_cell(&self, value: TaggedValue, owner: TaggedValue) -> TaggedValue {
        check_storable(value, "binding cell");
        debug_assert!(owner.is_fixnum());
        let (value, keyword) = self.cell_words(value);
        let cell = self.alloc_old_words([GLOBAL_CELL, value.raw(), keyword.raw(), owner.raw()]);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            cell,
            crate::census::imp::V_GLOBAL_CELL,
            RECORD_BYTES,
            RECORD_BYTES,
        );
        cell
    }

    /// A record over `cell`, read through `parent` where it has one, with
    /// `flags` (`Record`'s constructors).
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub(crate) fn alloc_binding_record(
        &self,
        cell: TaggedValue,
        parent: Option<TaggedValue>,
        flags: TaggedValue,
    ) -> TaggedValue {
        debug_assert!(flags.is_fixnum());
        let record = self.alloc_old_words([
            BINDING_RECORD,
            cell.raw(),
            parent.unwrap_or(TaggedValue::fixnum(0)).raw(),
            flags.raw(),
        ]);
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            record,
            crate::census::imp::V_BINDING_RECORD,
            RECORD_BYTES,
            RECORD_BYTES,
        );
        record
    }

    /// The word after the header of the cell or record `word`, whose header
    /// ends in `code`.
    #[inline(always)]
    #[track_caller]
    fn record_slot(&self, word: TaggedValue, code: u64, kind: &'static str) -> &HeapSlot {
        debug_assert!(word.is_headered());
        let regions = self.regions();
        regions.check_stamp(word.to_word());
        let (header, first) = regions.granule_slots_of(word.to_word());
        if GC_CHECK && header.load().raw() & HEADER_CODE != code {
            not_the_kind(word, kind, header.load().raw());
        }
        first
    }

    /// The value the cell `cell` holds: `TaggedValue::UNBOUND` where it is a
    /// keyword's ([`Heap::cell_keyword`]).
    #[inline(always)]
    #[track_caller]
    pub(crate) fn cell_value(&self, cell: TaggedValue) -> TaggedValue {
        let value = self.record_slot(cell, GLOBAL_CELL, "binding cell");
        // SAFETY: a cell's value, which only `alloc_global_cell`, `store_cell`
        // and `bind_cell` write, each with a value of this heap.
        unsafe { TaggedValue::from_word(value.load()) }
    }

    /// The keyword the cell `cell` is bound to, `TaggedValue::UNBOUND` for
    /// none. Out of line: it is asked where a name has no value.
    #[cold]
    #[inline(never)]
    #[track_caller]
    pub(crate) fn cell_keyword(&self, cell: TaggedValue) -> TaggedValue {
        let keyword = self.record_word(cell, GLOBAL_CELL, "binding cell", KEYWORD);
        // SAFETY: a cell's keyword, a value of this heap or `#f`, which only
        // `alloc_global_cell` and `bind_cell` write.
        match unsafe { TaggedValue::from_word(keyword.load()) } {
            NO_KEYWORD => TaggedValue::UNBOUND,
            keyword => keyword,
        }
    }

    /// The cell the record `record` names.
    #[inline(always)]
    #[track_caller]
    pub(crate) fn record_cell(&self, record: TaggedValue) -> TaggedValue {
        let cell = self.record_slot(record, BINDING_RECORD, "binding record");
        // SAFETY: a record's cell, which only `alloc_binding_record` and
        // `set_record_cell` write, each with a cell of this heap.
        unsafe { TaggedValue::from_word(cell.load()) }
    }

    /// The word at byte `at` of the cell or record `word`, past the first
    /// two, whose kind is checked as [`Heap::record_slot`] checks it.
    #[inline]
    #[track_caller]
    fn record_word(
        &self,
        word: TaggedValue,
        code: u64,
        kind: &'static str,
        at: usize,
    ) -> &HeapSlot {
        self.record_slot(word, code, kind);
        let start = Address::of_word(word.to_word()).get();
        self.regions().word_slot(Address::new(start + at))
    }

    /// The owner word of the cell `cell`: a fixnum.
    #[inline]
    #[track_caller]
    pub(crate) fn cell_owner(&self, cell: TaggedValue) -> TaggedValue {
        let owner = self.record_word(cell, GLOBAL_CELL, "binding cell", OWNER);
        // SAFETY: a cell's owner, a fixnum, which only `alloc_global_cell` writes.
        unsafe { TaggedValue::from_word(owner.load()) }
    }

    /// The record the read-through record `record` reads through, or `None`
    /// for a record of its own.
    #[inline]
    #[track_caller]
    pub(crate) fn record_parent(&self, record: TaggedValue) -> Option<TaggedValue> {
        let parent = self.record_word(record, BINDING_RECORD, "binding record", PARENT);
        // SAFETY: a record's parent, a record of this heap or fixnum 0,
        // which only `alloc_binding_record` and `adopt_record` write.
        let parent = unsafe { TaggedValue::from_word(parent.load()) };
        parent.is_headered().then_some(parent)
    }

    /// The flags of the record `record`: a fixnum.
    #[inline]
    #[track_caller]
    pub(crate) fn record_flags(&self, record: TaggedValue) -> TaggedValue {
        let flags = self.record_word(record, BINDING_RECORD, "binding record", FLAGS);
        // SAFETY: a record's flags, a fixnum, which only `alloc_binding_record` and
        // `adopt_record` write.
        unsafe { TaggedValue::from_word(flags.load()) }
    }

    /// Write the flags of a record: a fixnum, which no barrier has to see and
    /// the census does not count, since the compiler writes it and no program
    /// (`Record::rely`).
    #[inline]
    #[track_caller]
    pub(crate) fn set_record_flags(&self, record: TaggedValue, flags: TaggedValue) {
        debug_assert!(flags.is_fixnum());
        self.record_word(record, BINDING_RECORD, "binding record", FLAGS)
            .store(flags.to_word());
    }

    /// Bind the cell `cell` to `value`, a variable's value or a keyword, over
    /// either: a definition's store, where [`Heap::store_cell`] is an
    /// assignment's. Logged at `site` with the cell as holder.
    #[track_caller]
    pub(crate) fn bind_cell(&self, cell: TaggedValue, value: TaggedValue, site: Site) {
        let (value, keyword) = self.cell_words(value);
        self.store_cell(cell, value, site);
        let word = self.record_word(cell, GLOBAL_CELL, "binding cell", KEYWORD);
        if word.load() != keyword.to_word() {
            crate::census::store(site, Some(cell), keyword);
            self.store_word(word, keyword);
        }
    }

    /// Store `value` into a binding cell (#834, `binding_record.rs`), the value
    /// of a variable that stays one: the funnel's checks, then the census at
    /// `site` with the cell as holder.
    /// Every store into a cell names its site: a cell is allocated old and
    /// the value may be young, an old-to-young edge stage 7's barrier must
    /// see.
    #[inline(always)]
    #[track_caller]
    pub(crate) fn store_cell(&self, cell: TaggedValue, value: TaggedValue, site: Site) {
        check_storable(value, "binding cell");
        crate::census::store(site, Some(cell), value);
        self.store_word(self.record_slot(cell, GLOBAL_CELL, "binding cell"), value);
    }

    /// Re-point a binding record at `cell` (#834, `binding_record.rs`),
    /// logged at `EnvRecordRepoint` with the record as holder.
    #[inline]
    #[track_caller]
    pub(crate) fn set_record_cell(&self, record: TaggedValue, cell: TaggedValue) {
        if GC_CHECK {
            self.record_slot(cell, GLOBAL_CELL, "binding cell");
        }
        crate::census::store(Site::EnvRecordRepoint, Some(record), cell);
        self.store_word(
            self.record_slot(record, BINDING_RECORD, "binding record"),
            cell,
        );
    }

    /// A read-through record (#835), or a placeholder (#836), becomes a
    /// record of its own over `cell` (`Record::adopt`): its cell, logged at
    /// `EnvRecordRepoint` as any re-point is, then no parent and flags 0,
    /// logged at the same site as an immediate store.
    #[inline]
    #[track_caller]
    pub(crate) fn adopt_record(&self, record: TaggedValue, cell: TaggedValue) {
        self.set_record_cell(record, cell);
        let none = TaggedValue::fixnum(0);
        crate::census::store(Site::EnvRecordRepoint, Some(record), none);
        for at in [PARENT, FLAGS] {
            self.record_word(record, BINDING_RECORD, "binding record", at)
                .store(none.to_word());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::HeapObjectType;
    use crate::heap::compiled_macro;
    use crate::heap::sentinels::Sentinels;
    use crate::heap::trace_sentinels::collect_from;

    fn n(i: i64) -> TaggedValue {
        TaggedValue::fixnum(i)
    }

    /// Each word of a cell and of a record, as made and as written: a store
    /// writes the one word it names.
    #[test]
    fn a_cell_and_a_record_hold_their_words() {
        let heap = Heap::new();
        let before = heap.bytes_allocated();
        let cell = heap.alloc_global_cell(n(10), n(5 << 4));
        let parent = heap.alloc_binding_record(cell, None, n(0));
        let record = heap.alloc_binding_record(cell, Some(parent), n(3));
        let charged = heap.bytes_allocated() - before;
        assert_eq!(charged, 3 * RECORD_BYTES as u64);
        for word in [cell, parent, record] {
            assert!(word.is_object() && !word.is_pair() && !word.is_record_word());
            assert!(!heap.is_procedure(word) && !heap.is_symbol(word));
        }
        assert_eq!(heap.get_object_type(cell), HeapObjectType::GlobalCell);
        assert_eq!(heap.get_object_type(record), HeapObjectType::BindingRecord);

        assert_eq!(
            (heap.cell_value(cell), heap.cell_owner(cell)),
            (n(10), n(80))
        );
        assert_eq!(heap.record_parent(parent), None);
        assert_eq!(heap.record_parent(record), Some(parent));
        assert_eq!(heap.record_flags(record), n(3));

        heap.store_cell(cell, TaggedValue::NULL, Site::EnvSetSlot);
        assert_eq!(
            (heap.cell_value(cell), heap.cell_owner(cell)),
            (TaggedValue::NULL, n(80))
        );
        let next = heap.alloc_global_cell(n(12), n(0));
        heap.set_record_cell(record, next);
        assert_eq!(heap.record_cell(record), next);
        assert_eq!(
            (heap.record_parent(record), heap.record_flags(record)),
            (Some(parent), n(3))
        );
        heap.adopt_record(record, cell);
        assert_eq!(heap.record_cell(record), cell);
        assert_eq!(
            (heap.record_parent(record), heap.record_flags(record)),
            (None, n(0))
        );
        assert_eq!(heap.record_cell(parent), cell, "untouched");
    }

    /// A read-through record that nothing but its own word names: its cell
    /// holds one value, and its parent's cell another.
    fn read_through(heap: &mut Heap, made: &mut Sentinels) -> TaggedValue {
        let own = made.pair(heap, "BindingRecord.cell: GlobalCell.value");
        let own = heap.alloc_global_cell(own, n(0));
        let inherited = made.vector(heap, "BindingRecord.parent: its cell's value");
        let inherited = heap.alloc_global_cell(inherited, n(0));
        let parent = heap.alloc_binding_record(inherited, None, n(0));
        heap.alloc_binding_record(own, Some(parent), n(0))
    }

    /// The sentinels of a record and a cell (#623, 5c.8): the value the
    /// record's cell holds and the one its parent's cell holds survive a
    /// major that marks by the layout's roles, and both cells and the
    /// parent with them. Fails with `cell`, `parent` or a cell's `value`
    /// declared a fixnum in `heap/layouts.rs`. The tests' reference marker
    /// has its sentinel in `heap/fixpoint_tests.rs`
    /// (`records_and_cells_mark_the_same`).
    #[test]
    fn a_record_keeps_its_cell_its_parent_and_their_values() {
        let mut heap = Heap::new();
        let mut made = Sentinels::new(&heap);
        let record = read_through(&mut heap, &mut made);
        collect_from(&mut heap, &[record]);
        made.assert_survived(&heap);
        let parent = heap.record_parent(record).expect("its parent");
        for word in [heap.record_cell(record), parent, heap.record_cell(parent)] {
            assert!(heap.block_word_is_live(word), "{word:?}");
        }
        // What the first collection kept, one with no root frees.
        let kept = heap.record_cell(record);
        collect_from(&mut heap, &[]);
        if GC_CHECK {
            assert!(!heap.block_word_is_live(kept) && !heap.block_word_is_live(record));
        }
    }

    /// A cell is bound to a value or to a keyword, which is in a word of its own
    /// and leaves `UNBOUND` where the value was (#1624): as it is made, and as
    /// one is bound over the other.
    #[test]
    fn a_keyword_has_a_word_of_its_own() {
        const NONE: TaggedValue = TaggedValue::UNBOUND;
        let heap = Heap::new();
        let words = |cell| (heap.cell_value(cell), heap.cell_keyword(cell));
        let keyword = heap.alloc_macro(compiled_macro(None), vec![]);
        let form = heap.core_syntax(crate::ALL_CORE_FORMS[0]);
        let cell = heap.alloc_global_cell(keyword, n(80));
        assert_eq!(words(cell), (NONE, keyword));
        assert_eq!(words(heap.alloc_global_cell(n(1), n(0))), (n(1), NONE));
        for (bound, expected) in [
            (form, (NONE, form)),
            (n(2), (n(2), NONE)),
            (n(3), (n(3), NONE)),
            (keyword, (NONE, keyword)),
            (keyword, (NONE, keyword)),
            (TaggedValue::FALSE, (TaggedValue::FALSE, NONE)),
            (NONE, (NONE, NONE)),
        ] {
            heap.bind_cell(cell, bound, Site::EnvDefine);
            assert_eq!(words(cell), expected);
            assert_eq!(heap.cell_owner(cell), n(80));
        }
        let says = |bound| heap.syntax_as_a_value("k", bound);
        let message = |kind| Some(format!("invalid use of syntax as a value: `k` is {kind}"));
        assert_eq!(says(keyword), message("a macro"));
        assert_eq!(says(form), message("a syntactic keyword"));
        for value in [n(1), TaggedValue::NULL, cell, heap.alloc_pair(form, form)] {
            assert!(!heap.is_keyword(value), "{value:?}");
            assert_eq!(says(value), None);
        }
    }

    /// The sentinel of a cell's keyword (#1624): a macro that only a cell names
    /// survives, with what it holds. Fails with `keyword` declared a fixnum in
    /// `heap/layouts.rs`.
    #[test]
    fn a_cell_keeps_its_keyword() {
        let mut heap = Heap::new();
        let mut made = Sentinels::new(&heap);
        let literal = made.pair(&mut heap, "GlobalCell.keyword: its macro's literal");
        let keyword = heap.alloc_macro(compiled_macro(None), vec![literal]);
        let cell = heap.alloc_global_cell(n(0), n(0));
        heap.bind_cell(cell, keyword, Site::EnvDefine);
        collect_from(&mut heap, &[cell]);
        made.assert_survived(&heap);
        assert!(heap.is_macro(heap.cell_keyword(cell)));
        heap.bind_cell(cell, n(1), Site::EnvDefine);
        collect_from(&mut heap, &[cell]);
        if GC_CHECK {
            assert!(!heap.block_word_is_live(keyword), "nothing names it now");
        }
    }

    /// A check build refuses a word of another kind: a cell read as a
    /// record, whose value would be taken for a cell.
    #[test]
    #[cfg_attr(
        not(any(debug_assertions, feature = "gc-check")),
        ignore = "needs a check build"
    )]
    #[should_panic(expected = "is no binding record")]
    fn a_cell_read_as_a_record_is_refused_in_a_check_build() {
        let heap = Heap::new();
        let cell = heap.alloc_global_cell(n(1), n(0));
        heap.record_cell(cell);
    }
}
