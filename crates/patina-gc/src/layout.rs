//! The layout specification's data (GC stage 5a.4, #1053; `PRD/GC_PRD.md`
//! §5, §6 and §14): what each kind of heap object looks like, as a table the
//! collector, the verifier and a JIT read.
//!
//! A heap's [`ObjectModel`] names its [`LayoutTable`]: one [`KindLayout`]
//! for each kind, with its tag (§5), its header's type code where it has a
//! header, its fixed words and their roles, and the tail of units or values
//! after them. [`LayoutTable::new`] checks the table as it is made, in a
//! `const`, so a malformed one does not compile:
//!
//! - a headerless kind takes a headerless tag (`0100`, `0101`, `0111`), and
//!   a headered kind a headered one (`0110`, `1100`, `1101`, `1110`,
//!   `1111`), whose word 0 is its header and no other word;
//! - a kind has at least one word, and its fixed words are its fields;
//! - one headerless kind to a tag, one kind to a type code, and a type code
//!   below 32 on the vector tag;
//! - a raw word, a field's or a tail's, only in a kind the barrier never
//!   logs: one with no value in it, or one marked never barriered (§6,
//!   Invariant W);
//! - a pointer-free kind on each pointer-free tag: string, symbol and
//!   bytevector (§5, §6);
//! - an ephemeron has exactly one key, one datum and one link;
//! - a tail's length is in its header, or, in a headerless kind, in its
//!   word 0's referent ([`TailLength::Referent`], 5c.4): bits of a fixed
//!   fixnum or raw word of a headered kind of the table that is never
//!   barriered, and the tail is of values;
//! - a headerless kind holds only value and fixnum words, until a dispatch
//!   through word 0 (stage 5c, #1055): the marker's rescan (5a.6) finds an
//!   object by its start granule alone, with no reference and so no tag,
//!   and traces each word of a headerless one as a value, which reads a
//!   fixnum as one and would lose any other role. PRD §6's headerless
//!   tree-walker lambda, which holds a host id, cannot be declared under
//!   this rule; how a rescan finds such a kind is asked before 5c (T2-E on
//!   #1053).
//!
//! **What it cannot describe yet.** §6 puts five headerless procedure kinds
//! on `0101`, told apart by the descriptor word 0 references. A VM
//! closure's variable length, which its descriptor holds, is described
//! since 5c.4 (#1055), and a record's, which its record type holds, can be
//! at 5d (#1056); a dispatch through word 0's referent comes with the
//! second procedure kind to move into blocks. Until then the table refuses
//! a second headerless kind on a tag.
//!
//! Nothing here reads or writes the heap: the data alone.
//! [`declare_layouts!`](crate::declare_layouts) declares a model: it makes
//! the table from Rust structures, so that a field's offset is the
//! compiler's, and refuses a structure that needs `Drop` or a raw field
//! that may hold a value. An `ObjectModel` also names the walk state its
//! visitors answer and the heap they lend ([`ObjectModel::Walks`],
//! [`ObjectModel::Heap`]), the visitor contract's ([`crate::visit`], 5a.3),
//! which the macro's `walks:` and `heap:` clauses declare. It has no method
//! that takes an object: a collector reads one by the table, through a span
//! it validated (T2-A (d) and Q-N1 (c) on #1053).

use crate::visit::{SlotVisitor, WalkState};

/// A heap reference's tag, the low four bits of its word (§5): bit 2 is set
/// in every one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tag(u8);

impl Tag {
    /// The tag of `bits`.
    ///
    /// # Panics
    ///
    /// Where `bits` is not four bits with bit 2 set: in a `const`, the
    /// build fails.
    pub const fn new(bits: u8) -> Self {
        assert!(
            bits < 16 && bits & 0b0100 != 0,
            "a heap tag is four bits with bit 2 set (PRD/GC_PRD.md section 5)"
        );
        Self(bits)
    }

    /// The four bits.
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Whether word 0 of an object with this tag is a header: the vector,
    /// string, symbol, bytevector and other-headered tags, `0110` and
    /// `11xx`. A pair (`0100`), procedure (`0101`) or record (`0111`) has
    /// none.
    pub const fn is_headered(self) -> bool {
        self.0 == 0b0110 || self.0 & 0b1100 == 0b1100
    }

    /// Whether every object with this tag is pointer-free: the string's,
    /// symbol's and bytevector's (`1100`, `1101`, `1110`), which the barrier
    /// may skip by tag alone (§10).
    pub const fn is_pointer_free(self) -> bool {
        matches!(self.0, 0b1100..=0b1110)
    }
}

/// A kind's index in its table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KindId(u8);

impl KindId {
    /// The kind at `index` in its table.
    pub const fn new(index: u8) -> Self {
        Self(index)
    }

    /// Its index in its table.
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// Whether a kind's word 0 is a header, and its type code if so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeaderRule {
    /// Word 0 is the first field (a pair's car).
    Headerless,
    /// Word 0 is a header, `bits << 16 | code << 8 | 0x81` (§5's
    /// immediates, §6). The 48 bits are the tail's length, or, in a kind
    /// with no tail, a payload of its own (an identifier's scope-set id).
    Typed {
        /// The type code, which tells kinds that share a tag apart.
        code: u8,
    },
}

/// What a fixed word of an object holds, and so what the collector does
/// with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldRole {
    /// The header, word 0 of a headered kind: an immediate, never a value.
    Header,
    /// A value, which may be a heap reference: traced, and a barrier target.
    Value,
    /// A fixnum, which the collector never reads as a reference.
    Fixnum,
    /// A host payload's id, as a fixnum (§6's host handle): reported to the
    /// slot visitor's host entry, never traced as a value. A kind with one
    /// is not pointer-free, since the collector visits it.
    Host,
    /// An index into a table of the embedder's, as a fixnum (core's document
    /// tables; 5c.10, #1055): handed, with the object's header, to
    /// [`ObjectModel::note_entries`] when the marker scans the object, so
    /// that the table's sweep knows which entries live objects name, and
    /// never traced as a value. A kind with one is not pointer-free, since
    /// the collector visits it.
    Entry,
    /// An ephemeron's key: reported with its datum through the slot
    /// visitor's ephemeron entry, never as a strong slot.
    EphemeronKey,
    /// An ephemeron's datum, reported with its key.
    EphemeronDatum,
    /// An ephemeron's link, the collector's own: fixnum 0 outside a
    /// collection, never traced (§6).
    Link,
    /// Bits the collector never reads (a code descriptor's entry, a
    /// flonum's `f64`), allowed only where the barrier never logs (§6,
    /// Invariant W).
    Raw,
}

impl FieldRole {
    /// Whether the word may hold a heap reference the collector traces.
    pub const fn holds_value(self) -> bool {
        matches!(
            self,
            Self::Value | Self::EphemeronKey | Self::EphemeronDatum
        )
    }
}

/// One fixed word of a kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldLayout {
    /// Its name in the declaration.
    pub name: &'static str,
    /// Its offset in bytes from the object's address, a multiple of 8.
    pub offset: u16,
    /// What it holds.
    pub role: FieldRole,
}

impl FieldLayout {
    /// Its displacement from a reference with `tag`: `offset − tag`, what a
    /// load through the reference's word adds (§5's last column: a pair's
    /// car at `w − 4`, its cdr at `w + 4`).
    pub const fn displacement(&self, tag: Tag) -> i32 {
        self.offset as i32 - tag.0 as i32
    }
}

/// What a kind's tail holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TailRole {
    /// Values, a word each (a vector's elements, a continuation's words).
    Values,
    /// Raw units the collector never reads (a string's UTF-32 units, a
    /// bytevector's bytes), allowed where a raw field is.
    Units,
}

/// The repeated part after a kind's fixed words, as long as its header
/// says, or, in a headerless kind, as the object its word 0 references
/// says ([`TailLength`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tail {
    /// Its offset in bytes from the object's address: the end of the fixed
    /// words.
    pub offset: u16,
    /// A unit's size in bytes: 1, 2, 4 or 8, and 8 for values.
    pub unit: u8,
    /// What its units hold.
    pub role: TailRole,
    /// Where its length is read.
    pub length: TailLength,
}

/// Where a tail's length is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TailLength {
    /// The header's 48 bits (§6): a headered kind's.
    Header,
    /// A word of the object the kind's word 0 references (§6's VM closure,
    /// whose free variables its code descriptor counts; 5c.4, #1055): a
    /// headerless kind's, which has no header to hold it.
    Referent(ReferentLength),
}

/// A headerless kind's tail length, read from the object its word 0
/// references (5c.4, #1055): bits `shift` to `shift + width` of the word
/// at byte `offset` of an object of kind `of`. The collector sizes such an
/// object by reading its referent first, which it validates as it
/// validates any reference ([`LayoutTable::new`] checks the rule; the
/// [`LayoutPromise`] says the word never changes under it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReferentLength {
    /// The kind the referent is: a headered kind of the table, never
    /// barriered.
    pub of: KindId,
    /// The byte offset in the referent of the word holding the length: one
    /// of its fixed words, a fixnum or raw one.
    pub offset: u16,
    /// The length's lowest bit in that word.
    pub shift: u8,
    /// Its bits, 1 to 48, a header's length bits at most, with
    /// `shift + width` at most 64.
    pub width: u8,
}

impl ReferentLength {
    /// The length the referent's word `word` holds.
    #[inline(always)]
    pub const fn length_in(&self, word: crate::Word) -> u64 {
        (word.raw() >> self.shift) & ((1u64 << self.width) - 1)
    }
}

/// One kind of heap object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KindLayout {
    /// Its name in the declaration.
    pub name: &'static str,
    /// Its index in its table.
    pub id: KindId,
    /// The tag of a reference to it.
    pub tag: Tag,
    /// Its header, if it has one.
    pub header: HeaderRule,
    /// The size in bytes of its fixed words, the header among them.
    pub fixed: u16,
    /// Its fixed words, in order.
    pub fields: &'static [FieldLayout],
    /// Its tail, if it has one; its length is the header's.
    pub tail: Option<Tail>,
    /// Never a barrier's target: written only by initializing stores, as a
    /// code descriptor is (§6), so it may hold raw words beside values.
    pub never_barrier: bool,
}

/// The granule every object's size rounds up to (§6, §7).
pub const GRANULE: usize = 16;

/// The longest length a header holds: its 48 length bits (§6).
pub const MAX_HEADER_LENGTH: u64 = (1 << 48) - 1;

impl KindLayout {
    /// The byte offsets of an ephemeron kind's key, datum and link, or
    /// `None` for a kind that is not one: `LayoutTable::new` admits a kind
    /// with all three or none, and only a headered one (5a.7).
    pub const fn ephemeron_offsets(&self) -> Option<(u16, u16, u16)> {
        let (mut key, mut datum, mut link) = (0, 0, 0);
        let mut i = 0;
        while i < self.fields.len() {
            let field = &self.fields[i];
            match field.role {
                FieldRole::EphemeronKey => key = field.offset,
                FieldRole::EphemeronDatum => datum = field.offset,
                FieldRole::Link => link = field.offset,
                _ => {}
            }
            i += 1;
        }
        // Word 0 is the header, so an offset of 0 is one not found.
        if key == 0 || datum == 0 || link == 0 {
            return None;
        }
        Some((key, datum, link))
    }

    /// Its size in bytes with a tail of `len` units, rounded up to the
    /// granule (§6: "sizes round up to 16 B", so a three-word kind is 32).
    /// `len` is the tail's length, never a payload in the header's bits,
    /// and 0 for a kind with no tail. `None` where it is not, or where it
    /// is past what a header holds.
    pub const fn size_for(&self, len: usize) -> Option<usize> {
        let bytes = match self.tail {
            None if len == 0 => self.fixed as usize,
            None => return None,
            Some(_) if len as u64 > MAX_HEADER_LENGTH => return None,
            // At most 2^48 units of 255 bytes past a `u16`: well inside the
            // 64-bit `usize` this crate requires (`slot.rs`).
            Some(tail) => len * tail.unit as usize + self.fixed as usize,
        };
        Some((bytes + GRANULE - 1) & !(GRANULE - 1))
    }

    /// The header of an object of this kind: `bits << 16 | code << 8 |
    /// 0x81`, where `bits` is its tail's length, or a kind's own payload
    /// where it has no tail. `None` for a headerless kind, or `bits` past
    /// the header's 48.
    pub const fn header_word(&self, bits: u64) -> Option<crate::Word> {
        match self.header {
            HeaderRule::Headerless => None,
            HeaderRule::Typed { .. } if bits > MAX_HEADER_LENGTH => None,
            HeaderRule::Typed { code } => Some(crate::Word::from_raw(
                bits << 16 | (code as u64) << 8 | 0x81,
            )),
        }
    }

    /// Whether a word of it may hold a value: a field or its tail.
    pub const fn holds_values(&self) -> bool {
        let mut i = 0;
        while i < self.fields.len() {
            if self.fields[i].role.holds_value() {
                return true;
            }
            i += 1;
        }
        matches!(
            self.tail,
            Some(Tail {
                role: TailRole::Values,
                ..
            })
        )
    }

    /// Whether it has a pair's shape: headerless, 16 bytes, no tail, and
    /// two fields, values both, at 0 and 8. The marker marks and scans an
    /// object of such a kind on a path of its own (5b.7, #1054).
    pub const fn is_two_values(&self) -> bool {
        matches!(self.header, HeaderRule::Headerless)
            && self.tail.is_none()
            && self.fixed == 16
            && self.fields.len() == 2
            && self.fields[0].offset == 0
            && matches!(self.fields[0].role, FieldRole::Value)
            && self.fields[1].offset == 8
            && matches!(self.fields[1].role, FieldRole::Value)
    }

    /// What the marker needs of it where it is plain: headered, with no
    /// tail, at most 32 words, and no word the collector visits but values,
    /// so neither an ephemeron's, nor a host payload's id, nor an entry.
    const fn plain(&self) -> Plain {
        if matches!(self.header, HeaderRule::Headerless)
            || self.tail.is_some()
            || self.fields.len() > 32
        {
            return Plain::NONE;
        }
        let mut values = 0u32;
        let mut i = 0;
        while i < self.fields.len() {
            match self.fields[i].role {
                FieldRole::Value => values |= 1 << i,
                FieldRole::Header | FieldRole::Fixnum | FieldRole::Raw => {}
                FieldRole::Host
                | FieldRole::Entry
                | FieldRole::EphemeronKey
                | FieldRole::EphemeronDatum
                | FieldRole::Link => return Plain::NONE,
            }
            i += 1;
        }
        Plain {
            granules: (self.fields.len() * 8).div_ceil(GRANULE) as u8,
            tag: self.tag.bits(),
            values,
        }
    }

    /// Whether the collector has nothing to visit in it: no value, no host
    /// id, and no table's entry (§6's "pf"). Derived from the roles, never declared.
    pub const fn is_pointer_free(&self) -> bool {
        if self.holds_values() {
            return false;
        }
        let mut i = 0;
        while i < self.fields.len() {
            if matches!(self.fields[i].role, FieldRole::Host | FieldRole::Entry) {
                return false;
            }
            i += 1;
        }
        true
    }
}

/// How the collector finds a kind from a reference's tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagDispatch {
    /// No kind has the tag.
    Unused,
    /// The tag's one kind, headerless.
    Kind(KindId),
    /// The kinds of a headered tag, told apart by the header's type code.
    ByHeaderType,
}

/// The sentinel of `LayoutTable::by_type`: no kind has the type code.
const NO_KIND: u8 = u8::MAX;

/// A heap's kinds, checked as the table is made: [`Self::new`] is the only
/// way to make one, so every table is a checked one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutTable {
    /// The model's name.
    name: &'static str,
    /// Its kinds, each at its [`KindId`]'s index.
    kinds: &'static [KindLayout],
    /// What each of the sixteen tags names.
    by_tag: [TagDispatch; 16],
    /// The kind each type code names, or [`NO_KIND`].
    by_type: [u8; 256],
    /// The four-bit tags that name a kind by an alias
    /// ([`Self::with_alias`]), one bit each: those with bit 2 clear name a
    /// block object all the same ([`Self::names_block_object`]).
    aliased: u16,
    /// The headered tag each of the sixteen dispatches as: its own, but
    /// for a tag [`Self::with_header_alias`] reads as another's.
    header_as: [u8; 16],
    /// The four-bit tags, aliased ones among them, whose kind is a pair's
    /// shape ([`KindLayout::is_two_values`]), one bit each: the marker's
    /// fast path (5b.7, #1054).
    pair_tags: u16,
    /// The kinds of that shape, one bit each by index.
    pair_kinds: [u64; 4],
    /// The kinds with something to visit (not [`KindLayout::is_pointer_free`]),
    /// one bit each by index: read for every object the marker marks, where
    /// walking a kind's fields each time cost instructions (5b.7).
    traced_kinds: [u64; 4],
    /// The kinds the marker marks and scans from a few bits, with no walk
    /// of their fields: each by index, zero for any other
    /// ([`KindLayout::plain`]; 5c.8, #1055).
    plain: [Plain; 256],
    /// Each ephemeron kind's key, datum and link, by the kind's index, as
    /// the words' indices; zeros for any other kind, whose word 0 is no key
    /// (an ephemeron is headered). Read for every ephemeron met and woken,
    /// where searching the kind's fields each time cost (5c.10, #1055).
    ephemerons: [[u8; 3]; 256],
}

/// What the marker needs of a kind of a fixed size whose words are values
/// or nothing it visits (5c.8, #1055): how long it is, and which words to
/// follow. A binding record and its cell are met once a collection each, a
/// thousand of them in a bare heap, and walking their fields' roles and
/// computing their size each time cost more than marking them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Plain {
    /// Its granules; 0 where the kind is not plain.
    pub(crate) granules: u8,
    /// Its tag's four bits.
    tag: u8,
    /// Its value words, one bit each by the word's index.
    pub(crate) values: u32,
}

impl Plain {
    /// A kind that is not plain.
    const NONE: Self = Self {
        granules: 0,
        tag: 0,
        values: 0,
    };
}

impl LayoutTable {
    /// A table of no kinds: the arena heap's, whose objects are all in a
    /// foreign space until stage 5b moves pairs into blocks (#1054).
    pub const EMPTY: Self = Self::new("empty", &[]);

    /// The table of `kinds`, checked.
    ///
    /// # Panics
    ///
    /// Where a rule of the module's is broken, with the rule's message. In a
    /// `const` the build fails, where the compiler evaluates it: always for
    /// a free `const` item, but for an associated `const` only where code
    /// the build compiles uses it. So a table is made in a free `const`, as
    /// [`declare_layouts!`](crate::declare_layouts) makes it, and the
    /// [`ObjectModel`] refers to that.
    pub const fn new(name: &'static str, kinds: &'static [KindLayout]) -> Self {
        // Each index fits a `u8` below the sentinel.
        assert!(
            kinds.len() <= NO_KIND as usize,
            "layout: at most 255 kinds to a table"
        );
        let mut by_tag = [TagDispatch::Unused; 16];
        let mut by_type = [NO_KIND; 256];
        let mut pair_tags = 0u16;
        let mut pair_kinds = [0u64; 4];
        let mut traced_kinds = [0u64; 4];
        let mut plain = [Plain::NONE; 256];
        let mut ephemerons = [[0u8; 3]; 256];
        let mut i = 0;
        while i < kinds.len() {
            let kind = &kinds[i];
            assert!(
                kind.id.index() == i,
                "layout: a kind's id is its index in the table"
            );
            check_kind(kind);
            plain[i] = kind.plain();
            if let Some((key, datum, link)) = kind.ephemeron_offsets() {
                assert!(
                    key < 8 * 256 && datum < 8 * 256 && link < 8 * 256,
                    "layout: an ephemeron's words are among its first 256"
                );
                ephemerons[i] = [(key / 8) as u8, (datum / 8) as u8, (link / 8) as u8];
            }
            if !kind.is_pointer_free() {
                traced_kinds[i / 64] |= 1 << (i % 64);
            }
            if kind.is_two_values() {
                pair_kinds[i / 64] |= 1 << (i % 64);
            }
            let tag = kind.tag.bits() as usize;
            match kind.header {
                HeaderRule::Headerless => {
                    assert!(
                        matches!(by_tag[tag], TagDispatch::Unused),
                        "layout: one headerless kind to a tag, until a dispatch through word 0 (stage 5c, #1055)"
                    );
                    by_tag[tag] = TagDispatch::Kind(kind.id);
                    if kind.is_two_values() {
                        pair_tags |= 1 << tag;
                    }
                }
                HeaderRule::Typed { code } => {
                    assert!(
                        by_type[code as usize] == NO_KIND,
                        "layout: one kind to a header type code"
                    );
                    assert!(
                        kind.tag.bits() != 0b0110 || code < 32,
                        "layout: a vector-tagged kind's type code is below 32 (PRD/GC_PRD.md section 6)"
                    );
                    by_tag[tag] = TagDispatch::ByHeaderType;
                    by_type[code as usize] = i as u8;
                }
            }
            i += 1;
        }
        // A length in the referent (5c.4, #1055) names a headered kind of
        // the table, which validation finds by its header, never barriered,
        // so written only as it is made, and one of its fixed words, a
        // fixnum or raw one.
        let mut i = 0;
        while i < kinds.len() {
            if let Some(Tail {
                length: TailLength::Referent(rule),
                ..
            }) = kinds[i].tail
            {
                assert!(
                    rule.of.index() < kinds.len(),
                    "layout: a length in the referent names a kind of the table"
                );
                let of = &kinds[rule.of.index()];
                assert!(
                    matches!(of.header, HeaderRule::Typed { .. }) && of.never_barrier,
                    "layout: a length's referent is a headered kind, never barriered"
                );
                assert!(
                    rule.offset % 8 == 0 && (rule.offset as usize) < of.fields.len() * 8,
                    "layout: a length's word is one of its referent's fixed words"
                );
                assert!(
                    matches!(
                        of.fields[rule.offset as usize / 8].role,
                        FieldRole::Fixnum | FieldRole::Raw
                    ),
                    "layout: a length's word is a fixnum or raw field of its referent"
                );
            }
            i += 1;
        }
        Self {
            name,
            kinds,
            by_tag,
            by_type,
            aliased: 0,
            header_as: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
            pair_tags,
            pair_kinds,
            traced_kinds,
            plain,
            ephemerons,
        }
    }

    /// This table, with the four bits `from`, a three-bit tag at a
    /// 16-aligned object, naming the headerless kind `kind` too: the
    /// transitional tag map of stages 5b to 5e (`PRD/GC_PRD.md` §5), under
    /// which a kind moved into the blocks keeps the three-bit tag core's
    /// words give it until 5f gives it its final four (#1058): a pair its
    /// `011` (#1054), whose bit 2 is clear, and a VM closure its `110`
    /// (5c.4, #1055), whose low four bits read `0110`, §5's final vector
    /// tag, which no kind may take while the alias holds. A word whose low
    /// four bits are `from` is then a reference to an object of `kind` at
    /// its address: [`Self::dispatch_word`], [`Self::names_block_object`]
    /// and [`ObjectModel::is_reference`] read it so. An object aligned to 16
    /// bytes has bit 3 of its word clear, so `from` has it clear too, and a
    /// word with it set is not the alias: no reference where bit 2 is clear
    /// too, and whatever its four bits name where it is set.
    ///
    /// # Panics
    ///
    /// Where `from` is not four bits with bit 3 clear, is a fixnum's or a
    /// special's tag (`000`, `001`), names a kind of its own, whether
    /// declared on it or by an alias, or `kind` is not a headerless kind of
    /// the table.
    pub const fn with_alias(mut self, from: u8, kind: KindId) -> Self {
        assert!(
            from < 16 && from & 0b1000 == 0 && from > 0b001,
            "layout: an alias is a tag of three bits, neither a fixnum's nor a special's"
        );
        assert!(
            matches!(self.by_tag[from as usize], TagDispatch::Unused),
            "layout: one kind to an aliased tag, and none declared on it"
        );
        assert!(
            kind.index() < self.kinds.len()
                && matches!(self.kinds[kind.index()].header, HeaderRule::Headerless),
            "layout: an aliased tag names a headerless kind of the table"
        );
        self.by_tag[from as usize] = TagDispatch::Kind(kind);
        self.aliased |= 1 << from;
        if self.kinds[kind.index()].is_two_values() {
            self.pair_tags |= 1 << from;
        }
        self
    }

    /// This table, with the four bits `from`, a three-bit tag with bit 2
    /// set at a 16-aligned object, dispatching through the header as the
    /// headered tag `to` does: the transitional tag map of stages 5c to 5e
    /// (`PRD/GC_PRD.md` §5), under which a headered kind moved into the
    /// blocks keeps the word core's arenas give it, tag `111` at its
    /// address, whose low four bits are `0111`, until 5f gives it `1111`
    /// (5c.3, #1055; #1058). The kind is declared on `to`, its final tag;
    /// a word whose low four bits are `from` then names whichever of `to`'s
    /// kinds its header's type code says, for the marker, the verifier and
    /// [`ObjectModel::is_reference`] alike. `0111` is §5's final record
    /// tag, headerless, which no kind may take while the alias holds.
    ///
    /// # Panics
    ///
    /// Where `from` is not four bits with bit 2 set and bit 3 clear, or a
    /// kind is declared on it, or it is aliased already, or `to` is not a
    /// headered tag.
    pub const fn with_header_alias(mut self, from: u8, to: u8) -> Self {
        assert!(
            from < 16 && from & 0b1100 == 0b0100,
            "layout: a header alias is a tag of three bits with bit 2 set"
        );
        assert!(
            matches!(self.by_tag[from as usize], TagDispatch::Unused)
                && self.header_as[from as usize] == from,
            "layout: a header alias names no kind of its own, and one tag"
        );
        assert!(
            Tag::new(to).is_headered(),
            "layout: a header alias reads as a headered tag"
        );
        self.by_tag[from as usize] = TagDispatch::ByHeaderType;
        self.header_as[from as usize] = to;
        self
    }

    /// Whether `word`'s tag names a kind of a pair's shape
    /// ([`KindLayout::is_two_values`]), directly or by an alias: the
    /// marker's fast path, which validates and scans such an object with no
    /// dispatch through the table (5b.7, #1054). Says nothing of whether
    /// the word names an object at all.
    #[inline(always)]
    pub const fn names_pair(&self, word: crate::Word) -> bool {
        self.pair_tags & (1 << (word.raw() & 0xF)) != 0
    }

    /// Whether `id` is a kind of a pair's shape.
    #[inline(always)]
    pub const fn is_pair(&self, id: KindId) -> bool {
        let i = id.index();
        self.pair_kinds[i / 64] & (1 << (i % 64)) != 0
    }

    /// Whether the collector has something to visit in a `id` object: not
    /// [`KindLayout::is_pointer_free`], read from a bit set made with the
    /// table.
    #[inline(always)]
    pub const fn is_traced(&self, id: KindId) -> bool {
        let i = id.index();
        self.traced_kinds[i / 64] & (1 << (i % 64)) != 0
    }

    /// [`KindLayout::ephemeron_offsets`] of `id`'s kind, read from what the
    /// table made with it.
    #[inline(always)]
    pub(crate) const fn ephemeron_offsets(&self, id: KindId) -> Option<(u16, u16, u16)> {
        let [key, datum, link] = self.ephemerons[id.index()];
        if key == 0 {
            return None;
        }
        Some((8 * key as u16, 8 * datum as u16, 8 * link as u16))
    }

    /// What the marker needs of `id`'s kind where it is plain, else a
    /// [`Plain`] of no granules.
    #[inline(always)]
    pub(crate) const fn plain(&self, id: KindId) -> Plain {
        self.plain[id.index()]
    }

    /// The plain kind of an object whose reference has `tag`, four bits,
    /// and whose header has the type code `code`, with its granules: what
    /// [`Self::kind_of`] answers for a headered tag, and `None` for a kind
    /// that is not plain.
    #[inline(always)]
    pub(crate) const fn plain_of(&self, tag: u8, code: u8) -> Option<(KindId, u8)> {
        let index = self.by_type[code as usize];
        // The sentinel's too, which no kind has: at most 255 kinds.
        let plain = self.plain[index as usize];
        if plain.granules == 0 || plain.tag != self.header_as[(tag & 0xF) as usize] {
            return None;
        }
        Some((KindId(index), plain.granules))
    }

    /// What the tag of `word`, its low four bits, names: [`Self::dispatch`]
    /// for a heap tag, and for an aliased one ([`Self::with_alias`]) its
    /// kind; `Unused` for any other word.
    #[inline(always)]
    pub const fn dispatch_word(&self, word: crate::Word) -> TagDispatch {
        self.by_tag[(word.raw() & 0xF) as usize]
    }

    /// Whether `word` has a tag that may name an object in the blocks: bit
    /// 2 set, or an aliased tag ([`Self::with_alias`]). The marker hands
    /// any other reference to the foreign space.
    #[inline(always)]
    pub const fn names_block_object(&self, word: crate::Word) -> bool {
        word.raw() & 0b100 != 0 || self.aliased & (1 << (word.raw() & 0xF)) != 0
    }

    /// The kind of an object whose reference has `tag`, and whose header,
    /// where the tag is a headered one, has the type code `header_type`.
    pub const fn kind_of(&self, tag: Tag, header_type: Option<u8>) -> Option<KindId> {
        match (self.by_tag[tag.bits() as usize], header_type) {
            (TagDispatch::Kind(id), None) => Some(id),
            (TagDispatch::ByHeaderType, Some(code)) => {
                let index = self.by_type[code as usize];
                if index == NO_KIND
                    || self.kinds[index as usize].tag.bits() != self.header_as[tag.bits() as usize]
                {
                    None
                } else {
                    Some(KindId(index))
                }
            }
            _ => None,
        }
    }

    /// The kind whose header has the type code `code`, on whichever tag:
    /// what the marker's rescan reads at a start granule (5a.6), which no
    /// reference names, so no tag. Type codes are unique across a table
    /// ([`Self::new`]), so the answer is the one [`Self::kind_of`] gives
    /// for the kind's own tag.
    pub const fn kind_by_type_code(&self, code: u8) -> Option<KindId> {
        match self.by_type[code as usize] {
            NO_KIND => None,
            index => Some(KindId(index)),
        }
    }

    /// The model's name.
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Its kinds, each at its [`KindId`]'s index.
    pub const fn kinds(&self) -> &'static [KindLayout] {
        self.kinds
    }

    /// What `tag` names.
    pub const fn dispatch(&self, tag: Tag) -> TagDispatch {
        self.by_tag[tag.bits() as usize]
    }

    /// The kind `id` names.
    ///
    /// # Panics
    ///
    /// Where `id` is not one of the table's.
    pub const fn kind(&self, id: KindId) -> &KindLayout {
        &self.kinds[id.index()]
    }
}

/// The rules that hold for one kind alone; [`LayoutTable::new`] checks the
/// rest, which are about kinds together.
const fn check_kind(kind: &KindLayout) {
    let headered = matches!(kind.header, HeaderRule::Typed { .. });
    assert!(
        headered == kind.tag.is_headered(),
        "layout: a headered kind takes a headered tag, and a headerless kind a headerless one (PRD/GC_PRD.md section 5)"
    );
    // With the fields consecutive from offset 0, these make the fixed words
    // whole words, at least one, and each field one of them.
    assert!(kind.fixed >= 8, "layout: a kind has at least one word");
    assert!(
        kind.fields.len() * 8 == kind.fixed as usize,
        "layout: a kind's fixed words are its fields"
    );
    let raw_allowed = !kind.holds_values() || kind.never_barrier;
    let (mut keys, mut data, mut links) = (0, 0, 0);
    let mut i = 0;
    while i < kind.fields.len() {
        let field = &kind.fields[i];
        assert!(
            field.offset as usize == 8 * i,
            "layout: fields are consecutive words, in order from offset 0"
        );
        assert!(
            matches!(field.role, FieldRole::Header) == (headered && i == 0),
            "layout: a headered kind's word 0 is its header, and no other word is a header"
        );
        assert!(
            headered || matches!(field.role, FieldRole::Value | FieldRole::Fixnum),
            "layout: a headerless kind holds only value and fixnum words, until a dispatch through word 0 (stage 5c, #1055)"
        );
        match field.role {
            FieldRole::Raw => assert!(
                raw_allowed,
                "layout: a raw word only in a kind with no value or never barriered (PRD/GC_PRD.md section 6, Invariant W)"
            ),
            FieldRole::EphemeronKey => keys += 1,
            FieldRole::EphemeronDatum => data += 1,
            FieldRole::Link => links += 1,
            _ => {}
        }
        i += 1;
    }
    assert!(
        (keys == 0 && data == 0 && links == 0) || (keys == 1 && data == 1 && links == 1),
        "layout: an ephemeron has exactly one key, one datum and one link"
    );
    assert!(
        !kind.tag.is_pointer_free() || kind.is_pointer_free(),
        "layout: a kind on a pointer-free tag is pointer-free (PRD/GC_PRD.md sections 5 and 6)"
    );
    // The tags whose loads §5 gives without a header load: element i of a
    // `0110` object at `w + 2 + 8i`, unit i of a `1100` one at
    // `w − 4 + 4i`, byte i of a `1110` one at `w − 6 + i`.
    let shape = match kind.tag.bits() {
        0b0110 => Some((8, TailRole::Values)),
        0b1100 => Some((4, TailRole::Units)),
        0b1110 => Some((1, TailRole::Units)),
        _ => None,
    };
    if let Some((unit, role)) = shape {
        assert!(
            kind.fixed == 8
                && matches!(kind.tail, Some(tail) if tail.unit == unit && tail.role as u8 == role as u8),
            "layout: a kind on the vector, string or bytevector tag is its header and the tail section 5 loads (PRD/GC_PRD.md section 5)"
        );
    }
    if let Some(tail) = kind.tail {
        match tail.length {
            TailLength::Header => assert!(
                headered,
                "layout: a tail's length is in its header, or, in a headerless kind, in its word 0's referent (a `length:` clause)"
            ),
            TailLength::Referent(rule) => {
                assert!(
                    !headered,
                    "layout: a headered kind's tail length is in its header, not its referent"
                );
                assert!(
                    matches!(tail.role, TailRole::Values),
                    "layout: a length in the referent sizes a tail of values"
                );
                assert!(
                    matches!(kind.fields[0].role, FieldRole::Value),
                    "layout: a length in the referent needs word 0 a value, the reference to it"
                );
                assert!(
                    rule.width >= 1 && rule.width <= 48,
                    "layout: a length in the referent is 1 to 48 bits, a header's at most"
                );
                assert!(
                    rule.shift as u32 + rule.width as u32 <= 64,
                    "layout: a length in the referent is bits of one word"
                );
            }
        }
        assert!(
            tail.offset == kind.fixed,
            "layout: a tail starts at the end of the fixed words"
        );
        assert!(
            matches!(tail.unit, 1 | 2 | 4 | 8),
            "layout: a tail's unit is 1, 2, 4 or 8 bytes"
        );
        match tail.role {
            TailRole::Values => assert!(
                tail.unit == 8,
                "layout: a tail of values has a word to a unit"
            ),
            TailRole::Units => assert!(
                raw_allowed,
                "layout: a raw tail only in a kind with no value or never barriered (PRD/GC_PRD.md section 6, Invariant W)"
            ),
        }
    }
}

/// A heap's object model: the layouts of its kinds, the walk state its
/// visitors answer, and the heap they lend (§14).
///
/// # Safety
///
/// [`Self::LAYOUT`] describes every object a heap over the model holds: the
/// collector reads an object's words, and finds the references among them,
/// by the table alone. [`declare_layouts!`](crate::declare_layouts)
/// implements it, from the Rust structures whose offsets the table holds,
/// with [`Self::LAYOUT`] referring to a free `const`, which the build
/// evaluates, and so checks, whether or not anything uses the model
/// ([`LayoutTable::new`]). It has no method that takes an object: a
/// collector reads one by the table, through a span it validated inside
/// one block, whose words may be any bits (T2-A (d) and Q-N1 (c) on #1053).
///
/// [`Self::drain_walks`] is provided, and delegates to [`Self::Walks`]'s
/// drain ([`WalkState::drain`]): never override it, so that the drain a
/// collector runs is the walk state's. `declare_layouts!` never does.
pub unsafe trait ObjectModel: LayoutPromise + Sized + 'static {
    /// The model's kinds.
    const LAYOUT: &'static LayoutTable;

    /// The walk state every visitor over this model answers (D1 (b) and Q2 (B)
    /// on #1053): the dedup sets and queues of the structures the embedder
    /// shares off the heap, which a collection walks once however many
    /// paths reach them ([`SlotVisitor::walks`]). `()` for a model with
    /// none, `declare_layouts!`' default.
    type Walks: WalkState<Self>;

    /// What a visitor over this model lends a provider to read
    /// ([`SlotVisitor::heap`], Q1 (d) on #1053): core's arena heap until
    /// stage 5e, whose code descriptors hold the VM's register maps. `()`
    /// for a model with none, `declare_layouts!`' default. Stage 5e may
    /// delete it.
    type Heap: 'static;

    /// The embedder's host payload table ([`HostTable`](crate::HostTable),
    /// Q-W1 (b) on #1053): what a host field names, traced inside step 2's
    /// fixpoint and pruned at step 6. A collection borrows one through the
    /// [`WeakRegistry`](crate::WeakRegistry) it is lent; it owns none.
    /// `()` for a model with no payloads, `declare_layouts!`' default.
    type Hosts: crate::HostTable<Self>;

    /// The low three bits of a word that names an object of a foreign space
    /// (`crate::foreign`) though its bit 2 is clear, a bit for each tag
    /// (bit `k` for tag `k`): core's transitional pair tag `011` until
    /// stage 5f (#1058), which a layout's `Tag` cannot express. The marker
    /// hands such a word to the foreign space, never to the blocks, and
    /// takes any other word with bit 2 clear for an immediate. 0, the
    /// default, for every model but core's; `declare_layouts!`'
    /// `foreign_tags:` clause sets it. 5a.12c's, deleted at 5f.
    #[doc(hidden)]
    const FOREIGN_TAGS: u8 = 0;

    /// Whether `word` names an object, in the blocks or a foreign space:
    /// bit 2 set, or a tag of [`Self::FOREIGN_TAGS`]. Never override it.
    #[doc(hidden)]
    #[inline(always)]
    fn is_reference(word: crate::Word) -> bool {
        Self::LAYOUT.names_block_object(word)
            || Self::FOREIGN_TAGS & (1 << (word.raw() & 0b111)) != 0
    }

    /// Whether an ephemeron holds its key as an ordinary field, where the
    /// key is an object of the blocks with this header: one a program can
    /// make again `eq?`-identically from data, core's interned symbols
    /// (`PRD/GC_PRD.md` §9.5, "Canonicality"). The marker asks it of a key
    /// not marked yet, of a headered kind alone, and then marks the key with
    /// the datum. No kind's, the default; `declare_layouts!`' `held_keys:`
    /// clause names the function (5c.10, #1055).
    #[inline]
    fn holds_key(_header: crate::Word) -> bool {
        false
    }

    /// An object with an entry field ([`FieldRole::Entry`]) is marked: its
    /// header, and the field's word. The model records in the walk state
    /// which entries of its tables the object names, those its header names
    /// among them. The marker calls it as it scans the object, once, or
    /// again where a full stack made it scan a block over, so noting one
    /// twice must be harmless; and it may call it inside a foreign space's
    /// trace, where it has no heap to lend, so it hands over the words
    /// alone. `declare_layouts!`' `note_entries:` clause names the function
    /// (5c.10, #1055).
    ///
    /// # Panics
    ///
    /// The default always: an entry no one notes would be freed under the
    /// object that names it.
    #[inline]
    fn note_entries(_walks: &mut Self::Walks, header: crate::Word, _entry: crate::Word) {
        panic!("a kind with an `entry` field, and no `note_entries:` clause: {header:?}")
    }

    /// One step of the walk state's drain, for a visitor over this model:
    /// [`WalkState::drain`] of [`Self::Walks`], answering whether there was
    /// work. A collector calls it whenever its own worklist is empty, until
    /// it answers false. Never override it.
    #[inline]
    fn drain_walks<V: SlotVisitor<Self> + ?Sized>(visitor: &mut V) -> bool {
        <Self::Walks as WalkState<Self>>::drain(visitor)
    }
}

/// The promises a layout declaration makes that [`declare_layouts!`]'s
/// checks cannot test, made where the declaration is (T2-C (a′) on #1053,
/// the owner's ruling of 2026-12-15): the declarer writes
///
/// ```text
/// // SAFETY: <why each promise below holds for this model's kinds>
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// beside its `declare_layouts!`, whose `ObjectModel` impl requires it
/// ([`ObjectModel`]'s supertrait), so a declaration without it does not
/// compile, and the `unsafe` keyword and its `// SAFETY:` comment are in
/// the declarer's own code, where the `unsafe_code` lint and clippy's
/// `undocumented_unsafe_blocks` see them. The macro's own `unsafe impl`
/// is in `patina-gc`'s expansion, where neither lint reports.
///
/// # Safety
///
/// For every kind the model declares:
///
/// 1. **Roles.** A field declared `fixnum`, `host`, `entry` or `link` never holds a
///    reference: the collector never traces it, so an object only it
///    named would be freed. A `host` field holds a host payload's id, a
///    `link` the collector's own word. Each is a [`crate::HeapSlot`],
///    which a safe store could fill with anything: the declarer's code
///    never does.
/// 2. **Barriers.** A kind declared `never_barrier: true` is written only
///    by the stores that initialize it, which the barrier does not log
///    (§6, Invariant W).
/// 3. **Foreign tags.** `foreign_tags:` names every tag whose words, with
///    bit 2 clear, name an object of the embedder's foreign space
///    (`crate::foreign`): the marker takes any other such word for an
///    immediate, and the foreign space's sweep frees what it left
///    unmarked.
/// 4. **Lengths.** The word a `length:` clause names is written only by
///    its object's initializing stores, and word 0 of a kind with such a
///    clause only by its own (5c.4, #1055): the collector sizes the object
///    by the referent's bits, and a length that changed under a live
///    object would have it trace another object's words, or stop short of
///    its own.
///
/// A raw field's type carries its own promise, an `unsafe impl` of
/// [`RawBits`], which the macro checks for.
///
/// A declaration without the promise does not compile:
///
/// ```compile_fail,E0277
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Pair = 0 {
///         tag: 0b0100,
///         fields { car: value, cdr: value }
///     }
/// }
/// ```
///
/// and its twin, which makes it, does:
///
/// ```
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Pair = 0 {
///         tag: 0b0100,
///         fields { car: value, cdr: value }
///     }
/// }
/// // SAFETY: a pair's two fields are values, it has no barrier exemption,
/// // and the model names no foreign tag.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
pub unsafe trait LayoutPromise {}

/// A type whose bits the collector never reads: a raw field's, or a tail
/// unit's (§6: declared raw, never scanned, never a barrier's target).
///
/// # Safety
///
/// No value of the type holds a heap reference, in any build: the collector
/// never traces it, so one it held would not keep its object alive, and
/// would not be updated when the object moved. [`crate::Word`] and
/// [`crate::HeapSlot`], which may hold a value, are not `RawBits`.
pub unsafe trait RawBits {}

// SAFETY: integers and floats are bits; none of them is a heap reference.
unsafe impl RawBits for u8 {}
// SAFETY: as for `u8`.
unsafe impl RawBits for u16 {}
// SAFETY: as for `u8`.
unsafe impl RawBits for u32 {}
// SAFETY: as for `u8`.
unsafe impl RawBits for u64 {}
// SAFETY: as for `u8`.
unsafe impl RawBits for i64 {}
// SAFETY: as for `u8`.
unsafe impl RawBits for f64 {}
// SAFETY: a pointer to code or to a Rust structure outside the heap (a code
// descriptor's entry, §6), which the collector never follows.
unsafe impl RawBits for *const () {}

/// Fails to compile unless `T` is [`RawBits`]: `declare_layouts!`'s check
/// of a raw field's type and of a tail's unit.
#[doc(hidden)]
pub const fn assert_raw_bits<T: RawBits>() {}

/// Declares an object model (§6, "One layout specification"): for each
/// kind a `#[repr(C)]` structure of its fixed words and its [`KindLayout`],
/// with the compiler's offsets (`offset_of!`); the model's [`LayoutTable`],
/// in a free `const` that the build evaluates, and so checks, whether or
/// not anything uses it; and its [`ObjectModel`].
///
/// ```
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Pair = 0 {
///         tag: 0b0100,
///         fields { car: value, cdr: value }
///     }
///     kind Flonum = 1 {
///         tag: 0b1111,
///         header: 33,
///         fields { bits: raw(f64) }
///     }
///     kind Vector = 2 {
///         tag: 0b0110,
///         header: 1,
///         fields {},
///         tail: values
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// use patina_gc::ObjectModel;
/// use patina_gc::layout::FieldRole;
/// assert_eq!(Pair::LAYOUT.fields[1].offset, 8);
/// assert_eq!(Flonum::LAYOUT.fields[1].role, FieldRole::Raw);
/// assert_eq!(Vector::LAYOUT.size_for(3), Some(32));
/// assert_eq!(Model::LAYOUT.kinds().len(), 3);
/// ```
///
/// **The grammar.** A model's name and its table's come first, then the
/// model's walk state and heap where it names them, then each kind:
///
/// ```text
/// [walks: TYPE;]
/// [heap: TYPE;]
/// [hosts: TYPE;]
/// kind NAME = ID {
///     tag: BITS,
///     [header: CODE,]
///     [never_barrier: true,]
///     fields { FIELD: ROLE, ... }
///     [, tail: values | units(U)]
///     [, length: bits LO..HI of KIND.FIELD]
/// }
/// ```
///
/// - `ID` is the kind's index in the table, which [`LayoutTable::new`]
///   checks.
/// - `length:` says where a headerless kind's tail of values is as long
///   as: bits `LO` to `HI` (`HI` excluded) of field `FIELD` of the kind
///   `KIND` object its word 0 references ([`TailLength::Referent`]; 5c.4,
///   #1055). A headered kind's tail is as long as its header says, and
///   takes no `length:`.
/// - A `ROLE` is `value`, `fixnum`, `host`, `key`, `datum`, `link` or
///   `raw(T)`, for [`FieldRole`]'s `Value`, `Fixnum`, `Host`,
///   `EphemeronKey`, `EphemeronDatum`, `Link` and `Raw`.
/// - A kind's structure holds its fixed words: `header: Word` first where
///   it has a header, then each field, a [`HeapSlot`](crate::HeapSlot) for
///   every role but `raw(T)`, whose field is a `T`. Its tail follows the
///   structure in memory, as long as the header says, and is not a field
///   of it. The structure is public, with public fields, and has
///   associated `KIND` and `LAYOUT` constants.
/// - `walks: TYPE;` names the model's [`ObjectModel::Walks`], a
///   [`WalkState`] of the model, `heap: TYPE;` its [`ObjectModel::Heap`],
///   and `hosts: TYPE;` its [`ObjectModel::Hosts`], a
///   [`HostTable`](crate::HostTable) of the model; each is `()` where its
///   clause is left out. They are data: a type, and nothing the macro
///   implements on it, so the
///   model's `drain_walks` stays the provided one, and the walk state's
///   drain is its own `impl WalkState<Model> for TYPE`. Each type is at
///   least as visible as the model: they are associated types of its
///   `ObjectModel` impl (E0446 at the invocation otherwise).
///
/// A model with both clauses, whose walk state drains nothing:
///
/// ```
/// #[derive(Default)]
/// pub struct Walks;
/// impl patina_gc::WalkState<Model> for Walks {}
/// pub struct Arena {
///     pub objects: usize,
/// }
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     walks: Walks;
///     heap: Arena;
///     kind Pair = 0 {
///         tag: 0b0100,
///         fields { car: value, cdr: value }
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// use patina_gc::ObjectModel;
/// use std::any::TypeId;
/// assert_eq!(TypeId::of::<<Model as ObjectModel>::Walks>(), TypeId::of::<Walks>());
/// assert_eq!(TypeId::of::<<Model as ObjectModel>::Heap>(), TypeId::of::<Arena>());
/// // No `hosts:` clause: a table holding no payload.
/// assert_eq!(TypeId::of::<<Model as ObjectModel>::Hosts>(), TypeId::of::<()>());
/// assert_eq!(Model::LAYOUT.kinds().len(), 1);
/// ```
///
/// A VM closure as §6 lays it out (5c.4, #1055): no header, word 0 its
/// descriptor, its free variables as many as bits 35 to 59 of the
/// descriptor's `meta` say:
///
/// ```
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Code = 0 {
///         tag: 0b1111,
///         header: 46,
///         never_barrier: true,
///         fields { body: raw(*const ()), meta: fixnum },
///         tail: values
///     }
///     kind Closure = 1 {
///         tag: 0b0101,
///         fields { code: value },
///         tail: values,
///         length: bits 35..59 of Code.meta
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, a
/// // descriptor is written only as it is made, as a closure's word 0 is, and
/// // no tag names a foreign object.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// use patina_gc::layout::{ReferentLength, TailLength};
/// let rule = ReferentLength { of: Code::KIND, offset: 16, shift: 35, width: 24 };
/// assert_eq!(Closure::LAYOUT.tail.unwrap().length, TailLength::Referent(rule));
/// assert_eq!(Closure::LAYOUT.size_for(3), Some(32));
/// ```
///
/// **The checks.** The build fails where the table breaks a rule of
/// [`LayoutTable::new`]'s, and:
///
/// - where a kind's structure needs `Drop`: no heap object owns a Rust
///   value (§6), and the collector never runs a destructor;
/// - where a tail's unit needs `Drop`, for the same reason;
/// - where a raw field's type, or a tail's unit, is not [`RawBits`], where
///   a raw field is not one word, or a unit not 1, 2, 4 or 8 bytes, and
///   where a raw field names no type;
/// - where `walks:` names a type that is not a [`WalkState`] of the model;
/// - where a `length:` clause sizes no tail of values, or names a field its
///   kind has not.
///
/// A `length:` clause on a tail of units fails the build:
///
/// ```compile_fail
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Code = 0 {
///         tag: 0b1111,
///         header: 46,
///         never_barrier: true,
///         fields { meta: fixnum }
///     }
///     kind Closure = 1 {
///         tag: 0b0101,
///         fields { code: value },
///         tail: units(u8),
///         length: bits 3..19 of Code.meta
///     }
/// }
/// // SAFETY: only for the test.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// and its twin, a tail of values, compiles:
///
/// ```
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Code = 0 {
///         tag: 0b1111,
///         header: 46,
///         never_barrier: true,
///         fields { meta: fixnum }
///     }
///     kind Closure = 1 {
///         tag: 0b0101,
///         fields { code: value },
///         tail: values,
///         length: bits 3..19 of Code.meta
///     }
/// }
/// // SAFETY: a descriptor is written only as it is made, as a closure's word
/// // 0 is, and no field declared fixnum holds a reference.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// A raw field that needs `Drop` fails the build:
///
/// ```compile_fail,E0080
/// struct Owns(u64);
/// impl Drop for Owns {
///     fn drop(&mut self) {}
/// }
/// // SAFETY: only for the test: its bits are never a heap reference.
/// unsafe impl patina_gc::layout::RawBits for Owns {}
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Boxed = 0 {
///         tag: 0b1111,
///         header: 40,
///         fields { owned: raw(Owns) }
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// Its twin, the same with no `Drop`, compiles:
///
/// ```
/// struct Owns(u64);
/// // SAFETY: only for the test: its bits are never a heap reference.
/// unsafe impl patina_gc::layout::RawBits for Owns {}
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Boxed = 0 {
///         tag: 0b1111,
///         header: 40,
///         fields { owned: raw(Owns) }
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// A raw field that may hold a value fails the build:
///
/// ```compile_fail,E0277
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Hidden = 0 {
///         tag: 0b1111,
///         header: 40,
///         fields { slot: raw(patina_gc::HeapSlot) }
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// Its twin, a raw `u64`, compiles:
///
/// ```
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Hidden = 0 {
///         tag: 0b1111,
///         header: 40,
///         fields { slot: raw(u64) }
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// A raw field that names no type fails the build. It once fell through to
/// a catch-all arm and became a `HeapSlot` the table called raw; the
/// doctest keeps such an arm from coming back:
///
/// ```compile_fail
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Hidden = 0 {
///         tag: 0b1111,
///         header: 40,
///         fields { slot: raw }
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// So does a raw field that is not one word:
///
/// ```compile_fail,E0080
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Hidden = 0 {
///         tag: 0b1111,
///         header: 40,
///         fields { slot: raw(u32) }
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// (The twin of both is the `raw(u64)` above.) A tail's unit is held as a
/// raw field is: to [`RawBits`], here refusing a `Word`, which may be a
/// value,
///
/// ```compile_fail,E0277
/// struct Unit(u8);
/// // SAFETY: only for the test: its bits are never a heap reference.
/// unsafe impl patina_gc::layout::RawBits for Unit {}
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Blob = 0 {
///         tag: 0b1111,
///         header: 40,
///         fields {},
///         tail: units(patina_gc::Word)
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// to no `Drop`,
///
/// ```compile_fail,E0080
/// struct Unit(u8);
/// // SAFETY: only for the test: its bits are never a heap reference.
/// unsafe impl patina_gc::layout::RawBits for Unit {}
/// impl Drop for Unit {
///     fn drop(&mut self) {}
/// }
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Blob = 0 {
///         tag: 0b1111,
///         header: 40,
///         fields {},
///         tail: units(Unit)
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// and to 1, 2, 4 or 8 bytes, here refusing 257, which a table's `u8`
/// would have read as 1:
///
/// ```compile_fail,E0080
/// struct Unit([u8; 257]);
/// // SAFETY: only for the test: its bits are never a heap reference.
/// unsafe impl patina_gc::layout::RawBits for Unit {}
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Blob = 0 {
///         tag: 0b1111,
///         header: 40,
///         fields {},
///         tail: units(Unit)
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// Their twin, which each of the three changes in one place (the unit's
/// type, a `Drop`, the unit's size), compiles:
///
/// ```
/// struct Unit(u8);
/// // SAFETY: only for the test: its bits are never a heap reference.
/// unsafe impl patina_gc::layout::RawBits for Unit {}
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Blob = 0 {
///         tag: 0b1111,
///         header: 40,
///         fields {},
///         tail: units(Unit)
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// assert_eq!(Blob::LAYOUT.tail.map(|tail| tail.unit), Some(1));
/// ```
///
/// A headerless kind with a word that is neither a value nor a fixnum fails
/// the build, here a host id on the pair tag: the marker's rescan reads a
/// headerless object's words as values (5a.6), until stage 5c's dispatch
/// through word 0 (#1055):
///
/// ```compile_fail,E0080
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Handle = 0 {
///         tag: 0b0100,
///         fields { id: host, v: value }
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// Its twin, the host id a fixnum, compiles:
///
/// ```
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     kind Handle = 0 {
///         tag: 0b0100,
///         fields { id: fixnum, v: value }
///     }
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// And a table that breaks a rule of [`LayoutTable::new`]'s fails the
/// build, here a raw word beside a value (Invariant W), even in a module
/// that nothing uses:
///
/// ```compile_fail,E0080
/// mod unused {
///     patina_gc::declare_layouts! {
///         model Model;
///         table TABLE;
///         kind Mixed = 0 {
///             tag: 0b1111,
///             header: 40,
///             fields { bits: raw(f64), v: value }
///         }
///     }
///     // SAFETY: no field declared fixnum, host or link holds a reference, no kind
///     // is written after its initialization unless it has a barrier, and no
///     // tag names a foreign object but those `foreign_tags:` names.
///     unsafe impl patina_gc::LayoutPromise for Model {}
/// }
/// ```
///
/// Its twin, with the kind marked never barriered, compiles:
///
/// ```
/// mod unused {
///     patina_gc::declare_layouts! {
///         model Model;
///         table TABLE;
///         kind Mixed = 0 {
///             tag: 0b1111,
///             header: 40,
///             never_barrier: true,
///             fields { bits: raw(f64), v: value }
///         }
///     }
///     // SAFETY: no field declared fixnum, host or link holds a reference, no kind
///     // is written after its initialization unless it has a barrier, and no
///     // tag names a foreign object but those `foreign_tags:` names.
///     unsafe impl patina_gc::LayoutPromise for Model {}
/// }
/// ```
///
/// A `walks:` type that is not a walk state of the model fails the build:
///
/// ```compile_fail,E0277
/// #[derive(Default)]
/// pub struct NotState;
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     walks: NotState;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// Its twin, the same type made one, compiles:
///
/// ```
/// #[derive(Default)]
/// pub struct NotState;
/// impl patina_gc::WalkState<Model> for NotState {}
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     walks: NotState;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// A `foreign_tags:` clause that names tag 0, a fixnum's, fails the build
/// (`ObjectModel::FOREIGN_TAGS`):
///
/// ```compile_fail,E0080
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     foreign_tags: 1 | 1 << 0b011;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
///
/// Its twin, naming tag `011` alone, compiles:
///
/// ```
/// patina_gc::declare_layouts! {
///     pub model Model;
///     pub table TABLE;
///     foreign_tags: 1 << 0b011;
/// }
/// // SAFETY: no field declared fixnum, host or link holds a reference, no kind
/// // is written after its initialization unless it has a barrier, and no
/// // tag names a foreign object but those `foreign_tags:` names.
/// unsafe impl patina_gc::LayoutPromise for Model {}
/// ```
#[macro_export]
macro_rules! declare_layouts {
    // A model's walk state or heap: the type its clause names, or `()`.
    (@or_unit) => { () };
    (@or_unit $t:ty) => { $t };

    // A kind's structure, with its header where it has one.
    (@struct $kind:ident [] { $($field:ident : $ty:ty,)* }) => {
        #[doc = ::core::concat!("The fixed words of a `", ::core::stringify!($kind), "`.")]
        #[repr(C)]
        pub struct $kind {
            $(
                #[doc = ::core::concat!("Its `", ::core::stringify!($field), "`.")]
                pub $field: $ty,
            )*
        }
    };
    (@struct $kind:ident [$code:expr] { $($field:ident : $ty:ty,)* }) => {
        #[doc = ::core::concat!("The fixed words of a `", ::core::stringify!($kind), "`.")]
        #[repr(C)]
        pub struct $kind {
            /// Its header, an immediate.
            pub header: $crate::Word,
            $(
                #[doc = ::core::concat!("Its `", ::core::stringify!($field), "`.")]
                pub $field: $ty,
            )*
        }
    };

    // A field's type, and its role.
    (@ty raw($raw:ty)) => { $raw };
    (@ty raw) => {
        ::core::compile_error!("layout: a raw field names its type, `raw(T)`, a `RawBits` type")
    };
    (@ty value) => { $crate::HeapSlot };
    (@ty fixnum) => { $crate::HeapSlot };
    (@ty host) => { $crate::HeapSlot };
    (@ty entry) => { $crate::HeapSlot };
    (@ty key) => { $crate::HeapSlot };
    (@ty datum) => { $crate::HeapSlot };
    (@ty link) => { $crate::HeapSlot };
    (@role value) => { $crate::layout::FieldRole::Value };
    (@role fixnum) => { $crate::layout::FieldRole::Fixnum };
    (@role host) => { $crate::layout::FieldRole::Host };
    (@role entry) => { $crate::layout::FieldRole::Entry };
    (@role key) => { $crate::layout::FieldRole::EphemeronKey };
    (@role datum) => { $crate::layout::FieldRole::EphemeronDatum };
    (@role link) => { $crate::layout::FieldRole::Link };
    (@role raw) => { $crate::layout::FieldRole::Raw };

    // A kind's header rule, and its header's field.
    (@header []) => { $crate::layout::HeaderRule::Headerless };
    (@header [$code:expr]) => { $crate::layout::HeaderRule::Typed { code: $code } };
    (@header_field $kind:ident $code:expr) => {
        $crate::layout::FieldLayout {
            name: "header",
            offset: ::core::mem::offset_of!($kind, header) as u16,
            role: $crate::layout::FieldRole::Header,
        }
    };

    // A kind's tail, after its structure, and where its length is read:
    // the header's 48 bits, or, with a `length:` clause, bits of a word of
    // the object its word 0 references (5c.4, #1055).
    (@tail $kind:ident [] []) => { ::core::option::Option::None };
    (@tail $kind:ident [] [$($length:tt)+]) => {
        ::core::compile_error!("layout: a `length:` clause sizes a tail of values, and the kind has no tail")
    };
    (@tail $kind:ident [values] []) => {
        ::core::option::Option::Some($crate::layout::Tail {
            offset: ::core::mem::size_of::<$kind>() as u16,
            unit: 8,
            role: $crate::layout::TailRole::Values,
            length: $crate::layout::TailLength::Header,
        })
    };
    (@tail $kind:ident [values] [$lo:literal, $hi:literal, $of:ident, $field:ident]) => {
        ::core::option::Option::Some($crate::layout::Tail {
            offset: ::core::mem::size_of::<$kind>() as u16,
            unit: 8,
            role: $crate::layout::TailRole::Values,
            length: $crate::layout::TailLength::Referent($crate::layout::ReferentLength {
                of: $of::KIND,
                offset: ::core::mem::offset_of!($of, $field) as u16,
                shift: $lo,
                width: $hi - $lo,
            }),
        })
    };
    (@tail $kind:ident [units($unit:ty)] []) => {
        ::core::option::Option::Some($crate::layout::Tail {
            offset: ::core::mem::size_of::<$kind>() as u16,
            // The unit's checks, a free `const` beside the kind, hold its
            // size to 1, 2, 4 or 8 before this narrows it.
            unit: ::core::mem::size_of::<$unit>() as u8,
            role: $crate::layout::TailRole::Units,
            length: $crate::layout::TailLength::Header,
        })
    };
    (@tail $kind:ident [units($unit:ty)] [$($length:tt)+]) => {
        ::core::compile_error!("layout: a `length:` clause sizes a tail of values, not of units")
    };

    (
        $mvis:vis model $model:ident;
        $tvis:vis table $table:ident;
        $(walks: $walks:ty;)?
        $(heap: $heap:ty;)?
        $(hosts: $hosts:ty;)?
        $(foreign_tags: $ftags:expr;)?
        $(alias_tags: $($afrom:literal => $akind:ident),+ ;)?
        $(header_alias_tags: $($hfrom:literal => $hto:literal),+ ;)?
        $(held_keys: $held:path;)?
        $(note_entries: $note:path;)?
        $(
            kind $kind:ident = $id:literal {
                tag: $tag:expr,
                $(header: $code:expr,)?
                $(never_barrier: $nb:literal,)?
                fields { $($field:ident : $role:ident $(($raw:ty))?),* $(,)? }
                $(, tail: $trole:ident $(($unit:ty))?)?
                $(, length: bits $llo:literal .. $lhi:literal of $lof:ident . $lfield:ident)?
                $(,)?
            }
        )*
    ) => {
        $(
            $crate::declare_layouts!(@struct $kind [$($code)?] {
                $($field : $crate::declare_layouts!(@ty $role $(($raw))?),)*
            });

            const _: () = ::core::assert!(
                !::core::mem::needs_drop::<$kind>(),
                ::core::concat!(
                    "layout: kind ",
                    ::core::stringify!($kind),
                    " needs Drop; no heap object owns a Rust value (PRD/GC_PRD.md section 6)"
                )
            );
            $($(
                const _: () = {
                    $crate::layout::assert_raw_bits::<$raw>();
                    ::core::assert!(
                        ::core::mem::size_of::<$raw>() == 8 && ::core::mem::align_of::<$raw>() <= 8,
                        "layout: a raw field is one word"
                    );
                };
            )?)*
            $($(
                const _: () = {
                    $crate::layout::assert_raw_bits::<$unit>();
                    ::core::assert!(
                        !::core::mem::needs_drop::<$unit>(),
                        "layout: a tail's unit needs Drop; no heap object owns a Rust value (PRD/GC_PRD.md section 6)"
                    );
                    ::core::assert!(
                        ::core::matches!(::core::mem::size_of::<$unit>(), 1 | 2 | 4 | 8),
                        "layout: a tail's unit is 1, 2, 4 or 8 bytes"
                    );
                };
            )?)?

            impl $kind {
                /// The kind's id in its model's table.
                pub const KIND: $crate::layout::KindId = $crate::layout::KindId::new($id);
                /// The kind's layout, with the compiler's offsets.
                pub const LAYOUT: $crate::layout::KindLayout = $crate::layout::KindLayout {
                    name: ::core::stringify!($kind),
                    id: Self::KIND,
                    tag: $crate::layout::Tag::new($tag),
                    header: $crate::declare_layouts!(@header [$($code)?]),
                    fixed: ::core::mem::size_of::<$kind>() as u16,
                    fields: &[
                        $($crate::declare_layouts!(@header_field $kind $code),)?
                        $(
                            $crate::layout::FieldLayout {
                                name: ::core::stringify!($field),
                                offset: ::core::mem::offset_of!($kind, $field) as u16,
                                role: $crate::declare_layouts!(@role $role),
                            },
                        )*
                    ],
                    tail: $crate::declare_layouts!(
                        @tail $kind [$($trole $(($unit))?)?] [$($llo, $lhi, $lof, $lfield)?]
                    ),
                    never_barrier: false $(|| $nb)?,
                };
            }
        )*

        #[doc = ::core::concat!("The object model of `", ::core::stringify!($table), "`'s kinds.")]
        $mvis enum $model {}

        #[doc = ::core::concat!("The kinds of `", ::core::stringify!($model), "`, checked.")]
        $tvis const $table: $crate::layout::LayoutTable =
            $crate::layout::LayoutTable::new(::core::stringify!($model), &[$($kind::LAYOUT),*])
                $($(.with_alias($afrom, $akind::KIND))+)?
                $($(.with_header_alias($hfrom, $hto))+)?;

        // SAFETY: the table is made from the structures above, with the
        // compiler's offsets, and checked as it is made, in the free `const`
        // above, which the build evaluates; `drain_walks` is the provided
        // one.
        unsafe impl $crate::layout::ObjectModel for $model {
            const LAYOUT: &'static $crate::layout::LayoutTable = &$table;
            type Walks = $crate::declare_layouts!(@or_unit $($walks)?);
            type Heap = $crate::declare_layouts!(@or_unit $($heap)?);
            type Hosts = $crate::declare_layouts!(@or_unit $($hosts)?);
            const FOREIGN_TAGS: u8 = 0 $(| $ftags)?;
            $(
                #[inline]
                fn holds_key(header: $crate::Word) -> bool {
                    $held(header)
                }
            )?
            $(
                #[inline]
                fn note_entries(
                    walks: &mut Self::Walks,
                    header: $crate::Word,
                    entry: $crate::Word,
                ) {
                    $note(walks, header, entry)
                }
            )?
        }

        // A fixnum's tag, 0, is never an object's: the marker parks a block
        // ephemeron by its address, a word of that tag.
        const _: () = ::core::assert!(
            <$model as $crate::layout::ObjectModel>::FOREIGN_TAGS & 1 == 0,
            "layout: foreign_tags names tag 0, a fixnum's"
        );
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`LayoutTable::with_alias`]'s refusals: a tag with bit 3 set, a
    /// fixnum's or a special's, one a kind is declared on, one aliased
    /// twice or header-aliased, and a headered kind.
    #[test]
    #[should_panic(expected = "one kind to an aliased tag, and none declared on it")]
    fn an_alias_on_a_tag_a_kind_is_declared_on_is_refused() {
        use crate::test_model::{Pair, TABLE};
        let _ = TABLE.with_alias(0b0110, Pair::KIND);
    }

    #[test]
    #[should_panic(expected = "an alias is a tag of three bits")]
    fn an_alias_with_bit_3_set_is_refused() {
        use crate::test_model::{Pair, TABLE};
        let _ = TABLE.with_alias(0b1011, Pair::KIND);
    }

    #[test]
    #[should_panic(expected = "an alias is a tag of three bits")]
    fn a_fixnums_tag_is_never_an_alias() {
        use crate::test_model::{Pair, TABLE};
        let _ = TABLE.with_alias(0b000, Pair::KIND);
    }

    #[test]
    #[should_panic(expected = "one kind to an aliased tag")]
    fn an_alias_is_taken_once() {
        use crate::test_model::{Pair, TABLE};
        let _ = TABLE
            .with_alias(0b011, Pair::KIND)
            .with_alias(0b011, Pair::KIND);
    }

    #[test]
    #[should_panic(expected = "one kind to an aliased tag")]
    fn a_header_aliased_tag_is_no_alias() {
        use crate::test_model::{Pair, TABLE};
        // The model reads `0111` as `1111` by its header (5c.3).
        let _ = TABLE.with_alias(0b0111, Pair::KIND);
    }

    /// An alias with bit 2 set (5c.4, #1055): core's VM closure keeps the
    /// transitional `110`, whose low four bits read `0110`, §5's final
    /// vector tag, while its kind is declared on `0101`. The word names the
    /// kind at its address, and a word of the same three bits with bit 3
    /// set is not the alias.
    #[test]
    fn an_alias_with_bit_2_set_names_its_headerless_kind() {
        static KINDS: [KindLayout; 2] = [
            PAIR,
            KindLayout {
                name: "Closure",
                id: KindId(1),
                tag: Tag::new(0b0101),
                header: HeaderRule::Headerless,
                fixed: 8,
                fields: &[word("code", 0, FieldRole::Value)],
                tail: None,
                never_barrier: false,
            },
        ];
        let table = LayoutTable::new("test", &KINDS).with_alias(0b0110, KindId(1));
        let word = |bits: u64| crate::Word::from_raw(0x1000 | bits);
        assert_eq!(
            table.dispatch_word(word(0b0110)),
            TagDispatch::Kind(KindId(1))
        );
        assert_eq!(
            table.dispatch_word(word(0b0101)),
            TagDispatch::Kind(KindId(1))
        );
        assert!(table.names_block_object(word(0b0110)));
        assert_eq!(table.dispatch_word(word(0b1110)), TagDispatch::Unused);
        assert_eq!(table.kind_of(Tag::new(0b0110), None), Some(KindId(1)));
        assert!(!table.names_pair(word(0b0110)));
    }

    /// [`LayoutTable::with_header_alias`] (5c.3, #1055): the model's `0111`
    /// reads as `1111` by its header, every kind on `1111` through it and
    /// no other; and its refusals: a tag with bit 2 clear or bit 3 set, a
    /// tag a kind is declared on, one aliased twice, and a headerless
    /// target.
    #[test]
    fn a_header_alias_dispatches_as_its_target() {
        use crate::test_model::{CodeDesc, Pair, TABLE, Vector};
        let aliased = Tag::new(0b0111);
        assert!(matches!(TABLE.dispatch(aliased), TagDispatch::ByHeaderType));
        for kind in TABLE.kinds() {
            let code = match kind.header {
                HeaderRule::Typed { code } => code,
                HeaderRule::Headerless => continue,
            };
            let expected = (kind.tag.bits() == 0b1111).then_some(kind.id);
            assert_eq!(
                TABLE.kind_of(aliased, Some(code)),
                expected,
                "{}",
                kind.name
            );
            assert_eq!(
                TABLE.kind_of(kind.tag, Some(code)),
                Some(kind.id),
                "{}",
                kind.name
            );
        }
        assert_eq!(
            TABLE.kind_of(aliased, Some(46)),
            Some(CodeDesc::KIND),
            "the descriptor's own code"
        );
        // Its words name block objects; a vector's tag is no alias's.
        assert!(TABLE.names_block_object(crate::Word::from_raw(0x1_0000_0007)));
        assert_eq!(TABLE.kind_of(Tag::new(0b0110), Some(1)), Some(Vector::KIND));
        assert_eq!(TABLE.kind_of(Tag::new(0b0100), None), Some(Pair::KIND));
    }

    #[test]
    #[should_panic(expected = "a header alias is a tag of three bits with bit 2 set")]
    fn a_header_alias_with_bit_2_clear_is_refused() {
        let _ = LayoutTable::EMPTY.with_header_alias(0b0011, 0b1111);
    }

    #[test]
    #[should_panic(expected = "a header alias is a tag of three bits with bit 2 set")]
    fn a_header_alias_with_bit_3_set_is_refused() {
        let _ = LayoutTable::EMPTY.with_header_alias(0b1101, 0b1111);
    }

    #[test]
    #[should_panic(expected = "a header alias names no kind of its own, and one tag")]
    fn a_header_alias_over_a_declared_tag_is_refused() {
        use crate::test_model::TABLE;
        // The vector's tag.
        let _ = TABLE.with_header_alias(0b0110, 0b1111);
    }

    #[test]
    #[should_panic(expected = "a header alias names no kind of its own, and one tag")]
    fn a_header_alias_is_taken_once() {
        use crate::test_model::TABLE;
        let _ = TABLE.with_header_alias(0b0111, 0b1111);
    }

    #[test]
    #[should_panic(expected = "a header alias reads as a headered tag")]
    fn a_header_alias_to_a_headerless_tag_is_refused() {
        let _ = LayoutTable::EMPTY.with_header_alias(0b0111, 0b0101);
    }

    #[test]
    #[should_panic(expected = "an aliased tag names a headerless kind")]
    fn an_alias_of_a_headered_kind_is_refused() {
        use crate::test_model::{TABLE, Vector};
        let _ = TABLE.with_alias(0b011, Vector::KIND);
    }

    /// The marker's fast path reads three bit sets the table makes (5b.7,
    /// #1054): the tags of a pair's shape, an alias's among them; the kinds
    /// of that shape; and the kinds with something to visit, which agree
    /// with `is_pointer_free` for every kind.
    #[test]
    fn the_table_knows_its_pairs_and_its_traced_kinds() {
        use crate::Word;
        use crate::test_model::{Bytes, Cell, Ephemeron, Pair, Str, TABLE, Vector};
        let word = |tag: u64| Word::from_raw(0x1000 | tag);
        assert!(TABLE.names_pair(word(0b0100)));
        for tag in [0b0011, 0b0110, 0b1100, 0b1111, 0b0000] {
            assert!(!TABLE.names_pair(word(tag)), "tag {tag:#06b}");
        }
        let aliased = TABLE.with_alias(0b011, Pair::KIND);
        assert!(aliased.names_pair(word(0b0011)) && aliased.names_pair(word(0b0100)));
        assert!(TABLE.is_pair(Pair::KIND));
        for kind in [Vector::KIND, Cell::KIND, Ephemeron::KIND, Str::KIND] {
            assert!(!TABLE.is_pair(kind), "{kind:?}");
        }
        for (i, kind) in TABLE.kinds.iter().enumerate() {
            assert_eq!(
                TABLE.is_traced(KindId::new(i as u8)),
                !kind.is_pointer_free(),
                "{}",
                kind.name
            );
        }
        assert!(!TABLE.is_traced(Bytes::KIND) && TABLE.is_traced(Pair::KIND));
        // And each ephemeron kind's three words, for that kind alone.
        for kind in TABLE.kinds {
            let offsets = TABLE.ephemeron_offsets(kind.id);
            assert_eq!(offsets, kind.ephemeron_offsets(), "{}", kind.name);
            assert_eq!(offsets.is_some(), kind.id == Ephemeron::KIND);
        }
        assert_eq!(TABLE.ephemeron_offsets(Ephemeron::KIND), Some((8, 16, 24)));
    }

    /// The plain kinds are the headered ones with no tail and no word the
    /// collector visits but values (5c.8, #1055): their granules and value
    /// words, found by a tag and a type code as `kind_of` finds a kind.
    #[test]
    fn the_table_knows_its_plain_kinds() {
        use crate::test_model::{Cell, Flonum, Name, TABLE};
        let plain: Vec<_> = TABLE
            .kinds
            .iter()
            .filter(|kind| TABLE.plain(kind.id).granules != 0)
            .map(|kind| {
                let plain = TABLE.plain(kind.id);
                (kind.id, plain.granules, plain.values)
            })
            .collect();
        let expected = [
            (Flonum::KIND, 1, 0),
            (Cell::KIND, 1, 0b10),
            (Name::KIND, 1, 0),
        ];
        assert_eq!(plain, expected);
        for tag in 0..16 {
            for code in 0..=255 {
                let kind = (tag & 0b100 != 0)
                    .then(|| TABLE.kind_of(Tag::new(tag), Some(code)))
                    .flatten()
                    .filter(|&kind| TABLE.plain(kind).granules != 0);
                assert_eq!(
                    TABLE.plain_of(tag, code).map(|(kind, _)| kind),
                    kind,
                    "tag {tag:#06b}, code {code}"
                );
            }
        }
    }

    /// The `alias_tags:` clause builds the table `with_alias` does.
    #[test]
    fn the_alias_clause_aliases_the_table() {
        mod aliased {
            crate::declare_layouts! {
                pub model Aliased;
                pub table ALIASED;
                alias_tags: 0b011 => P;
                kind P = 0 {
                    tag: 0b0100,
                    fields { car: value, cdr: value }
                }
            }
            // SAFETY: test-only; one kind of two values, no foreign tag.
            unsafe impl crate::LayoutPromise for Aliased {}
        }
        let word = crate::Word::from_raw(0x1000 | 0b011);
        assert_eq!(
            aliased::ALIASED.dispatch_word(word),
            TagDispatch::Kind(aliased::P::KIND)
        );
        assert!(<aliased::Aliased as ObjectModel>::is_reference(word));
        assert!(!aliased::ALIASED.names_block_object(crate::Word::from_raw(0x1000 | 0b010)));
    }

    /// The `hosts:` clause names the model's table (Q-W1 (b) on #1053).
    #[test]
    fn the_hosts_clause_names_the_models_table() {
        use crate::test_model::{TestHosts, TestModel};
        use std::any::TypeId;
        assert_eq!(
            TypeId::of::<<TestModel as ObjectModel>::Hosts>(),
            TypeId::of::<TestHosts>()
        );
    }

    const fn word(name: &'static str, index: u16, role: FieldRole) -> FieldLayout {
        FieldLayout {
            name,
            offset: 8 * index,
            role,
        }
    }

    const PAIR: KindLayout = KindLayout {
        name: "Pair",
        id: KindId(0),
        tag: Tag::new(0b0100),
        header: HeaderRule::Headerless,
        fixed: 16,
        fields: &[
            word("car", 0, FieldRole::Value),
            word("cdr", 1, FieldRole::Value),
        ],
        tail: None,
        never_barrier: false,
    };

    const VECTOR: KindLayout = KindLayout {
        name: "Vector",
        id: KindId(1),
        tag: Tag::new(0b0110),
        header: HeaderRule::Typed { code: 1 },
        fixed: 8,
        fields: &[word("header", 0, FieldRole::Header)],
        tail: Some(Tail {
            offset: 8,
            unit: 8,
            role: TailRole::Values,
            length: TailLength::Header,
        }),
        never_barrier: false,
    };

    const STRING: KindLayout = KindLayout {
        name: "Str",
        id: KindId(2),
        tag: Tag::new(0b1100),
        header: HeaderRule::Typed { code: 3 },
        fixed: 8,
        fields: &[word("header", 0, FieldRole::Header)],
        tail: Some(Tail {
            offset: 8,
            unit: 4,
            role: TailRole::Units,
            length: TailLength::Header,
        }),
        never_barrier: false,
    };

    const BYTES: KindLayout = KindLayout {
        name: "Bytes",
        id: KindId(3),
        tag: Tag::new(0b1110),
        header: HeaderRule::Typed { code: 4 },
        fixed: 8,
        fields: &[word("header", 0, FieldRole::Header)],
        tail: Some(Tail {
            offset: 8,
            unit: 1,
            role: TailRole::Units,
            length: TailLength::Header,
        }),
        never_barrier: false,
    };

    const FLONUM: KindLayout = KindLayout {
        name: "Flonum",
        id: KindId(4),
        tag: Tag::new(0b1111),
        header: HeaderRule::Typed { code: 33 },
        fixed: 16,
        fields: &[
            word("header", 0, FieldRole::Header),
            word("bits", 1, FieldRole::Raw),
        ],
        tail: None,
        never_barrier: false,
    };

    const IDENTIFIER: KindLayout = KindLayout {
        name: "Identifier",
        id: KindId(5),
        tag: Tag::new(0b1111),
        header: HeaderRule::Typed { code: 34 },
        fixed: 24,
        fields: &[
            word("header", 0, FieldRole::Header),
            word("symbol", 1, FieldRole::Value),
            word("source", 2, FieldRole::Fixnum),
        ],
        tail: None,
        never_barrier: false,
    };

    const EPHEMERON: KindLayout = KindLayout {
        name: "Ephemeron",
        id: KindId(6),
        tag: Tag::new(0b1111),
        header: HeaderRule::Typed { code: 35 },
        fixed: 32,
        fields: &[
            word("header", 0, FieldRole::Header),
            word("key", 1, FieldRole::EphemeronKey),
            word("datum", 2, FieldRole::EphemeronDatum),
            word("link", 3, FieldRole::Link),
        ],
        tail: None,
        never_barrier: false,
    };

    const CODE: KindLayout = KindLayout {
        name: "CodeDesc",
        id: KindId(7),
        tag: Tag::new(0b1111),
        header: HeaderRule::Typed { code: 36 },
        fixed: 24,
        fields: &[
            word("header", 0, FieldRole::Header),
            word("entry", 1, FieldRole::Raw),
            word("meta", 2, FieldRole::Fixnum),
        ],
        tail: Some(Tail {
            offset: 24,
            unit: 8,
            role: TailRole::Values,
            length: TailLength::Header,
        }),
        never_barrier: true,
    };

    /// Not in the table: a `1111` kind with a tail, for the tail's rules.
    const BIGNUM: KindLayout = KindLayout {
        name: "Bignum",
        id: KindId(9),
        tag: Tag::new(0b1111),
        header: HeaderRule::Typed { code: 40 },
        fixed: 8,
        fields: &[word("header", 0, FieldRole::Header)],
        tail: Some(Tail {
            offset: 8,
            unit: 8,
            role: TailRole::Units,
            length: TailLength::Header,
        }),
        never_barrier: false,
    };

    const HOST: KindLayout = KindLayout {
        name: "HostHandle",
        id: KindId(8),
        tag: Tag::new(0b1111),
        header: HeaderRule::Typed { code: 37 },
        fixed: 16,
        fields: &[
            word("header", 0, FieldRole::Header),
            word("id", 1, FieldRole::Host),
        ],
        tail: None,
        never_barrier: false,
    };

    const KINDS: &[KindLayout] = &[
        PAIR, VECTOR, STRING, BYTES, FLONUM, IDENTIFIER, EPHEMERON, CODE, HOST,
    ];
    const TABLE: LayoutTable = LayoutTable::new("test", KINDS);

    /// The table of the pair and `$kind`, made at run time, so that a
    /// broken rule panics in the test rather than in the build. The kinds
    /// are a `static`, which a leaked allocation would not be: Miri's leak
    /// check reports one.
    macro_rules! with_pair {
        ($kind:expr) => {{
            static KINDS: [KindLayout; 2] = [
                PAIR,
                KindLayout {
                    id: KindId(1),
                    ..$kind
                },
            ];
            LayoutTable::new("test", &KINDS)
        }};
    }

    /// `N` flonum-like kinds, with type codes 0 to `N - 1`.
    const fn boxes<const N: usize>() -> [KindLayout; N] {
        let mut kinds = [FLONUM; N];
        let mut i = 0;
        while i < N {
            kinds[i] = KindLayout {
                id: KindId(i as u8),
                header: HeaderRule::Typed { code: i as u8 },
                ..FLONUM
            };
            i += 1;
        }
        kinds
    }

    #[test]
    fn the_tags_with_a_header_are_the_vector_s_and_11xx() {
        let headered: Vec<u8> = (0..16)
            .filter(|bits| bits & 0b0100 != 0)
            .filter(|&bits| Tag::new(bits).is_headered())
            .collect();
        assert_eq!(headered, [0b0110, 0b1100, 0b1101, 0b1110, 0b1111]);
        let pointer_free: Vec<u8> = (0..16)
            .filter(|bits| bits & 0b0100 != 0)
            .filter(|&bits| Tag::new(bits).is_pointer_free())
            .collect();
        assert_eq!(pointer_free, [0b1100, 0b1101, 0b1110]);
    }

    #[test]
    #[should_panic(expected = "bit 2 set")]
    fn a_tag_without_the_heap_bit_is_refused() {
        let _ = Tag::new(0b0011);
    }

    #[test]
    #[should_panic(expected = "four bits")]
    fn a_tag_past_four_bits_is_refused() {
        let _ = Tag::new(0b1_0100);
    }

    #[test]
    fn a_kind_is_found_by_its_tag_and_header_type() {
        assert_eq!(
            TABLE.dispatch(Tag::new(0b0100)),
            TagDispatch::Kind(KindId(0))
        );
        assert_eq!(TABLE.dispatch(Tag::new(0b0101)), TagDispatch::Unused);
        assert_eq!(TABLE.dispatch(Tag::new(0b1111)), TagDispatch::ByHeaderType);
        for kind in KINDS {
            let code = match kind.header {
                HeaderRule::Headerless => None,
                HeaderRule::Typed { code } => Some(code),
            };
            assert_eq!(
                TABLE.kind_of(kind.tag, code),
                Some(kind.id),
                "{}",
                kind.name
            );
            assert_eq!(TABLE.kind(kind.id), kind);
        }
        // A type code of another tag's kind, an unknown code, and a
        // headerless tag asked with a code, name nothing.
        assert_eq!(TABLE.kind_of(Tag::new(0b1111), Some(1)), None);
        assert_eq!(TABLE.kind_of(Tag::new(0b1111), Some(200)), None);
        assert_eq!(TABLE.kind_of(Tag::new(0b0100), Some(1)), None);
        assert_eq!(TABLE.kind_of(Tag::new(0b0110), None), None);
        assert_eq!(LayoutTable::EMPTY.kind_of(Tag::new(0b0100), None), None);
    }

    #[test]
    fn sizes_round_up_to_the_granule() {
        assert_eq!(PAIR.size_for(0), Some(16));
        assert_eq!(IDENTIFIER.size_for(0), Some(32));
        assert_eq!(EPHEMERON.size_for(0), Some(32));
        assert_eq!(VECTOR.size_for(0), Some(16));
        assert_eq!(VECTOR.size_for(1), Some(16));
        assert_eq!(VECTOR.size_for(3), Some(32));
        assert_eq!(STRING.size_for(2), Some(16));
        assert_eq!(STRING.size_for(3), Some(32));
        assert_eq!(BYTES.size_for(9), Some(32));
        assert_eq!(CODE.size_for(2), Some(48));
        // No tail to have a length, and lengths past a header's.
        assert_eq!(PAIR.size_for(1), None);
        assert_eq!(
            BYTES.size_for(MAX_HEADER_LENGTH as usize),
            Some((MAX_HEADER_LENGTH as usize + 8 + 15) & !15)
        );
        assert_eq!(BYTES.size_for(MAX_HEADER_LENGTH as usize + 1), None);
        assert_eq!(BYTES.size_for(usize::MAX), None);
        assert_eq!(
            VECTOR.size_for(MAX_HEADER_LENGTH as usize),
            Some(1 << 51) // the header and 2^48 − 1 words
        );
    }

    #[test]
    fn a_header_holds_its_length_or_payload_and_type_code() {
        assert_eq!(PAIR.header_word(0), None);
        assert_eq!(
            VECTOR.header_word(3).map(crate::Word::raw),
            Some(3 << 16 | 1 << 8 | 0x81)
        );
        assert_eq!(
            VECTOR.header_word(MAX_HEADER_LENGTH).map(crate::Word::raw),
            Some(MAX_HEADER_LENGTH << 16 | 1 << 8 | 0x81)
        );
        assert_eq!(VECTOR.header_word(MAX_HEADER_LENGTH + 1), None);
        // An identifier's scope-set id, in a kind with no tail: its size
        // does not read it.
        assert_eq!(
            IDENTIFIER.header_word(77).map(crate::Word::raw),
            Some(77 << 16 | 34 << 8 | 0x81)
        );
    }

    #[test]
    fn displacements_are_section_5_s_loads() {
        let at = |kind: &KindLayout, i: usize| kind.fields[i].displacement(kind.tag);
        assert_eq!((at(&PAIR, 0), at(&PAIR, 1)), (-4, 4));
        // Word k of a `1111` object at `w − 15 + 8k`.
        for (k, field) in IDENTIFIER.fields.iter().enumerate() {
            assert_eq!(field.displacement(IDENTIFIER.tag), 8 * k as i32 - 15);
        }
        // A vector's element 0, and a string's and a bytevector's unit 0,
        // just past the header.
        let tail = |kind: &KindLayout| kind.tail.unwrap().offset as i32 - kind.tag.bits() as i32;
        assert_eq!(tail(&VECTOR), 2);
        assert_eq!(tail(&STRING), -4);
        assert_eq!(tail(&BYTES), -6);
    }

    #[test]
    fn pointer_freedom_is_read_from_the_roles() {
        let free: Vec<&str> = KINDS
            .iter()
            .filter(|kind| kind.is_pointer_free())
            .map(|kind| kind.name)
            .collect();
        assert_eq!(free, ["Str", "Bytes", "Flonum"]);
        // A host id is no value, but the collector visits it.
        assert!(!HOST.holds_values() && !HOST.is_pointer_free());
    }

    #[test]
    fn a_table_holds_up_to_255_kinds() {
        static KINDS: [KindLayout; 255] = boxes();
        let table = LayoutTable::new("test", &KINDS);
        assert_eq!(
            table.kind_of(Tag::new(0b1111), Some(254)),
            Some(KindId(254))
        );
        assert_eq!(table.kind_of(Tag::new(0b1111), Some(255)), None);
    }

    #[test]
    #[should_panic(expected = "at most 255 kinds")]
    fn a_table_of_256_kinds_is_refused() {
        static KINDS: [KindLayout; 256] = boxes();
        let _ = LayoutTable::new("test", &KINDS);
    }

    #[test]
    #[should_panic(expected = "a kind's id is its index")]
    fn an_id_out_of_place_is_refused() {
        static KINDS: [KindLayout; 1] = [KindLayout {
            id: KindId(1),
            ..PAIR
        }];
        let _ = LayoutTable::new("test", &KINDS);
    }

    #[test]
    #[should_panic(expected = "a headered kind takes a headered tag")]
    fn a_headerless_kind_on_a_headered_tag_is_refused() {
        let _ = with_pair!(KindLayout {
            tag: Tag::new(0b1111),
            ..PAIR
        });
    }

    #[test]
    #[should_panic(expected = "a headered kind takes a headered tag")]
    fn a_headered_kind_on_a_headerless_tag_is_refused() {
        let _ = with_pair!(KindLayout {
            tag: Tag::new(0b0111),
            ..FLONUM
        });
    }

    #[test]
    #[should_panic(expected = "one headerless kind to a tag")]
    fn two_headerless_kinds_on_a_tag_are_refused() {
        let _ = with_pair!(PAIR);
    }

    #[test]
    #[should_panic(expected = "one kind to a header type code")]
    fn a_type_code_used_twice_is_refused() {
        static KINDS: [KindLayout; 2] = [
            KindLayout {
                id: KindId(0),
                ..FLONUM
            },
            KindLayout {
                id: KindId(1),
                ..FLONUM
            },
        ];
        let _ = LayoutTable::new("test", &KINDS);
    }

    #[test]
    fn a_vector_type_code_of_31_is_taken() {
        let table = with_pair!(KindLayout {
            header: HeaderRule::Typed { code: 31 },
            ..VECTOR
        });
        assert_eq!(table.kind_of(Tag::new(0b0110), Some(31)), Some(KindId(1)));
    }

    #[test]
    #[should_panic(expected = "below 32")]
    fn a_vector_type_code_of_32_is_refused() {
        let _ = with_pair!(KindLayout {
            header: HeaderRule::Typed { code: 32 },
            ..VECTOR
        });
    }

    #[test]
    #[should_panic(expected = "a raw word only in a kind with no value")]
    fn a_raw_word_beside_a_value_is_refused() {
        let _ = with_pair!(KindLayout {
            fixed: 24,
            fields: &[
                word("header", 0, FieldRole::Header),
                word("entry", 1, FieldRole::Raw),
                word("value", 2, FieldRole::Value),
            ],
            tail: None,
            never_barrier: false,
            ..CODE
        });
    }

    #[test]
    #[should_panic(expected = "a raw tail only in a kind with no value")]
    fn a_raw_tail_beside_a_value_is_refused() {
        let _ = with_pair!(KindLayout {
            fixed: 24,
            fields: &[
                word("header", 0, FieldRole::Header),
                word("a", 1, FieldRole::Value),
                word("b", 2, FieldRole::Value),
            ],
            tail: Some(Tail {
                offset: 24,
                unit: 1,
                role: TailRole::Units,
                length: TailLength::Header,
            }),
            ..FLONUM
        });
    }

    #[test]
    fn raw_words_beside_values_in_a_kind_never_barriered_are_taken() {
        assert!(CODE.holds_values() && CODE.never_barrier);
        assert_eq!(TABLE.kind(KindId(7)), &CODE);
        let table = with_pair!(KindLayout {
            tail: Some(Tail {
                offset: 24,
                unit: 1,
                role: TailRole::Units,
                length: TailLength::Header,
            }),
            fields: &[
                word("header", 0, FieldRole::Header),
                word("entry", 1, FieldRole::Raw),
                word("value", 2, FieldRole::Value),
            ],
            ..CODE
        });
        assert_eq!(table.kinds().len(), 2);
    }

    #[test]
    #[should_panic(expected = "a kind on a pointer-free tag is pointer-free")]
    fn a_value_on_a_pointer_free_tag_is_refused() {
        let _ = with_pair!(KindLayout {
            tail: Some(Tail {
                offset: 8,
                unit: 8,
                role: TailRole::Values,
                length: TailLength::Header,
            }),
            ..STRING
        });
    }

    #[test]
    #[should_panic(expected = "exactly one key, one datum and one link")]
    fn an_ephemeron_without_its_link_is_refused() {
        let _ = with_pair!(KindLayout {
            fields: &[
                word("header", 0, FieldRole::Header),
                word("key", 1, FieldRole::EphemeronKey),
                word("datum", 2, FieldRole::EphemeronDatum),
                word("other", 3, FieldRole::Fixnum),
            ],
            ..EPHEMERON
        });
    }

    #[test]
    #[should_panic(expected = "exactly one key, one datum and one link")]
    fn an_ephemeron_with_two_keys_is_refused() {
        let _ = with_pair!(KindLayout {
            fixed: 40,
            fields: &[
                word("header", 0, FieldRole::Header),
                word("key", 1, FieldRole::EphemeronKey),
                word("datum", 2, FieldRole::EphemeronDatum),
                word("link", 3, FieldRole::Link),
                word("key2", 4, FieldRole::EphemeronKey),
            ],
            ..EPHEMERON
        });
    }

    #[test]
    #[should_panic(expected = "word 0 is its header")]
    fn a_headered_kind_without_its_header_word_is_refused() {
        let _ = with_pair!(KindLayout {
            fields: &[
                word("value", 0, FieldRole::Fixnum),
                word("bits", 1, FieldRole::Raw),
            ],
            ..FLONUM
        });
    }

    #[test]
    #[should_panic(expected = "no other word is a header")]
    fn a_second_header_word_is_refused() {
        let _ = with_pair!(KindLayout {
            fields: &[
                word("header", 0, FieldRole::Header),
                word("again", 1, FieldRole::Header),
            ],
            ..FLONUM
        });
    }

    #[test]
    #[should_panic(expected = "at least one word")]
    fn a_headered_kind_of_no_words_is_refused() {
        let _ = with_pair!(KindLayout {
            fixed: 0,
            fields: &[],
            tail: Some(Tail {
                offset: 0,
                unit: 8,
                role: TailRole::Values,
                length: TailLength::Header,
            }),
            ..VECTOR
        });
    }

    #[test]
    #[should_panic(expected = "at least one word")]
    fn a_headerless_kind_of_no_words_is_refused() {
        let _ = with_pair!(KindLayout {
            tag: Tag::new(0b0111),
            fixed: 0,
            fields: &[],
            ..PAIR
        });
    }

    #[test]
    #[should_panic(expected = "consecutive words")]
    fn a_field_out_of_order_is_refused() {
        let _ = with_pair!(KindLayout {
            fields: &[
                word("cdr", 1, FieldRole::Value),
                word("car", 0, FieldRole::Value),
            ],
            tag: Tag::new(0b0101),
            ..PAIR
        });
    }

    #[test]
    #[should_panic(expected = "fixed words are its fields")]
    fn fixed_words_with_no_field_are_refused() {
        let _ = with_pair!(KindLayout {
            fixed: 24,
            tag: Tag::new(0b0101),
            ..PAIR
        });
    }

    #[test]
    #[should_panic(expected = "a tail starts at the end of the fixed words")]
    fn a_tail_inside_the_fixed_words_is_refused() {
        let _ = with_pair!(KindLayout {
            tail: Some(Tail {
                offset: 0,
                unit: 8,
                role: TailRole::Values,
                length: TailLength::Header,
            }),
            ..VECTOR
        });
    }

    #[test]
    #[should_panic(expected = "a tail's unit is 1, 2, 4 or 8 bytes")]
    fn a_tail_of_three_byte_units_is_refused() {
        let _ = with_pair!(KindLayout {
            tail: Some(Tail {
                offset: 8,
                unit: 3,
                role: TailRole::Units,
                length: TailLength::Header,
            }),
            ..BIGNUM
        });
    }

    #[test]
    #[should_panic(expected = "a word to a unit")]
    fn a_tail_of_values_narrower_than_a_word_is_refused() {
        let _ = with_pair!(KindLayout {
            tail: Some(Tail {
                offset: 8,
                unit: 4,
                role: TailRole::Values,
                length: TailLength::Header,
            }),
            ..BIGNUM
        });
    }

    #[test]
    #[should_panic(expected = "the tail section 5 loads")]
    fn a_vector_with_a_fixed_word_past_its_header_is_refused() {
        let _ = with_pair!(KindLayout {
            fixed: 16,
            fields: &[
                word("header", 0, FieldRole::Header),
                word("extra", 1, FieldRole::Value),
            ],
            tail: Some(Tail {
                offset: 16,
                unit: 8,
                role: TailRole::Values,
                length: TailLength::Header,
            }),
            ..VECTOR
        });
    }

    #[test]
    #[should_panic(expected = "the tail section 5 loads")]
    fn a_string_of_bytes_is_refused() {
        let _ = with_pair!(KindLayout {
            tail: Some(Tail {
                offset: 8,
                unit: 1,
                role: TailRole::Units,
                length: TailLength::Header,
            }),
            ..STRING
        });
    }

    #[test]
    #[should_panic(expected = "the tail section 5 loads")]
    fn a_bytevector_without_a_tail_is_refused() {
        let _ = with_pair!(KindLayout {
            tail: None,
            ..BYTES
        });
    }

    #[test]
    #[should_panic(expected = "a tail's length is in its header, or, in a headerless kind")]
    fn a_header_length_without_a_header_is_refused() {
        let _ = with_pair!(KindLayout {
            tag: Tag::new(0b0111),
            tail: Some(Tail {
                offset: 16,
                unit: 8,
                role: TailRole::Values,
                length: TailLength::Header,
            }),
            ..PAIR
        });
    }

    /// The tail [`CLOSURE`] has: values, counted by bits `shift` to
    /// `shift + width` of the word at byte `offset` of a kind-`of` referent.
    const fn counted(of: u8, offset: u16, shift: u8, width: u8) -> Option<Tail> {
        Some(Tail {
            offset: 8,
            unit: 8,
            role: TailRole::Values,
            length: TailLength::Referent(ReferentLength {
                of: KindId(of),
                offset,
                shift,
                width,
            }),
        })
    }

    /// A headerless kind sized by its word 0's referent, [`CODE`] at index 2,
    /// its `meta`'s fixnum bits 0 to 16 (5c.4, #1055): §6's VM closure.
    const CLOSURE: KindLayout = KindLayout {
        name: "Closure",
        id: KindId(1),
        tag: Tag::new(0b0101),
        header: HeaderRule::Headerless,
        fixed: 8,
        fields: &[word("code", 0, FieldRole::Value)],
        tail: counted(2, 16, 3, 16),
        never_barrier: false,
    };

    /// The table of [`PAIR`], `closure` and `code`, with ids 0, 1 and 2,
    /// `code` [`CODE`] where it is left out.
    macro_rules! with_code {
        ($closure:expr) => {
            with_code!($closure, CODE)
        };
        ($closure:expr, $code:expr) => {{
            static KINDS: [KindLayout; 3] = [
                PAIR,
                KindLayout {
                    id: KindId(1),
                    ..$closure
                },
                KindLayout {
                    id: KindId(2),
                    ..$code
                },
            ];
            LayoutTable::new("test", &KINDS)
        }};
    }

    /// A length in the referent (5c.4, #1055): a headerless kind with a
    /// tail, its length read from its referent's word, which the kind holds
    /// as data the collector reads.
    #[test]
    fn a_headerless_kind_takes_its_length_from_its_referent() {
        let table = with_code!(CLOSURE);
        let closure = table.kind(KindId(1));
        assert_eq!(closure.header, HeaderRule::Headerless);
        let Some(Tail {
            length: TailLength::Referent(rule),
            ..
        }) = closure.tail
        else {
            panic!("{closure:?}");
        };
        assert_eq!((rule.of, rule.offset), (KindId(2), 16));
        // Its referent's fixnum 5 holds 5; bits past the width are not the
        // length's.
        let fixnum = |n: u64| crate::Word::from_raw(n << 3);
        assert_eq!(rule.length_in(fixnum(5)), 5);
        assert_eq!(rule.length_in(fixnum(5 | 1 << 16)), 5);
        // The descriptor reference and the free variables, rounded up.
        assert_eq!(closure.size_for(0), Some(16));
        assert_eq!(closure.size_for(1), Some(16));
        assert_eq!(closure.size_for(2), Some(32));
        assert!(closure.holds_values() && !closure.is_two_values());
        assert!(table.is_traced(KindId(1)) && !table.is_pair(KindId(1)));
        assert_eq!(
            table.dispatch(Tag::new(0b0101)),
            TagDispatch::Kind(KindId(1))
        );
    }

    #[test]
    #[should_panic(expected = "a headered kind's tail length is in its header")]
    fn a_length_in_the_referent_of_a_headered_kind_is_refused() {
        let _ = with_code!(KindLayout {
            tail: counted(2, 16, 3, 16),
            ..VECTOR
        });
    }

    #[test]
    #[should_panic(expected = "a length in the referent sizes a tail of values")]
    fn a_length_in_the_referent_of_units_is_refused() {
        let _ = with_code!(KindLayout {
            tail: Some(Tail {
                role: TailRole::Units,
                ..counted(2, 16, 3, 16).unwrap()
            }),
            ..CLOSURE
        });
    }

    #[test]
    #[should_panic(expected = "needs word 0 a value")]
    fn a_length_in_the_referent_with_word_0_a_fixnum_is_refused() {
        let _ = with_code!(KindLayout {
            fields: &[word("code", 0, FieldRole::Fixnum)],
            ..CLOSURE
        });
    }

    #[test]
    #[should_panic(expected = "1 to 48 bits")]
    fn a_length_of_no_bits_is_refused() {
        let _ = with_code!(KindLayout {
            tail: counted(2, 16, 3, 0),
            ..CLOSURE
        });
    }

    #[test]
    #[should_panic(expected = "1 to 48 bits")]
    fn a_length_wider_than_a_headers_is_refused() {
        let _ = with_code!(KindLayout {
            tail: counted(2, 16, 3, 49),
            ..CLOSURE
        });
    }

    #[test]
    #[should_panic(expected = "bits of one word")]
    fn a_length_past_its_word_is_refused() {
        let _ = with_code!(KindLayout {
            tail: counted(2, 16, 20, 48),
            ..CLOSURE
        });
    }

    #[test]
    #[should_panic(expected = "names a kind of the table")]
    fn a_length_in_no_kind_is_refused() {
        let _ = with_code!(KindLayout {
            tail: counted(3, 16, 3, 16),
            ..CLOSURE
        });
    }

    #[test]
    #[should_panic(expected = "a headered kind, never barriered")]
    fn a_length_in_a_headerless_referent_is_refused() {
        let _ = with_code!(KindLayout {
            tail: counted(0, 8, 3, 16),
            ..CLOSURE
        });
    }

    #[test]
    #[should_panic(expected = "a headered kind, never barriered")]
    fn a_length_in_a_barriered_referent_is_refused() {
        // A cell of a fixnum, which its barrier lets a store rewrite.
        let _ = with_code!(
            KindLayout {
                tail: counted(2, 8, 3, 16),
                ..CLOSURE
            },
            KindLayout {
                fixed: 16,
                fields: &[
                    word("header", 0, FieldRole::Header),
                    word("meta", 1, FieldRole::Fixnum),
                ],
                tail: None,
                never_barrier: false,
                ..CODE
            }
        );
    }

    #[test]
    #[should_panic(expected = "one of its referent's fixed words")]
    fn a_length_past_its_referents_fixed_words_is_refused() {
        let _ = with_code!(KindLayout {
            tail: counted(2, 24, 3, 16),
            ..CLOSURE
        });
    }

    #[test]
    #[should_panic(expected = "one of its referent's fixed words")]
    fn a_length_between_two_words_is_refused() {
        let _ = with_code!(KindLayout {
            tail: counted(2, 12, 3, 16),
            ..CLOSURE
        });
    }

    #[test]
    #[should_panic(expected = "a fixnum or raw field of its referent")]
    fn a_length_in_its_referents_header_is_refused() {
        let _ = with_code!(KindLayout {
            tail: counted(2, 0, 16, 16),
            ..CLOSURE
        });
    }

    mod declared {
        crate::declare_layouts! {
            pub model Model;
            pub table TABLE;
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
                header: 3,
                fields {},
                tail: units(u32)
            }
            kind Ephemeron = 3 {
                tag: 0b1111,
                header: 35,
                fields { key: key, datum: datum, link: link }
            }
            kind HostHandle = 4 {
                tag: 0b1111,
                header: 36,
                fields { id: host, }
            }
            kind CodeDesc = 5 {
                tag: 0b1111,
                header: 37,
                never_barrier: true,
                fields { entry: raw(*const ()), meta: fixnum },
                tail: values,
            }
            kind Closure = 6 {
                tag: 0b0101,
                fields { code: value },
                tail: values,
                length: bits 35..59 of CodeDesc.meta,
            }
        }
        // SAFETY: no field declared fixnum, host or link holds a reference, no kind
        // is written after its initialization unless it has a barrier, no tag
        // names a foreign object but those `foreign_tags:` names, and a
        // descriptor's `meta` is written only as it is made, a closure's word 0
        // only as it is made.
        unsafe impl crate::LayoutPromise for Model {}
    }

    /// A `length:` clause (5c.4, #1055): the referent's kind, the word's
    /// offset by the compiler, and the bits, as the clause names them.
    #[test]
    fn a_declared_length_reads_its_referents_word() {
        use declared::*;
        assert_eq!(
            Closure::LAYOUT.tail,
            Some(Tail {
                offset: 8,
                unit: 8,
                role: TailRole::Values,
                length: TailLength::Referent(ReferentLength {
                    of: CodeDesc::KIND,
                    offset: core::mem::offset_of!(CodeDesc, meta) as u16,
                    shift: 35,
                    width: 24,
                }),
            })
        );
        assert_eq!(Closure::LAYOUT.header, HeaderRule::Headerless);
        assert_eq!(core::mem::size_of::<Closure>(), 8);
    }

    #[test]
    fn a_declared_kind_has_the_compiler_s_offsets() {
        use core::mem::{offset_of, size_of};
        use declared::*;
        let fields = |kind: &KindLayout| -> Vec<(&str, u16, FieldRole)> {
            kind.fields
                .iter()
                .map(|field| (field.name, field.offset, field.role))
                .collect()
        };
        assert_eq!(size_of::<Pair>(), 16);
        assert_eq!(
            fields(&Pair::LAYOUT),
            [("car", 0, FieldRole::Value), ("cdr", 8, FieldRole::Value)]
        );
        assert_eq!(
            fields(&CodeDesc::LAYOUT),
            [
                ("header", 0, FieldRole::Header),
                ("entry", 8, FieldRole::Raw),
                ("meta", 16, FieldRole::Fixnum),
            ]
        );
        assert_eq!(offset_of!(CodeDesc, meta), 16);
        assert_eq!(Pair::LAYOUT.header, HeaderRule::Headerless);
        assert_eq!(Pair::LAYOUT.size_for(0), Some(16));
        // The header is word 0 of a headered kind's structure.
        assert_eq!(Ephemeron::LAYOUT.fixed, 32);
        assert_eq!(
            fields(&Ephemeron::LAYOUT),
            [
                ("header", 0, FieldRole::Header),
                ("key", 8, FieldRole::EphemeronKey),
                ("datum", 16, FieldRole::EphemeronDatum),
                ("link", 24, FieldRole::Link),
            ]
        );
        assert_eq!(Ephemeron::LAYOUT.header, HeaderRule::Typed { code: 35 });
    }

    #[test]
    fn a_declared_tail_follows_the_structure() {
        use declared::*;
        assert_eq!(
            Vector::LAYOUT.tail,
            Some(Tail {
                offset: 8,
                unit: 8,
                role: TailRole::Values,
                length: TailLength::Header,
            })
        );
        assert_eq!(
            Str::LAYOUT.tail,
            Some(Tail {
                offset: 8,
                unit: 4,
                role: TailRole::Units,
                length: TailLength::Header,
            })
        );
        assert_eq!(Str::LAYOUT.size_for(3), Some(32));
        assert_eq!(CodeDesc::LAYOUT.tail.unwrap().offset, 24);
        assert_eq!(Pair::LAYOUT.tail, None);
    }

    #[test]
    fn a_declared_model_names_its_checked_table() {
        use declared::*;
        let table = <Model as ObjectModel>::LAYOUT;
        // By value: two references to a `const` need not share an address,
        // and under Miri they do not.
        assert_eq!(*table, TABLE);
        assert_eq!(table.name(), "Model");
        let names: Vec<&str> = table.kinds().iter().map(|kind| kind.name).collect();
        assert_eq!(
            names,
            [
                "Pair",
                "Vector",
                "Str",
                "Ephemeron",
                "HostHandle",
                "CodeDesc",
                "Closure"
            ]
        );
        for (i, kind) in table.kinds().iter().enumerate() {
            assert_eq!(kind.id.index(), i);
        }
        assert_eq!(CodeDesc::KIND, KindId::new(5));
        const { assert!(CodeDesc::LAYOUT.never_barrier && !Ephemeron::LAYOUT.never_barrier) };
        assert_eq!(CodeDesc::LAYOUT.fields[1].role, FieldRole::Raw);
        assert_eq!(HostHandle::LAYOUT.fields[1].role, FieldRole::Host);
        assert!(!HostHandle::LAYOUT.is_pointer_free());
        assert_eq!(
            table.kind_of(Tag::new(0b1111), Some(37)),
            Some(CodeDesc::KIND)
        );
        assert_eq!(table.kind_of(Tag::new(0b0100), None), Some(Pair::KIND));
    }
}
