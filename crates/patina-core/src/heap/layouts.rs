//! `CoreModel`, the production object model (GC stage 5a.4, #1053),
//! declared with `patina_gc::declare_layouts!` (`PRD/GC_PRD.md` §6, "One
//! layout specification").
//!
//! It has thirty-eight kinds: the pair (§6's first row: no header, car and cdr),
//! which every pair of the heap is since 5b.5 (#1054); the code descriptor
//! (`T_CODE`), which every descriptor is since 5c.3 (#1055,
//! `heap/block_code.rs`); and the VM closure (§6's procedure row: no header,
//! its descriptor, then its free variables, as many as the descriptor
//! counts), which every closure is since 5c.4 (`heap/block_closures.rs`);
//! and the primitive procedure and the parameter object, headered on `1111`,
//! and the tree-walker's closure and continuation and the environment
//! specifier, each an id in the host payload table, since 5c.5
//! (`heap/block_objects.rs`); and the symbol, headered on `1101` with its
//! name in place, that of a name too long for the space, and one the intern
//! table does not hold, since 5c.6 (`heap/symbols.rs`); a binding's cell
//! and record, since 5c.8 (`heap/block_records.rs`); and a captured
//! variable's cell, a promise and its box, a prompt tag, the parser's label
//! placeholder and a syntactic keyword's marker, since 5c.10
//! (`heap/block_boxes.rs`), and flonums and complex numbers with them
//! (`heap/block_numbers.rs`); and the vector, headered on §5's vector tag
//! `0110`, since 5d.2 (#1056, `heap/block_vectors.rs`); and the string and
//! the bytevector, headered on `1100` and `1110` with their units in place,
//! since 5d.3 (`heap/block_strings.rs`, `heap/block_bytevectors.rs`); and
//! the bignum, a kind for each sign, and the ratnum, since 5d.4
//! (`heap/block_bignums.rs`); and the record, with no header, and the
//! `values` object, since 5d.5 (`heap/block_record_instances.rs`,
//! `heap/block_values.rs`); and the VM's two continuations, since 5d.6
//! (`heap/block_continuations.rs`), the last to leave the object arena,
//! which 5e.1 deleted (#1057); and the syntax object, since #1640
//! (`heap/block_syntax.rs`): every heap object is of a kind this table
//! names. The collector's blocks hold them, and its marker reads the table
//! to trace them.
//! What the workspace reads beside the table is its walk state and its heap
//! (5a.3, #1053): a visitor of the contract is generic over the model
//! (`patina_gc::SlotVisitor<CoreModel>`), the marker drains its walk
//! state, [`TreeWalks`](crate::heap::TreeWalks), through
//! `CoreModel::drain_walks`, and the VM's walk of its frames reads the
//! [`Heap`](crate::heap::Heap) a visitor lends, for its register maps (Q1
//! (d) on #1053).
//!
//! Each kind's tag is §5's final one since 5f.3 (#1058), the low four bits of
//! a word that names it: the values are `TaggedValue`'s `TAG_*` constants,
//! which the allocators make words with, and a `const` below the table holds
//! each to the kind it declares. Until then a word kept the three-bit tag it
//! had before stage 5, which the table read through a map.
//!
//! The declaration's structure is checked where it compiles: the table is a
//! free `const`, which Rust always evaluates, so a kind that breaks a rule
//! of `LayoutTable::new`'s, or a field whose type needs `Drop`, fails the
//! build of this crate. What the checks cannot test, the roles, the barrier
//! exemptions and the foreign tags, is promised beside it, in an `unsafe
//! impl patina_gc::LayoutPromise` with its reasons (T2-C (a′) on #1053,
//! `docs/GC_DESIGN.md` §7).

patina_gc::declare_layouts! {
    pub model CoreModel;
    pub table CORE_LAYOUT;
    walks: crate::heap::TreeWalks;
    heap: crate::heap::Heap;
    // Core's payload table, which a major of `MarkRegion` prunes at step 6
    // (5a.12c, `heap/major.rs`).
    hosts: crate::heap::major::CorePayloads;
    // An interned symbol, which an ephemeron holds (ruling 8 on #782).
    held_keys: crate::heap::block_ephemerons::holds_key;
    // An identifier's scope set and location, a macro's template scopes' set,
    // and a syntax object's two sets and location, entries of core's tables.
    note_entries: crate::heap::block_identifiers::note_entries;
    kind Pair = 0 {
        tag: 0b0100,
        fields { car: value, cdr: value }
    }
    // A VM code descriptor, `T_CODE` (§6; 5c.3, #1055), in the non-moving
    // space, written only by its initializing stores
    // (`heap/block_code.rs`). The header's length is the constants held
    // inline in the tail; a descriptor over the space's 8 KiB holds none
    // there, and `constants` points at them in its code store entry.
    kind Code = 1 {
        tag: 0b1111,
        header: 46,
        never_barrier: true,
        fields {
            body: raw(*const ()),
            links: raw(*const ()),
            constants: raw(*const ()),
            meta: fixnum,
            unit: raw(u64),
            store: host,
        },
        tail: values
    }
    // A VM closure (§6; 5c.4, #1055), in the small-object space: no header,
    // its descriptor, then as many free variables as the descriptor's
    // `meta` counts (`heap/block_closures.rs`, `heap/block_code.rs`'s
    // `ClosureCounts`).
    kind Closure = 2 {
        tag: 0b0101,
        fields { code: value },
        tail: values,
        length: bits 23..39 of Code.meta
    }
    // A primitive procedure (§6; 5c.5, #1055), immortal: the fixnum of its
    // index in the heap's table of primitives. Pointer-free, and written
    // only by its initializing stores (`heap/block_objects.rs`).
    kind Primitive = 3 {
        tag: 0b1111,
        header: 47,
        never_barrier: true,
        fields { index: fixnum }
    }
    // A parameter object (§6's transitional layout; 5c.5), in the
    // small-object space: its header's payload says whether it has a
    // converter, whose word is fixnum 0 where it has none.
    kind Parameter = 4 {
        tag: 0b1111,
        header: 48,
        fields { value: value, converter: value }
    }
    // The tree-walker's closure and its captured continuation, and an
    // environment specifier (§6's host handles; 5c.5, #1055), in the
    // small-object space: each the id of its entry in the host payload
    // table, which holds what the kind is in Rust
    // (`heap/host_payloads.rs`). A specifier's header payload says whether
    // it is mutable. Written only by their initializing stores.
    kind TwClosure = 5 {
        tag: 0b1111,
        header: 49,
        never_barrier: true,
        fields { payload: host }
    }
    kind TwContinuation = 6 {
        tag: 0b1111,
        header: 50,
        never_barrier: true,
        fields { payload: host }
    }
    kind Specifier = 7 {
        tag: 0b1111,
        header: 51,
        never_barrier: true,
        fields { payload: host }
    }
    // A symbol (§6; 5c.6, #1055), in the non-moving space: its name's
    // fixed-seed hash, and the name in UTF-8, whose bytes the header counts.
    // Pointer-free, and written only by its initializing stores
    // (`heap/symbols.rs`).
    kind Symbol = 8 {
        tag: 0b1101,
        header: 52,
        never_barrier: true,
        fields { hash: raw(u64) },
        tail: units(u8)
    }
    // A symbol whose name is over the space's 8 KiB: the name is a host
    // payload (E8 on #1055).
    kind LongSymbol = 9 {
        tag: 0b1101,
        header: 53,
        never_barrier: true,
        fields { hash: raw(u64), name: host }
    }
    // `Symbol` for one the intern table does not hold, a relinked spelling's
    // or a prompt tag's name: a kind of its own so that a marking tells an
    // interned key, which an ephemeron holds, by the header alone. A long
    // one says so in its header's payload (`heap/symbols.rs`).
    kind LoneSymbol = 10 {
        tag: 0b1101,
        header: 54,
        never_barrier: true,
        fields { hash: raw(u64) },
        tail: units(u8)
    }
    // A binding's location, a global cell (§6; 5c.8, #1055), in the
    // non-moving space: its value, the keyword it is bound to instead, `#f`
    // where it is a variable (#1624), and its owner, the fixnum
    // `env_id << 4`, whose low bits are free. Never a program's value
    // (`heap/block_records.rs`, `binding_record.rs`).
    kind GlobalCell = 11 {
        tag: 0b1111,
        header: 55,
        fields { value: value, keyword: value, owner: fixnum }
    }
    // A namespace's hold on a location, a binding record (§6; 5c.8), there
    // too: its cell, the record a host namespace's read-through record reads
    // through, fixnum 0 in any other, and its flags. Never a value.
    kind BindingRecord = 12 {
        tag: 0b1111,
        header: 56,
        fields { cell: value, parent: value, flags: fixnum }
    }
    // A captured variable's cell (§6's box; 5c.10, #1055), in the
    // small-object space, as the next four are (`heap/block_boxes.rs`).
    kind MutableCell = 13 {
        tag: 0b1111,
        header: 57,
        fields { value: value }
    }
    // A promise and its box (§6; 5c.10): the box's word, which a
    // `delay-force` chain shares (SRFI 45), then the box's `done`, fixnum 0
    // until the promise is forced and 1 after, and its thunk or its value.
    kind Promise = 14 {
        tag: 0b1111,
        header: 58,
        fields { promise_box: value }
    }
    kind PromiseBox = 15 {
        tag: 0b1111,
        header: 59,
        fields { done: fixnum, value: value }
    }
    // A continuation prompt tag (§6; 5c.10): the number its written form
    // shows, and its name's symbol. Written only by its initializing stores.
    kind PromptTag = 16 {
        tag: 0b1111,
        header: 60,
        never_barrier: true,
        fields { id: fixnum, name: value }
    }
    // The parser's label placeholder (§6; 5c.10): its label, raw where §6
    // has a fixnum, since the lexer takes any `usize` for one. Written only
    // by its initializing stores.
    kind LabelPlaceholder = 17 {
        tag: 0b1111,
        header: 61,
        never_barrier: true,
        fields { label: raw(u64) }
    }
    // A syntactic keyword's marker (§6; 5c.10), immortal: the fixnum of its
    // form's place in `ALL_CORE_FORMS`. Pointer-free, and written only by
    // its initializing stores.
    kind CoreSyntax = 18 {
        tag: 0b1111,
        header: 62,
        never_barrier: true,
        fields { form: fixnum }
    }
    // A flonum and a complex number (§6; 5c.10): the `f64`'s bits, raw, and
    // the two parts, each a real number. Written only by their initializing
    // stores (`heap/block_numbers.rs`).
    kind Flonum = 19 {
        tag: 0b1111,
        header: 63,
        never_barrier: true,
        fields { value: raw(u64) }
    }
    kind Complex = 20 {
        tag: 0b1111,
        header: 64,
        never_barrier: true,
        fields { real: value, imag: value }
    }
    // An ephemeron (§6, §9.5; 5c.10): its key and datum, which the marker
    // resolves, and its link, the marker's own. Written by its initializing
    // stores and, broken, by the marker (`heap/block_ephemerons.rs`).
    kind Ephemeron = 21 {
        tag: 0b1111,
        header: 65,
        never_barrier: true,
        fields { key: key, datum: datum, link: link }
    }
    // An error object, §6's condition (5c.10): which kind it is, in its
    // header's payload, its message, its irritants' list, and a custom
    // kind's name. Written only by its initializing stores
    // (`heap/block_conditions.rs`).
    kind Condition = 22 {
        tag: 0b1111,
        header: 66,
        never_barrier: true,
        fields { message: value, irritants: value, extra: value }
    }
    // A record type (§6; 5c.10), allocated old in the non-moving space. Its
    // parent, uid, flags and mask are at rest until something reads them.
    // Written only by its initializing stores (`heap/block_record_types.rs`).
    kind RecordType = 23 {
        tag: 0b1111,
        header: 67,
        never_barrier: true,
        fields {
            name: value,
            parent: value,
            uid: value,
            field_names: value,
            nfields: fixnum,
            flags: fixnum,
            pointer_mask: fixnum,
        }
    }
    // An identifier (§6; 5c.10): its scope set's id and its flags in its
    // header's payload, its name's symbol, and its location's id, an entry
    // of the document tables. Only its location is written after it is made
    // (`heap/block_identifiers.rs`), never a reference.
    kind Identifier = 24 {
        tag: 0b1111,
        header: 68,
        never_barrier: true,
        fields { name: value, source: entry }
    }
    // A port (§6; 5c.10): the number of its entry in the heap's `PortTable`,
    // which no walk follows (`heap/block_ports.rs`).
    kind Port = 25 {
        tag: 0b1111,
        header: 69,
        never_barrier: true,
        fields { id: fixnum }
    }
    // A macro, §6's host handle with a literal vector (5c.10): its body's
    // host payload, its literals, a vector or `#f`, and its template scopes'
    // set, an entry of the scope-set table; its header counts the relinks
    // its body carries. Written only by its initializing stores
    // (`heap/block_macros.rs`).
    kind Macro = 26 {
        tag: 0b1111,
        header: 70,
        never_barrier: true,
        fields { payload: host, literals: value, scopes: entry }
    }
    // A vector (§6; 5d.2, #1056), in the small-object space, or in the
    // large-object space over its 8 KiB: its elements, which the header
    // counts (`heap/block_vectors.rs`).
    kind Vector = 27 {
        tag: 0b0110,
        header: 1,
        fields {},
        tail: values
    }
    // A string (§6; 5d.3, #1056), in the small-object space, or in the
    // large-object space over its 8 KiB: its characters, which the header
    // counts, each a UTF-32 unit (`heap/block_strings.rs`). Pointer-free.
    // Type code 4 is for an immutable one, as 2 is a vector's (§6).
    kind Str = 28 {
        tag: 0b1100,
        header: 3,
        fields {},
        tail: units(u32)
    }
    // A bytevector (§6; 5d.3), there too: its bytes, which the header counts
    // (`heap/block_bytevectors.rs`). Pointer-free. Type code 6 is for an
    // immutable one.
    kind Bytevector = 29 {
        tag: 0b1110,
        header: 5,
        fields {},
        tail: units(u8)
    }
    // A bignum (§6; 5d.4, #1056), there too: the 64-bit digits of its
    // magnitude, least first, which the header counts
    // (`heap/block_bignums.rs`). Its sign is its type code (§6), so it is of
    // one of these two kinds. Pointer-free, and never written again.
    kind Bignum = 30 {
        tag: 0b1111,
        header: 71,
        never_barrier: true,
        fields {},
        tail: units(u64)
    }
    kind NegativeBignum = 31 {
        tag: 0b1111,
        header: 72,
        never_barrier: true,
        fields {},
        tail: units(u64)
    }
    // A ratnum (§6; 5d.4): its numerator and denominator, each an exact
    // integer, a fixnum or a bignum.
    kind Ratnum = 32 {
        tag: 0b1111,
        header: 73,
        never_barrier: true,
        fields { num: value, den: value }
    }
    // A record (§6; 5d.5, #1056), in the small-object space, or in the
    // large-object space over its 8 KiB: no header, its type, then as many
    // fields as the type's `nfields`, a fixnum, says
    // (`heap/block_record_instances.rs`).
    kind Record = 33 {
        tag: 0b0111,
        fields { record_type: value },
        tail: values,
        length: bits 3..51 of RecordType.nfields
    }
    // Multiple values (§6; 5d.5), there too: as many as the header counts
    // (`heap/block_values.rs`), and never written again.
    kind Values = 34 {
        tag: 0b1111,
        header: 74,
        never_barrier: true,
        fields {},
        tail: values
    }
    // A VM continuation, full or delimited (§6, §13; 5d.6), there too: as
    // many words as the header counts, each a value or a fixnum
    // (`heap/block_continuations.rs`), and never written again.
    kind VmContinuation = 35 {
        tag: 0b1111,
        header: 75,
        never_barrier: true,
        fields {},
        tail: values
    }
    kind VmDelimitedContinuation = 36 {
        tag: 0b1111,
        header: 76,
        never_barrier: true,
        fields {},
        tail: values
    }
    // A syntax object (#1640), in the small-object space: its datum, its home
    // and, in its header's payload and its last word together, the ids of two
    // sets of scopes and of its location, entries of core's tables. Only the
    // location's is written after it is made (`heap/block_syntax.rs`), never a
    // reference.
    kind Syntax = 37 {
        tag: 0b1111,
        header: 77,
        never_barrier: true,
        fields { datum: value, home: value, entries: entry }
    }
}

// SAFETY: the promises a declaration makes that its checks cannot test
// (T2-C (a′) on #1053): (1) the pair's two fields are both `value`, so
// every word it declares is traced, and so are a closure's descriptor and
// free variables; the descriptor's `meta` holds a fixnum of its constants'
// number and its closures' counts, `store` its code store entry's id
// (`HostId::to_word`), which the payload table reads back
// (`CorePayloads::id_of`), and its raw fields an address or a unit, none
// a reference; its tail holds its constants, every one traced; (2) the
// descriptor is `never_barrier`: `Heap::alloc_vm_code` writes every word
// of it before its word exists, and nothing writes one after but
// `Heap::release_vm_code`, which writes the body, links and unit raw
// fields and the `store` word, and step 8, which writes the `store` word
// of a dead descriptor in every build (`Heap::forget_dead_descriptors`),
// none of them a value, and never `meta`; (3) a word
// whose bit 2 is clear is an immediate, and one whose bit 2 is set names an
// object in the blocks, so no foreign tag is needed; (4) a closure's length is in its descriptor's
// `meta`, which `Heap::alloc_vm_code` writes as it makes the descriptor
// and nothing writes after (see (2)), and a closure's word 0, its
// descriptor, is written only by its allocation's initializing stores
// (`heap/block_closures.rs`): a free variable's store writes word 1 or
// after. A primitive's one field is a fixnum, and it is `never_barrier`:
// `Heap::alloc_procedure` writes it, and nothing writes one after; a
// parameter's two fields are both `value`, its converter's word fixnum 0
// where it has none. A tree-walker closure's, a continuation's and a
// specifier's one field is its payload's id, which `CorePayloads::id_of`
// reads back, and nothing writes one after its allocation. A symbol's hash
// and its name's bytes are no reference, and a long one's `name` is its
// payload's id; `Heap::make_symbol` writes them, and nothing one after. A
// global cell's `owner` and a record's `flags` are fixnums, and their other
// fields `value`, a global cell's `keyword` `#f` and a record's `parent`
// fixnum 0 where it has none. A cell's one field, a promise's and a box's `value` are `value`, and
// a box's `done` a fixnum, whose stores `heap/block_boxes.rs` alone makes; a
// prompt tag's `id` is a fixnum and its `name` a `value`, a placeholder's
// label is no reference and a marker's `form` a fixnum, and their
// allocations write them, and nothing after. A flonum's bits are no
// reference, a complex number's parts are `value`, and `alloc_real` and
// `alloc_complex` write them, and nothing after. An ephemeron's link is
// fixnum 0, and `alloc_ephemeron` writes its three words, and nothing after
// but the marker, which writes the link and breaks it. A condition's three
// words are `value`, and `alloc_condition` writes them, and nothing after; a
// record type's count, flags and mask are fixnums, its other words `value`,
// and `alloc_record_type_over` writes them all, and nothing after. An
// identifier's name is `value`, written as it is made; its location's id is an
// `entry`, always a fixnum, which `set_identifier_source` and the document
// tables' renumbering write after, where no barrier has anything to log. A
// port's id is a fixnum; a macro's payload is a host id's word, its literals
// `value`, and its set an `entry`, a fixnum; and `alloc_port_over` and
// `alloc_macro_over` write them, and nothing after. A vector's elements are
// all `value`, as many as its header counts, which `alloc_vector_with`
// writes with them, and nothing writes the header after. A string's units are
// characters, a bytevector's bytes and a bignum's limbs, none a reference, as
// many as the header counts, which `Heap::take_units` writes, and nothing
// after; a ratnum's parts are `value`, and `ratnum_of_words` writes them, and
// nothing after. A record's type and fields are all `value`, as many fields
// as its type's `nfields` counts, which `Heap::alloc_record` checks, and
// nothing writes a record's type or a type's count after; a `values`
// object's are too, as many as its header counts, and `alloc_values_of`
// writes them, and nothing after; and so are a VM continuation's words, a
// value or a fixnum each, which `fill_continuation` and the capture it calls
// back write before any word names the object, and nothing after. A syntax
// object's datum and home are `value`, written as it is made, and its ids'
// word an `entry`, always a fixnum, which the document tables' renumbering
// alone writes after.
unsafe impl patina_gc::LayoutPromise for CoreModel {}

/// The tags core makes words with are the ones the kinds are declared on,
/// and every kind not named here is on `1111` (5f.3, #1058).
const _: () = {
    use crate::tagged_value::TaggedValue as T;
    const fn on(kind: &patina_gc::layout::KindLayout, tag: u64) -> bool {
        kind.tag.bits() as u64 == tag
    }
    assert!(on(&Pair::LAYOUT, T::TAG_PAIR) && on(&Closure::LAYOUT, T::TAG_CLOSURE));
    assert!(on(&Vector::LAYOUT, T::TAG_VECTOR) && on(&Record::LAYOUT, T::TAG_RECORD));
    assert!(on(&Str::LAYOUT, T::TAG_STRING) && on(&Bytevector::LAYOUT, T::TAG_BYTEVECTOR));
    assert!(on(&Symbol::LAYOUT, T::TAG_SYMBOL) && on(&LongSymbol::LAYOUT, T::TAG_SYMBOL));
    assert!(on(&LoneSymbol::LAYOUT, T::TAG_SYMBOL));
    let kinds = CORE_LAYOUT.kinds();
    let (mut i, mut others) = (0, 0);
    while i < kinds.len() {
        others += on(&kinds[i], T::TAG_HEADERED) as usize;
        i += 1;
    }
    assert!(others + 9 == kinds.len());
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TaggedValue;
    use patina_gc::layout::KindId;
    use patina_gc::layout::{FieldRole, HeaderRule, KindLayout};
    use patina_gc::{ObjectModel, Tag};

    #[test]
    fn the_model_is_the_kinds_of_section_6_built_so_far() {
        let table = <CoreModel as ObjectModel>::LAYOUT;
        assert_eq!(table.name(), "CoreModel");
        let kinds: &[KindLayout] = table.kinds();
        assert_eq!(kinds.len(), 38);
        let pair = &Pair::LAYOUT;
        let word = patina_gc::Word::from_raw(0b0100);
        assert_eq!(
            table.dispatch_word(word),
            patina_gc::layout::TagDispatch::Kind(Pair::KIND)
        );
        assert_eq!(pair.header, HeaderRule::Headerless);
        assert_eq!(pair.size_for(0), Some(16));
        // Mutable, so every store is a barrier's (§6 keeps initializing
        // stores alone for code descriptors).
        assert!(!pair.never_barrier);
        // The car at `w − 4` and the cdr at `w + 4` (§5), both values.
        let fields: Vec<(&str, i32, FieldRole)> = pair
            .fields
            .iter()
            .map(|field| (field.name, field.displacement(pair.tag), field.role))
            .collect();
        assert_eq!(
            fields,
            [("car", -4, FieldRole::Value), ("cdr", 4, FieldRole::Value)]
        );

        // The descriptor, `T_CODE` (5c.3, #1055): on `1111` by its header's
        // type code; written only by its initializing stores; its constants
        // the tail.
        let code = &Code::LAYOUT;
        assert_eq!(code.header, HeaderRule::Typed { code: 46 });
        assert_eq!(table.kind_of(Tag::new(0b1111), Some(46)), Some(Code::KIND));
        assert_eq!(table.kind_of(Tag::new(0b1111), Some(200)), None);
        // `0111` is the record's alone (5d.5), whatever a header says.
        assert_eq!(table.kind_of(Tag::new(0b0111), Some(46)), None);
        assert!(code.never_barrier);
        assert_eq!(code.size_for(0), Some(64));
        assert_eq!(code.size_for(1), Some(64));
        assert_eq!(code.size_for(2), Some(80));
        let roles: Vec<(&str, FieldRole)> = code
            .fields
            .iter()
            .map(|field| (field.name, field.role))
            .collect();
        assert_eq!(
            roles,
            [
                ("header", FieldRole::Header),
                ("body", FieldRole::Raw),
                ("links", FieldRole::Raw),
                ("constants", FieldRole::Raw),
                ("meta", FieldRole::Fixnum),
                ("unit", FieldRole::Raw),
                ("store", FieldRole::Host),
            ]
        );

        // The VM closure (5c.4, #1055), on `0101`: no header, its descriptor
        // at `w − 5` and free variable `i` at `w + 3 + 8i` (§5), as many as
        // the descriptor's `meta` counts.
        let closure = &Closure::LAYOUT;
        assert_eq!(closure.header, HeaderRule::Headerless);
        assert_eq!(table.kind_of(Tag::new(0b0101), None), Some(Closure::KIND));
        assert!(!closure.never_barrier);
        assert_eq!(closure.fields[0].displacement(closure.tag), -5);
        let tail = closure.tail.expect("a closure's free variables");
        assert_eq!(tail.offset as i32 - closure.tag.bits() as i32, 3);
        let patina_gc::layout::TailLength::Referent(rule) = tail.length else {
            panic!("{tail:?}");
        };
        assert_eq!(
            (rule.of, rule.offset as usize),
            (Code::KIND, std::mem::offset_of!(Code, meta))
        );
        assert_eq!(closure.size_for(0), Some(16));
        assert_eq!(closure.size_for(1), Some(16));
        assert_eq!(closure.size_for(2), Some(32));

        // The vector (5d.2, #1056), on `0110` by its header: its elements
        // `8` bytes past it, as many as it counts.
        let vector = &Vector::LAYOUT;
        let HeaderRule::Typed { code } = vector.header else {
            panic!("{:?}", vector.header);
        };
        assert_eq!(
            table.kind_of(Tag::new(0b0110), Some(code)),
            Some(Vector::KIND)
        );
        assert_eq!(table.kind_of(Tag::new(0b0110), None), None);
        assert!(!vector.never_barrier && vector.holds_values());
        assert!(vector.fields.iter().all(|f| f.role == FieldRole::Header));
        let tail = vector.tail.expect("a vector's elements");
        assert_eq!(tail.offset, 8);
        assert_eq!(tail.role, patina_gc::layout::TailRole::Values);
        assert_eq!(tail.length, patina_gc::layout::TailLength::Header);
        assert_eq!(
            [0, 1, 2, 3].map(|n| vector.size_for(n).unwrap()),
            [16, 16, 32, 32]
        );

        // The string and the bytevector (5d.3, #1056), pointer-free, on
        // `1100` and `1110`: each one's units `8` bytes past its header,
        // which counts them, a character four bytes and a byte one.
        for (layout, kind, tag, code, unit, sizes) in [
            (&Str::LAYOUT, Str::KIND, 0b1100, 3, 4, [16, 16, 32, 32]),
            (
                &Bytevector::LAYOUT,
                Bytevector::KIND,
                0b1110,
                5,
                1,
                [16, 16, 16, 16],
            ),
        ] {
            assert_eq!(layout.header, HeaderRule::Typed { code });
            assert_eq!(table.kind_of(Tag::new(tag), Some(code)), Some(kind));
            assert!(!layout.never_barrier && !layout.holds_values());
            assert!(layout.fields.iter().all(|f| f.role == FieldRole::Header));
            let tail = layout.tail.expect("its units");
            assert_eq!((tail.offset, tail.unit), (8, unit));
            assert_eq!(tail.role, patina_gc::layout::TailRole::Units);
            assert_eq!(tail.length, patina_gc::layout::TailLength::Header);
            assert_eq!([0, 2, 3, 6].map(|n| layout.size_for(n).unwrap()), sizes);
        }
        assert_eq!(Bytevector::LAYOUT.size_for(9), Some(32));
        assert_eq!(table.kind_of(Tag::new(0b1100), None), None);

        // The primitive and the parameter (5c.5, #1055), headered on `1111`
        // each by its own type code.
        let roles = |kind: &KindLayout| -> Vec<(&str, FieldRole)> {
            (kind.fields.iter().map(|field| (field.name, field.role))).collect()
        };

        // The bignum of either sign, by its type code, and the ratnum
        // (5d.4, #1056), none written after it is made: a header that
        // counts the 64-bit limbs after it, and two values.
        for (layout, kind, code) in [
            (&Bignum::LAYOUT, Bignum::KIND, 71),
            (&NegativeBignum::LAYOUT, NegativeBignum::KIND, 72),
        ] {
            assert_eq!(layout.header, HeaderRule::Typed { code });
            assert_eq!(table.kind_of(Tag::new(0b1111), Some(code)), Some(kind));
            assert!(layout.never_barrier && !layout.holds_values());
            assert_eq!(roles(layout), [("header", FieldRole::Header)]);
            let tail = layout.tail.expect("its limbs");
            assert_eq!((tail.offset, tail.unit), (8, 8));
            assert_eq!(tail.role, patina_gc::layout::TailRole::Units);
            assert_eq!(tail.length, patina_gc::layout::TailLength::Header);
            assert_eq!(
                [0, 1, 2, 3].map(|n| layout.size_for(n).unwrap()),
                [16, 16, 32, 32]
            );
        }
        let ratnum = &Ratnum::LAYOUT;
        assert_eq!(ratnum.header, HeaderRule::Typed { code: 73 });
        assert_eq!(
            table.kind_of(Tag::new(0b1111), Some(73)),
            Some(Ratnum::KIND)
        );
        assert!(ratnum.never_barrier);
        assert_eq!(
            roles(ratnum),
            [
                ("header", FieldRole::Header),
                ("num", FieldRole::Value),
                ("den", FieldRole::Value),
            ]
        );
        assert_eq!(ratnum.size_for(0), Some(32));

        // The record (5d.5, #1056), with no header, on the one tag §5 gives
        // it: its type, whose `nfields` says how many fields follow; and
        // multiple values, as many as the header counts.
        let record = &Record::LAYOUT;
        assert_eq!(record.header, HeaderRule::Headerless);
        assert_eq!(table.kind_of(Tag::new(0b0111), None), Some(Record::KIND));
        assert_eq!(roles(record), [("record_type", FieldRole::Value)]);
        assert!(!record.never_barrier);
        let tail = record.tail.expect("its fields");
        assert_eq!((tail.offset, tail.unit), (8, 8));
        assert_eq!(tail.role, patina_gc::layout::TailRole::Values);
        assert_eq!(
            tail.length,
            patina_gc::layout::TailLength::Referent(patina_gc::layout::ReferentLength {
                of: RecordType::KIND,
                offset: 40,
                shift: 3,
                width: 48,
            })
        );
        let values = &Values::LAYOUT;
        assert_eq!(values.header, HeaderRule::Typed { code: 74 });
        assert_eq!(
            table.kind_of(Tag::new(0b1111), Some(74)),
            Some(Values::KIND)
        );
        assert_eq!(roles(values), [("header", FieldRole::Header)]);
        assert!(values.never_barrier && values.holds_values());
        assert_eq!(
            values.tail.expect("its values").length,
            patina_gc::layout::TailLength::Header
        );
        // The VM's two continuations (5d.6, #1056), one layout but for the
        // code, as a `values` object's.
        let continuations = [
            (&VmContinuation::LAYOUT, VmContinuation::KIND, 75),
            (
                &VmDelimitedContinuation::LAYOUT,
                VmDelimitedContinuation::KIND,
                76,
            ),
        ];
        for (layout, kind, code) in continuations {
            assert_eq!(layout.header, HeaderRule::Typed { code });
            assert_eq!(table.kind_of(Tag::new(0b1111), Some(code)), Some(kind));
            assert_eq!(roles(layout), [("header", FieldRole::Header)]);
            assert!(layout.never_barrier && layout.holds_values());
            let tail = layout.tail.expect("its words");
            assert_eq!((tail.offset, tail.unit), (8, 8));
            assert_eq!(tail.role, patina_gc::layout::TailRole::Values);
            assert_eq!(tail.length, patina_gc::layout::TailLength::Header);
        }
        let [(full, ..), (delimited, ..)] = continuations;
        for layout in [record, values, full, delimited] {
            assert_eq!(
                [0, 1, 2, 3].map(|n| layout.size_for(n).unwrap()),
                [16, 16, 32, 32]
            );
        }
        // A pointer-free kind here is the one nothing writes again.
        for (layout, kind, bytes, pointer_free) in [
            (&Primitive::LAYOUT, Primitive::KIND, 16, true),
            (&Parameter::LAYOUT, Parameter::KIND, 32, false),
            (&TwClosure::LAYOUT, TwClosure::KIND, 16, true),
            (&TwContinuation::LAYOUT, TwContinuation::KIND, 16, true),
            (&Specifier::LAYOUT, Specifier::KIND, 16, true),
        ] {
            assert_eq!(layout.never_barrier, pointer_free);
            let HeaderRule::Typed { code } = layout.header else {
                panic!("{:?}", layout.header);
            };
            assert_eq!(table.kind_of(Tag::new(0b1111), Some(code)), Some(kind));
            assert_eq!((layout.size_for(0), layout.tail), (Some(bytes), None));
            assert_eq!(layout.holds_values(), !pointer_free);
        }
        assert_eq!(
            roles(&Primitive::LAYOUT),
            [("header", FieldRole::Header), ("index", FieldRole::Fixnum)]
        );
        assert_eq!(
            roles(&Parameter::LAYOUT),
            [
                ("header", FieldRole::Header),
                ("value", FieldRole::Value),
                ("converter", FieldRole::Value)
            ]
        );
        for layout in [
            &TwClosure::LAYOUT,
            &TwContinuation::LAYOUT,
            &Specifier::LAYOUT,
        ] {
            assert_eq!(
                roles(layout),
                [("header", FieldRole::Header), ("payload", FieldRole::Host)]
            );
        }

        // The symbol (5c.6, #1055): its hash, then its name's bytes; and
        // that of a long name, whose name is a payload.
        for (layout, kind, code) in [
            (&Symbol::LAYOUT, Symbol::KIND, 52),
            (&LongSymbol::LAYOUT, LongSymbol::KIND, 53),
            (&LoneSymbol::LAYOUT, LoneSymbol::KIND, 54),
        ] {
            assert_eq!(layout.header, HeaderRule::Typed { code });
            assert_eq!(table.kind_of(Tag::new(0b1101), Some(code)), Some(kind));
            assert!(layout.never_barrier && !layout.holds_values());
        }
        for layout in [&Symbol::LAYOUT, &LoneSymbol::LAYOUT] {
            assert_eq!(
                roles(layout),
                [("header", FieldRole::Header), ("hash", FieldRole::Raw)]
            );
            let sizes = [0, 1, 16, 17].map(|len| layout.size_for(len));
            assert_eq!(sizes, [16, 32, 32, 48].map(Some));
        }
        assert_eq!(
            roles(&LongSymbol::LAYOUT),
            [
                ("header", FieldRole::Header),
                ("hash", FieldRole::Raw),
                ("name", FieldRole::Host)
            ]
        );
        assert_eq!(LongSymbol::LAYOUT.size_for(0), Some(32));

        // A binding's cell and record (5c.8, #1055), 32 B each, their
        // stores a barrier's.
        for (layout, kind, code) in [
            (&GlobalCell::LAYOUT, GlobalCell::KIND, 55),
            (&BindingRecord::LAYOUT, BindingRecord::KIND, 56),
        ] {
            assert_eq!(layout.header, HeaderRule::Typed { code });
            assert_eq!(table.kind_of(Tag::new(0b1111), Some(code)), Some(kind));
            assert!(!layout.never_barrier && layout.holds_values());
            assert_eq!((layout.size_for(0), layout.tail), (Some(32), None));
        }
        assert_eq!(
            roles(&GlobalCell::LAYOUT),
            [
                ("header", FieldRole::Header),
                ("value", FieldRole::Value),
                ("keyword", FieldRole::Value),
                ("owner", FieldRole::Fixnum)
            ]
        );
        assert_eq!(
            roles(&BindingRecord::LAYOUT),
            [
                ("header", FieldRole::Header),
                ("cell", FieldRole::Value),
                ("parent", FieldRole::Value),
                ("flags", FieldRole::Fixnum)
            ]
        );

        // The kinds of 5c.10 (#1055) that own no Rust value: each one's
        // type code, bytes, fields after the header, and whether only its
        // initializing stores write it.
        type Row = (
            &'static KindLayout,
            KindId,
            u8,
            usize,
            &'static [(&'static str, FieldRole)],
            bool,
        );
        let rows: [Row; 15] = [
            (
                &MutableCell::LAYOUT,
                MutableCell::KIND,
                57,
                16,
                &[("value", FieldRole::Value)],
                false,
            ),
            (
                &Promise::LAYOUT,
                Promise::KIND,
                58,
                16,
                &[("promise_box", FieldRole::Value)],
                false,
            ),
            (
                &PromiseBox::LAYOUT,
                PromiseBox::KIND,
                59,
                32,
                &[("done", FieldRole::Fixnum), ("value", FieldRole::Value)],
                false,
            ),
            (
                &PromptTag::LAYOUT,
                PromptTag::KIND,
                60,
                32,
                &[("id", FieldRole::Fixnum), ("name", FieldRole::Value)],
                true,
            ),
            (
                &LabelPlaceholder::LAYOUT,
                LabelPlaceholder::KIND,
                61,
                16,
                &[("label", FieldRole::Raw)],
                true,
            ),
            (
                &CoreSyntax::LAYOUT,
                CoreSyntax::KIND,
                62,
                16,
                &[("form", FieldRole::Fixnum)],
                true,
            ),
            (
                &Flonum::LAYOUT,
                Flonum::KIND,
                63,
                16,
                &[("value", FieldRole::Raw)],
                true,
            ),
            (
                &Complex::LAYOUT,
                Complex::KIND,
                64,
                32,
                &[("real", FieldRole::Value), ("imag", FieldRole::Value)],
                true,
            ),
            (
                &Ephemeron::LAYOUT,
                Ephemeron::KIND,
                65,
                32,
                &[
                    ("key", FieldRole::EphemeronKey),
                    ("datum", FieldRole::EphemeronDatum),
                    ("link", FieldRole::Link),
                ],
                true,
            ),
            (
                &Condition::LAYOUT,
                Condition::KIND,
                66,
                32,
                &[
                    ("message", FieldRole::Value),
                    ("irritants", FieldRole::Value),
                    ("extra", FieldRole::Value),
                ],
                true,
            ),
            (
                &RecordType::LAYOUT,
                RecordType::KIND,
                67,
                64,
                &[
                    ("name", FieldRole::Value),
                    ("parent", FieldRole::Value),
                    ("uid", FieldRole::Value),
                    ("field_names", FieldRole::Value),
                    ("nfields", FieldRole::Fixnum),
                    ("flags", FieldRole::Fixnum),
                    ("pointer_mask", FieldRole::Fixnum),
                ],
                true,
            ),
            (
                &Identifier::LAYOUT,
                Identifier::KIND,
                68,
                32,
                &[("name", FieldRole::Value), ("source", FieldRole::Entry)],
                true,
            ),
            (
                &Port::LAYOUT,
                Port::KIND,
                69,
                16,
                &[("id", FieldRole::Fixnum)],
                true,
            ),
            (
                &Macro::LAYOUT,
                Macro::KIND,
                70,
                32,
                &[
                    ("payload", FieldRole::Host),
                    ("literals", FieldRole::Value),
                    ("scopes", FieldRole::Entry),
                ],
                true,
            ),
            (
                &Syntax::LAYOUT,
                Syntax::KIND,
                77,
                32,
                &[
                    ("datum", FieldRole::Value),
                    ("home", FieldRole::Value),
                    ("entries", FieldRole::Entry),
                ],
                true,
            ),
        ];
        for (layout, kind, code, bytes, fields, never_barrier) in rows {
            assert_eq!(layout.header, HeaderRule::Typed { code });
            assert_eq!(table.kind_of(Tag::new(0b1111), Some(code)), Some(kind));
            assert_eq!((layout.size_for(0), layout.tail), (Some(bytes), None));
            assert_eq!(&roles(layout)[1..], fields);
            assert_eq!(layout.never_barrier, never_barrier);
        }
    }

    /// The model's reference predicate agrees with the heap values' own,
    /// by bit 2: every tag of a heap object, and no immediate.
    #[test]
    fn every_heap_reference_is_one_of_the_model() {
        let heap = crate::heap::Heap::new();
        let pair = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let values = [
            TaggedValue::fixnum(-7),
            TaggedValue::fixnum(5),
            TaggedValue::NULL,
            TaggedValue::TRUE,
            TaggedValue::character('x'),
            pair,
            heap.alloc_vector(vec![pair]),
            heap.alloc_string("s".to_owned()),
            heap.intern_symbol("a-symbol"),
        ];
        for value in values {
            assert_eq!(
                CoreModel::is_reference(value.to_word()),
                value.is_heap_pointer(),
                "{:#x}",
                value.to_word().raw()
            );
        }
        assert!(CoreModel::LAYOUT.names_block_object(pair.to_word()));
    }

    /// A reference to an object made, of each tag, is one the collector
    /// takes for the object's own kind; and under any other heap tag, the
    /// same address names nothing of that kind (5f.3, #1058).
    #[test]
    fn a_words_tag_names_the_object_the_allocator_made() {
        let heap = crate::heap::Heap::new();
        let one = TaggedValue::fixnum(1);
        let record_type = heap.alloc_record_type("point", &["x"]);
        let long = "n".repeat(9_000);
        let objects = [
            (heap.alloc_pair(one, one), 0b0100, Pair::KIND),
            (heap.alloc_vector([one]), 0b0110, Vector::KIND),
            (heap.alloc_record(record_type, &[one]), 0b0111, Record::KIND),
            (heap.alloc_str("s"), 0b1100, Str::KIND),
            (heap.intern_symbol("a-symbol"), 0b1101, Symbol::KIND),
            (heap.intern_symbol(&long), 0b1101, LongSymbol::KIND),
            (heap.alloc_relinked_name("a"), 0b1101, LoneSymbol::KIND),
            (heap.alloc_bytevector([1]), 0b1110, Bytevector::KIND),
            (heap.alloc_real(1e300), 0b1111, Flonum::KIND),
            (record_type, 0b1111, RecordType::KIND),
        ];
        let regions = heap.regions();
        for (object, tag, kind) in objects {
            let word = object.to_word().raw();
            assert_eq!(word & 0xF, tag, "{object:?}");
            for other in 0b0100..=0b1111u64 {
                let named = regions
                    .object_start(&CORE_LAYOUT, patina_gc::Word::from_raw(word & !0xF | other))
                    .map(|(kind, _)| kind);
                if other & 0b100 == 0 {
                    assert!(!CORE_LAYOUT.names_block_object(patina_gc::Word::from_raw(other)));
                } else if other == tag {
                    assert_eq!(named, Some(kind), "{object:?}");
                } else {
                    assert_ne!(named, Some(kind), "{object:?} under {other:04b}");
                }
            }
        }
    }
}
