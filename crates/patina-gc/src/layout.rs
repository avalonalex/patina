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
//!   `1111`), whose first word is its header;
//! - one headerless kind to a tag, one kind to a type code, and a type code
//!   below 32 on the vector tag;
//! - a raw word only in a kind the barrier never logs: one with no value in
//!   it, or one marked never barriered (§6, Invariant W);
//! - an ephemeron has exactly one key, one datum and one link;
//! - a tail only after a header, which holds its length.
//!
//! Nothing here reads or writes the heap: the data alone. `declare_layouts!`
//! makes a table from Rust structures, so that a field's offset is the
//! compiler's (the next PR of 5a.4); the collector's methods on an
//! `ObjectModel` (`size`, `trace`, `verify`) come with 5a.6 and 5a.9.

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
    /// Word 0 is the first field (a pair's car, a procedure's descriptor).
    Headerless,
    /// Word 0 is a header, `length << 16 | code << 8 | 0x81` (§5's
    /// immediates, §6).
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
    /// slot visitor's host entry, never traced as a value.
    Host,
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
    pub const fn from_word(&self, tag: Tag) -> i32 {
        self.offset as i32 - tag.0 as i32
    }
}

/// What a kind's tail holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TailRole {
    /// Values, a word each (a vector's elements, a continuation's words).
    Values,
    /// Units the collector never reads (a string's UTF-32 units, a
    /// bytevector's bytes): the kind is pointer-free if its fields are.
    Units,
}

/// The repeated part after a kind's fixed words, as long as its header
/// says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tail {
    /// Its offset in bytes from the object's address: the end of the fixed
    /// words.
    pub offset: u16,
    /// A unit's size in bytes: 1, 2, 4 or 8, and 8 for values.
    pub unit: u8,
    /// What its units hold.
    pub role: TailRole,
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
    /// Its size in bytes with a tail of `len` units, rounded up to the
    /// granule (§6: "sizes round up to 16 B", so a three-word kind is 32);
    /// `len` must be 0 for a kind with no tail. `None` where that is not
    /// so, or where the size does not fit a `usize`.
    pub const fn size_for(&self, len: usize) -> Option<usize> {
        let bytes = match self.tail {
            None if len == 0 => self.fixed as usize,
            None => return None,
            Some(tail) => match len.checked_mul(tail.unit as usize) {
                Some(units) => match units.checked_add(self.fixed as usize) {
                    Some(bytes) => bytes,
                    None => return None,
                },
                None => return None,
            },
        };
        match bytes.checked_add(GRANULE - 1) {
            Some(up) => Some(up & !(GRANULE - 1)),
            None => None,
        }
    }

    /// The header of an object of this kind with a tail of `len` units:
    /// `len << 16 | code << 8 | 0x81`. `None` for a headerless kind, or a
    /// length past the header's 48 bits.
    pub const fn header_word(&self, len: u64) -> Option<crate::Word> {
        match self.header {
            HeaderRule::Headerless => None,
            HeaderRule::Typed { .. } if len > MAX_HEADER_LENGTH => None,
            HeaderRule::Typed { code } => {
                Some(crate::Word::from_raw(len << 16 | (code as u64) << 8 | 0x81))
            }
        }
    }

    /// Whether no word of it holds a value: neither a field nor its tail.
    /// Derived from the roles, never declared.
    pub const fn is_pointer_free(&self) -> bool {
        let mut i = 0;
        while i < self.fields.len() {
            if self.fields[i].role.holds_value() {
                return false;
            }
            i += 1;
        }
        !matches!(
            self.tail,
            Some(Tail {
                role: TailRole::Values,
                ..
            })
        )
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

/// The sentinel of [`LayoutTable::by_type`]: no kind has the type code.
pub const NO_KIND: u8 = u8::MAX;

/// A heap's kinds, checked as the table is made ([`Self::new`]), and the
/// arrays that find a kind from a tag and a header's type code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutTable {
    /// The model's name.
    pub name: &'static str,
    /// Its kinds, each at its [`KindId`]'s index.
    pub kinds: &'static [KindLayout],
    /// What each of the sixteen tags names.
    pub by_tag: [TagDispatch; 16],
    /// The kind each type code names, or [`NO_KIND`].
    pub by_type: [u8; 256],
}

impl LayoutTable {
    /// A table of no kinds: the arena heap's, whose objects are all in a
    /// foreign space until stage 5b moves pairs into blocks (#1054).
    pub const EMPTY: Self = Self::new("empty", &[]);

    /// The table of `kinds`, checked.
    ///
    /// # Panics
    ///
    /// Where a rule of the module's is broken, with the rule's message: in a
    /// `const`, the build fails.
    pub const fn new(name: &'static str, kinds: &'static [KindLayout]) -> Self {
        assert!(
            kinds.len() < NO_KIND as usize,
            "layout: at most 255 kinds to a table"
        );
        let mut by_tag = [TagDispatch::Unused; 16];
        let mut by_type = [NO_KIND; 256];
        let mut i = 0;
        while i < kinds.len() {
            let kind = &kinds[i];
            assert!(
                kind.id.index() == i,
                "layout: a kind's id is its index in the table"
            );
            check_kind(kind);
            let tag = kind.tag.bits() as usize;
            match kind.header {
                HeaderRule::Headerless => {
                    assert!(
                        matches!(by_tag[tag], TagDispatch::Unused),
                        "layout: one headerless kind to a tag"
                    );
                    by_tag[tag] = TagDispatch::Kind(kind.id);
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
        Self {
            name,
            kinds,
            by_tag,
            by_type,
        }
    }

    /// The kind of an object whose reference has `tag`, and whose header,
    /// where the tag is a headered one, has the type code `header_type`.
    pub const fn kind_of(&self, tag: Tag, header_type: Option<u8>) -> Option<KindId> {
        match (self.by_tag[tag.bits() as usize], header_type) {
            (TagDispatch::Kind(id), None) => Some(id),
            (TagDispatch::ByHeaderType, Some(code)) => {
                let index = self.by_type[code as usize];
                if index == NO_KIND || self.kinds[index as usize].tag.bits() != tag.bits() {
                    None
                } else {
                    Some(KindId(index))
                }
            }
            _ => None,
        }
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
    assert!(
        kind.fixed.is_multiple_of(8),
        "layout: a kind's fixed words are whole words"
    );
    let pointer_free = kind.is_pointer_free();
    let (mut keys, mut data, mut links) = (0, 0, 0);
    let mut i = 0;
    while i < kind.fields.len() {
        let field = &kind.fields[i];
        assert!(
            field.offset as usize == 8 * i,
            "layout: fields are consecutive words, in order from offset 0"
        );
        assert!(
            (field.offset as usize) + 8 <= kind.fixed as usize,
            "layout: a field lies within the kind's fixed words"
        );
        assert!(
            matches!(field.role, FieldRole::Header) == (headered && i == 0),
            "layout: a headered kind's word 0 is its header, and no other word is a header"
        );
        match field.role {
            FieldRole::Raw => assert!(
                pointer_free || kind.never_barrier,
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
        kind.fields.len() * 8 == kind.fixed as usize,
        "layout: a kind's fixed words are its fields"
    );
    assert!(
        (keys == 0 && data == 0 && links == 0) || (keys == 1 && data == 1 && links == 1),
        "layout: an ephemeron has exactly one key, one datum and one link"
    );
    if let Some(tail) = kind.tail {
        assert!(
            headered,
            "layout: a tail only after a header, which holds its length"
        );
        assert!(
            tail.offset == kind.fixed,
            "layout: a tail starts at the end of the fixed words"
        );
        assert!(
            matches!(tail.unit, 1 | 2 | 4 | 8),
            "layout: a tail's unit is 1, 2, 4 or 8 bytes"
        );
        assert!(
            !matches!(tail.role, TailRole::Values) || tail.unit == 8,
            "layout: a tail of values has a word to a unit"
        );
    }
}

/// A heap's object model: the layouts of its kinds (§14).
///
/// # Safety
///
/// [`Self::LAYOUT`] describes every object a heap over the model holds: the
/// collector reads an object's words, and finds the references among them,
/// by the table alone. `declare_layouts!` implements it, from the Rust
/// structures whose offsets the table holds. The methods 5a.6 and 5a.9 add
/// (`size`, `trace`, `verify`) answer from the same table.
pub unsafe trait ObjectModel: 'static {
    /// The model's kinds.
    const LAYOUT: &'static LayoutTable;
}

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

#[cfg(test)]
mod tests {
    use super::*;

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
        }),
        never_barrier: true,
    };

    const KINDS: &[KindLayout] = &[
        PAIR, VECTOR, STRING, BYTES, FLONUM, IDENTIFIER, EPHEMERON, CODE,
    ];
    const TABLE: LayoutTable = LayoutTable::new("test", KINDS);

    #[test]
    fn the_tags_with_a_header_are_the_vector_s_and_11xx() {
        let headered: Vec<u8> = (0..16)
            .filter(|bits| bits & 0b0100 != 0)
            .filter(|&bits| Tag::new(bits).is_headered())
            .collect();
        assert_eq!(headered, [0b0110, 0b1100, 0b1101, 0b1110, 0b1111]);
    }

    #[test]
    #[should_panic(expected = "bit 2 set")]
    fn a_tag_without_the_heap_bit_is_refused() {
        let _ = Tag::new(0b0011);
    }

    #[test]
    fn a_kind_is_found_by_its_tag_and_header_type() {
        assert_eq!(TABLE.by_tag[0b0100], TagDispatch::Kind(KindId(0)));
        assert_eq!(TABLE.by_tag[0b0101], TagDispatch::Unused);
        assert_eq!(TABLE.by_tag[0b1111], TagDispatch::ByHeaderType);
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
        // No tail to have a length; one too long for a size.
        assert_eq!(PAIR.size_for(1), None);
        assert_eq!(VECTOR.size_for(usize::MAX / 4), None);
        assert_eq!(BYTES.size_for(usize::MAX - 4), None);
    }

    #[test]
    fn a_header_holds_its_length_and_type_code() {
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
    }

    #[test]
    fn displacements_are_section_5_s_loads() {
        let at = |kind: &KindLayout, i: usize| kind.fields[i].from_word(kind.tag);
        assert_eq!((at(&PAIR, 0), at(&PAIR, 1)), (-4, 4));
        // Word k of a `1111` object at `w − 15 + 8k`.
        for (k, field) in IDENTIFIER.fields.iter().enumerate() {
            assert_eq!(field.from_word(IDENTIFIER.tag), 8 * k as i32 - 15);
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
    }

    /// `fields`, for the life of the test binary: a kind's fields are
    /// `'static`.
    fn leak(fields: &[FieldLayout]) -> &'static [FieldLayout] {
        Box::leak(fields.to_vec().into_boxed_slice())
    }

    /// `LayoutTable::new` of a table whose last kind is `kind`, after the
    /// pair, with its id set.
    fn table_with(kind: KindLayout) -> LayoutTable {
        let kinds = Box::leak(Box::new([
            PAIR,
            KindLayout {
                id: KindId(1),
                ..kind
            },
        ]));
        LayoutTable::new("test", kinds)
    }

    #[test]
    #[should_panic(expected = "a kind's id is its index")]
    fn an_id_out_of_place_is_refused() {
        let kinds = Box::leak(Box::new([KindLayout {
            id: KindId(1),
            ..PAIR
        }]));
        let _ = LayoutTable::new("test", kinds);
    }

    #[test]
    #[should_panic(expected = "a headered kind takes a headered tag")]
    fn a_headerless_kind_on_a_headered_tag_is_refused() {
        let _ = table_with(KindLayout {
            tag: Tag::new(0b1111),
            ..PAIR
        });
    }

    #[test]
    #[should_panic(expected = "a headered kind takes a headered tag")]
    fn a_headered_kind_on_a_headerless_tag_is_refused() {
        let _ = table_with(KindLayout {
            tag: Tag::new(0b0111),
            ..FLONUM
        });
    }

    #[test]
    #[should_panic(expected = "one headerless kind to a tag")]
    fn two_headerless_kinds_on_a_tag_are_refused() {
        let _ = table_with(PAIR);
    }

    #[test]
    #[should_panic(expected = "one kind to a header type code")]
    fn a_type_code_used_twice_is_refused() {
        let kinds = Box::leak(Box::new([
            KindLayout {
                id: KindId(0),
                ..FLONUM
            },
            KindLayout {
                id: KindId(1),
                ..FLONUM
            },
        ]));
        let _ = LayoutTable::new("test", kinds);
    }

    #[test]
    #[should_panic(expected = "below 32")]
    fn a_vector_type_code_of_32_is_refused() {
        let _ = table_with(KindLayout {
            header: HeaderRule::Typed { code: 32 },
            ..VECTOR
        });
    }

    #[test]
    #[should_panic(expected = "Invariant W")]
    fn a_raw_word_beside_a_value_is_refused() {
        let _ = table_with(KindLayout {
            fields: leak(&[
                word("header", 0, FieldRole::Header),
                word("entry", 1, FieldRole::Raw),
                word("value", 2, FieldRole::Value),
            ]),
            tail: None,
            never_barrier: false,
            ..CODE
        });
    }

    #[test]
    fn a_raw_word_beside_values_in_a_kind_never_barriered_is_taken() {
        assert!(!CODE.is_pointer_free() && CODE.never_barrier);
        assert_eq!(TABLE.kind(KindId(7)), &CODE);
    }

    #[test]
    #[should_panic(expected = "exactly one key, one datum and one link")]
    fn an_ephemeron_without_its_link_is_refused() {
        let _ = table_with(KindLayout {
            fields: leak(&[
                word("header", 0, FieldRole::Header),
                word("key", 1, FieldRole::EphemeronKey),
                word("datum", 2, FieldRole::EphemeronDatum),
                word("other", 3, FieldRole::Fixnum),
            ]),
            ..EPHEMERON
        });
    }

    #[test]
    #[should_panic(expected = "word 0 is its header")]
    fn a_headered_kind_without_its_header_word_is_refused() {
        let _ = table_with(KindLayout {
            fields: leak(&[
                word("value", 0, FieldRole::Value),
                word("bits", 1, FieldRole::Raw),
            ]),
            ..FLONUM
        });
    }

    #[test]
    #[should_panic(expected = "consecutive words")]
    fn a_field_out_of_order_is_refused() {
        let _ = table_with(KindLayout {
            fields: leak(&[
                word("cdr", 1, FieldRole::Value),
                word("car", 0, FieldRole::Value),
            ]),
            tag: Tag::new(0b0101),
            ..PAIR
        });
    }

    #[test]
    #[should_panic(expected = "fixed words are its fields")]
    fn fixed_words_with_no_field_are_refused() {
        let _ = table_with(KindLayout {
            fixed: 24,
            tag: Tag::new(0b0101),
            ..PAIR
        });
    }

    #[test]
    #[should_panic(expected = "a tail starts at the end of the fixed words")]
    fn a_tail_inside_the_fixed_words_is_refused() {
        let _ = table_with(KindLayout {
            tail: Some(Tail {
                offset: 0,
                unit: 8,
                role: TailRole::Values,
            }),
            ..VECTOR
        });
    }

    #[test]
    #[should_panic(expected = "a word to a unit")]
    fn a_tail_of_values_narrower_than_a_word_is_refused() {
        let _ = table_with(KindLayout {
            tail: Some(Tail {
                offset: 8,
                unit: 4,
                role: TailRole::Values,
            }),
            ..VECTOR
        });
    }

    #[test]
    #[should_panic(expected = "a tail only after a header")]
    fn a_tail_without_a_header_is_refused() {
        let _ = table_with(KindLayout {
            tag: Tag::new(0b0111),
            tail: Some(Tail {
                offset: 16,
                unit: 8,
                role: TailRole::Values,
            }),
            ..PAIR
        });
    }
}
