//! `TestModel`, the object model the collector's own tests run on (GC
//! stage 5a.4, #1053): a kind for each shape the collector must handle,
//! declared with [`declare_layouts!`](crate::declare_layouts), on §5's tags.
//!
//! The block allocator, the sweep and the tracer (5a.5 to 5a.7) are built
//! and tested on it before any production kind moves into blocks, which
//! pairs first do at stage 5b (#1054). It is compiled for this crate's
//! unit tests, through `cfg(test)`, and for a build that names the
//! `test-model` feature, which no shipped build does: the feature is
//! additive (`PRD/GC_PRD.md` §14, decision 24), and a crate that tests on
//! the model enables it in its `[dev-dependencies]`. This crate's
//! integration tests are built without `cfg(test)`, so the first of them to
//! use the model (5a.8's conformance suite) needs the feature too.
//!
//! The vector's type code is §6's (`T_VECTOR`, 1). The others are the
//! model's own, since production codes come with the headered kinds' moves
//! at stages 5c and 5d (#1055, #1056). Where a kind mirrors a row of §6's layout table, it has that
//! row's words, so its size is the row's:
//!
//! | kind | tag | words | bytes |
//! |---|---|---|---|
//! | [`Pair`] | `0100` | car, cdr | 16 |
//! | [`Vector`] | `0110` | header(len), elements | 8 + 8n |
//! | [`Str`] | `1100` | header(len), UTF-32 units | 8 + 4n, pf |
//! | [`Bytes`] | `1110` | header(len), bytes | 8 + n, pf |
//! | [`Flonum`] | `1111` | header, `f64` | 16, pf |
//! | [`Cell`] | `1111` | header, value | 16 |
//! | [`Ephemeron`] | `1111` | header, key, datum, link | 32 |
//! | [`HostHandle`] | `1111` | header, host id | 16 |
//! | [`CodeDesc`] | `1111` | header(nconst), entry, resume, body, meta, unit, constants | 48 + 8n, never barriered |
//! | [`Cont`] | `1111` | header(words), words | 8 + 8n |
//! | [`Proc`] | `0101` | descriptor reference, free variables | 8 + 8n |
//! | [`Name`] | `1111` | header, spelling | 16, pf, a held key |
//!
//! Each size rounds up to 16. The host handle leaves out §6's optional
//! literal vector, and the continuation (§6's design A) holds its meta,
//! dynamic-state references and frame words as one tail of words, which the
//! collector traces word by word (§13), since Invariant W makes each a
//! value or a fixnum. The procedure is §6's VM closure: headerless, its
//! free variables counted by its descriptor, bits 0 to 16 of the fixnum in
//! [`CodeDesc`]'s `meta` (raw bits 3 to 19), which the collector reads to
//! size it (a `length:` clause; 5c.4, #1055). The name is an interned
//! symbol cut to a number for its spelling: an ephemeron holds one as a key
//! ([`holds_key`]), as core's hold an interned symbol (5c.12, #1055).
//!
//! [`init_headered`], [`init_pair`] and [`init_proc`] write every word of an
//! object where the spaces allocated it (5a.5, §8): a headered kind's
//! header, then fixnum 0; a pair's car and cdr; a procedure's descriptor
//! reference, then fixnum 0. They are the model's own; production
//! constructors come with the kinds' moves.

use crate::layout::{GRANULE, KindId};
use crate::word::Word;
use std::ptr::NonNull;

pub use crate::weak::test_table::TestHosts;

crate::declare_layouts! {
    pub model TestModel;
    pub table TABLE;
    hosts: TestHosts;
    // The transitional map's `111` at a 16-aligned object, read as `1111`
    // by its header (5c.3, #1055), which core's descriptors are named by
    // until 5f (#1058): the model takes it too, so the collector's own
    // tests reach a headered kind through such a word. No kind is on
    // `0111`, §5's final record tag.
    header_alias_tags: 0b0111 => 0b1111;
    // A name, which a program can make again from its spelling (§9.5).
    held_keys: crate::test_model::holds_key;
    kind Pair = 0 {
        tag: 0b0100,
        fields { car: value, cdr: value }
    }
    kind Vector = 1 {
        tag: 0b0110,
        header: 1,
        fields {},
        tail: values
    }
    kind Str = 2 {
        tag: 0b1100,
        header: 40,
        fields {},
        tail: units(u32)
    }
    kind Bytes = 3 {
        tag: 0b1110,
        header: 41,
        fields {},
        tail: units(u8)
    }
    kind Flonum = 4 {
        tag: 0b1111,
        header: 42,
        fields { bits: raw(f64) }
    }
    kind Cell = 5 {
        tag: 0b1111,
        header: 43,
        fields { value: value }
    }
    kind Ephemeron = 6 {
        tag: 0b1111,
        header: 44,
        fields { key: key, datum: datum, link: link }
    }
    kind HostHandle = 7 {
        tag: 0b1111,
        header: 45,
        fields { id: host }
    }
    kind CodeDesc = 8 {
        tag: 0b1111,
        header: 46,
        never_barrier: true,
        fields {
            entry: raw(*const ()),
            resume: raw(*const ()),
            body: raw(*const ()),
            meta: fixnum,
            unit: fixnum,
        },
        tail: values
    }
    kind Cont = 9 {
        tag: 0b1111,
        header: 47,
        fields {},
        tail: values
    }
    kind Proc = 10 {
        tag: 0b0101,
        fields { code: value },
        tail: values,
        length: bits 3..19 of CodeDesc.meta
    }
    kind Name = 11 {
        tag: 0b1111,
        header: 48,
        fields { spelling: raw(u64) }
    }
}

/// Whether an ephemeron holds the key with `header`: a [`Name`]
/// ([`ObjectModel::holds_key`](crate::ObjectModel::holds_key)).
#[inline]
pub(crate) fn holds_key(header: Word) -> bool {
    Some(header) == Name::LAYOUT.header_word(0)
}

// SAFETY: no field declared fixnum, host or link holds a reference, no kind
// is written after its initialization unless it has a barrier, no tag names
// a foreign object but those `foreign_tags:` names, and the word a
// `length:` clause reads, a descriptor's `meta`, is written only as its
// descriptor is made, as a procedure's word 0 is: the tests write either
// only before the object is first reached.
unsafe impl crate::LayoutPromise for TestModel {}

/// Write the words of a new object of headered kind `kind` of [`TABLE`],
/// with a tail of `len` units (0 for a kind with no tail), at `at`: its
/// header, with `len` in the length bits, then fixnum 0 in every other word
/// of its [`size_for`](crate::layout::KindLayout::size_for) bytes.
///
/// # Panics
///
/// If `kind` has no header, or `len` is no length of it.
///
/// # Safety
///
/// `at` is 16-aligned and the first of `size_for(len)` bytes a
/// [`Spaces`](crate::space::Spaces) allocated, as its allocation answered
/// them, so with the reservation's provenance; until this returns nothing
/// else reads or writes them, and no other thread reaches them
/// (`HeapSlot::at`'s contract for a raw access). An allocation is 16-aligned
/// where every request was a multiple of 16, which `alloc_slow` asserts and
/// `alloc_small` only debug-asserts: the alignment is the caller's to know.
pub unsafe fn init_headered(at: NonNull<u8>, kind: KindId, len: usize) {
    debug_assert!(at.addr().get().is_multiple_of(GRANULE), "{at:?} unaligned");
    let layout = TABLE.kind(kind);
    let size = layout
        .size_for(len)
        .unwrap_or_else(|| panic!("{} has no length {len}", layout.name));
    let header = layout
        .header_word(len as u64)
        .unwrap_or_else(|| panic!("{} has no header", layout.name));
    let words = at.cast::<Word>();
    for k in 0..size / 8 {
        let word = if k == 0 { header } else { Word::from_raw(0) };
        // SAFETY: word `k` is inside the object's bytes, 8-aligned since
        // `at` is 16-aligned, written raw: the caller's contract.
        unsafe { words.add(k).write(word) };
    }
}

/// Write a new procedure of `nfree` free variables at `at`: its descriptor
/// reference `code`, then fixnum 0 in every other word of its
/// [`size_for`](crate::layout::KindLayout::size_for) bytes. The descriptor's
/// `meta` is the caller's to have made count `nfree`.
///
/// # Panics
///
/// If `nfree` is no length of a procedure.
///
/// # Safety
///
/// As [`init_headered`]'s, of `Proc::LAYOUT.size_for(nfree)` bytes.
pub unsafe fn init_proc(at: NonNull<u8>, code: Word, nfree: usize) {
    debug_assert!(at.addr().get().is_multiple_of(GRANULE), "{at:?} unaligned");
    let size = Proc::LAYOUT
        .size_for(nfree)
        .unwrap_or_else(|| panic!("a procedure has no length {nfree}"));
    let words = at.cast::<Word>();
    for k in 0..size / 8 {
        let word = if k == 0 { code } else { Word::from_raw(0) };
        // SAFETY: word `k` is inside the object's bytes, 8-aligned since
        // `at` is 16-aligned, written raw: the caller's contract.
        unsafe { words.add(k).write(word) };
    }
}

/// The word of fixnum `n` in a descriptor's `meta`: a procedure of the
/// descriptor has `n` free variables, bits 0 to 16 of the fixnum.
pub const fn proc_meta(nfree: u16) -> Word {
    Word::from_raw((nfree as u64) << 3)
}

/// Write a new pair's car and cdr at `at`.
///
/// # Safety
///
/// As [`init_headered`]'s, of 16 bytes.
pub unsafe fn init_pair(at: NonNull<u8>, car: Word, cdr: Word) {
    debug_assert!(at.addr().get().is_multiple_of(GRANULE), "{at:?} unaligned");
    let words = at.cast::<Word>();
    // SAFETY: both words are inside the pair's 16 bytes, 8-aligned since
    // `at` is 16-aligned, written raw: the caller's contract.
    unsafe {
        words.write(car);
        words.add(1).write(cdr);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ObjectModel;
    use crate::layout::{FieldRole, HeaderRule, KindLayout, Tag, TagDispatch, TailRole};

    fn kinds() -> &'static [KindLayout] {
        <TestModel as ObjectModel>::LAYOUT.kinds()
    }

    #[test]
    fn each_kind_has_the_size_of_its_section_6_row() {
        // Tailless kinds, and tailed ones at a few lengths, against §6's
        // byte column rounded up to 16.
        assert_eq!(Pair::LAYOUT.size_for(0), Some(16));
        assert_eq!(Flonum::LAYOUT.size_for(0), Some(16));
        assert_eq!(Cell::LAYOUT.size_for(0), Some(16));
        assert_eq!(HostHandle::LAYOUT.size_for(0), Some(16));
        assert_eq!(Ephemeron::LAYOUT.size_for(0), Some(32));
        let round = |bytes: usize| (bytes + 15) & !15;
        for n in [0, 1, 2, 3, 7, 256] {
            assert_eq!(Vector::LAYOUT.size_for(n), Some(round(8 + 8 * n)), "{n}");
            assert_eq!(Str::LAYOUT.size_for(n), Some(round(8 + 4 * n)), "{n}");
            assert_eq!(Bytes::LAYOUT.size_for(n), Some(round(8 + n)), "{n}");
            assert_eq!(CodeDesc::LAYOUT.size_for(n), Some(round(48 + 8 * n)), "{n}");
            assert_eq!(Cont::LAYOUT.size_for(n), Some(round(8 + 8 * n)), "{n}");
            assert_eq!(Proc::LAYOUT.size_for(n), Some(round(8 + 8 * n)), "{n}");
        }
    }

    #[test]
    fn the_vector_s_type_code_is_section_6_s() {
        assert_eq!(Vector::LAYOUT.header, HeaderRule::Typed { code: 1 });
    }

    #[test]
    fn fields_load_where_section_5_says() {
        // A pair's car and cdr; a cell's value, word 1 of a `1111` object.
        let at = |kind: &KindLayout, i: usize| kind.fields[i].displacement(kind.tag);
        assert_eq!((at(&Pair::LAYOUT, 0), at(&Pair::LAYOUT, 1)), (-4, 4));
        assert_eq!(at(&Cell::LAYOUT, 1), -15 + 8);
        // A code descriptor's words, `w0` to `w5`, at `w − 15 + 8k`, and its
        // constants from `w6`.
        let names: Vec<&str> = CodeDesc::LAYOUT.fields.iter().map(|f| f.name).collect();
        assert_eq!(names, ["header", "entry", "resume", "body", "meta", "unit"]);
        for (k, field) in CodeDesc::LAYOUT.fields.iter().enumerate() {
            assert_eq!(field.displacement(CodeDesc::LAYOUT.tag), 8 * k as i32 - 15);
        }
        assert_eq!(CodeDesc::LAYOUT.tail.unwrap().offset, 48);
        // The first unit of a vector, a string and a bytevector.
        let tail = |kind: &KindLayout| kind.tail.unwrap().offset as i32 - kind.tag.bits() as i32;
        assert_eq!(tail(&Vector::LAYOUT), 2);
        assert_eq!(tail(&Str::LAYOUT), -4);
        assert_eq!(tail(&Bytes::LAYOUT), -6);
    }

    #[test]
    fn each_kind_is_found_from_its_reference_and_header() {
        let table = <TestModel as ObjectModel>::LAYOUT;
        assert_eq!(kinds().len(), 12);
        for kind in kinds() {
            let code = match kind.header {
                HeaderRule::Headerless => None,
                HeaderRule::Typed { code } => Some(code),
            };
            assert_eq!(
                table.kind_of(kind.tag, code),
                Some(kind.id),
                "{}",
                kind.name
            );
            assert_eq!(table.kind(kind.id), kind);
        }
        // Every heap tag but the symbol's is in use: the procedure's since
        // 5c.4, and the record's, until 5d, read as `1111` by the header
        // alias until 5f (5c.3). Asked of the tag alone: `kind_of` with a
        // code answers `None` for a kind on another tag too.
        assert_eq!(table.dispatch(Tag::new(0b1101)), TagDispatch::Unused);
        assert_eq!(table.dispatch(Tag::new(0b0111)), TagDispatch::ByHeaderType);
        assert_eq!(
            table.dispatch(Tag::new(0b0101)),
            TagDispatch::Kind(Proc::KIND)
        );
    }

    #[test]
    fn pointer_freedom_and_the_barrier_are_read_from_the_roles() {
        let free: Vec<&str> = kinds()
            .iter()
            .filter(|kind| kind.is_pointer_free())
            .map(|kind| kind.name)
            .collect();
        assert_eq!(free, ["Str", "Bytes", "Flonum", "Name"]);
        let never_barriered: Vec<&str> = kinds()
            .iter()
            .filter(|kind| kind.never_barrier)
            .map(|kind| kind.name)
            .collect();
        assert_eq!(never_barriered, ["CodeDesc"]);
        // The kinds each slot visitor entry of §14 meets.
        let roles = |kind: &KindLayout| -> Vec<FieldRole> {
            kind.fields.iter().map(|field| field.role).collect()
        };
        assert_eq!(
            roles(&Ephemeron::LAYOUT),
            [
                FieldRole::Header,
                FieldRole::EphemeronKey,
                FieldRole::EphemeronDatum,
                FieldRole::Link
            ]
        );
        assert_eq!(
            roles(&HostHandle::LAYOUT),
            [FieldRole::Header, FieldRole::Host]
        );
        assert_eq!(
            roles(&CodeDesc::LAYOUT),
            [
                FieldRole::Header,
                FieldRole::Raw,
                FieldRole::Raw,
                FieldRole::Raw,
                FieldRole::Fixnum,
                FieldRole::Fixnum
            ]
        );
        assert_eq!(Cont::LAYOUT.tail.unwrap().role, TailRole::Values);
    }

    /// The procedure (5c.4, #1055): its descriptor reference at `w − 5` and
    /// free variable `i` at `w + 3 + 8i` (§5), as many as its descriptor's
    /// `meta` counts.
    #[test]
    fn a_procedure_is_as_long_as_its_descriptor_says() {
        use crate::layout::{ReferentLength, TailLength};
        let layout = &Proc::LAYOUT;
        assert_eq!(layout.header, HeaderRule::Headerless);
        assert_eq!(layout.fields[0].displacement(layout.tag), -5);
        let tail = layout.tail.unwrap();
        assert_eq!(tail.offset as i32 - layout.tag.bits() as i32, 3);
        let TailLength::Referent(rule) = tail.length else {
            panic!("{tail:?}");
        };
        assert_eq!(
            rule,
            ReferentLength {
                of: CodeDesc::KIND,
                offset: std::mem::offset_of!(CodeDesc, meta) as u16,
                shift: 3,
                width: 16,
            }
        );
        for n in [0, 1, 2, 255, u16::MAX] {
            assert_eq!(rule.length_in(proc_meta(n)), u64::from(n));
        }
    }
}
