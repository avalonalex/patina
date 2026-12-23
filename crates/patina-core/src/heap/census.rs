//! The heap's side of the GC census (#651, `crate::census`): each
//! allocation's kind and sizes, and the survival scan a collection runs
//! between marking and sweeping. Compiled only with the `gc-census`
//! feature.

use super::account::{OBJECT_SLOT_BYTES, PAIR_SLOT_BYTES, STRING_SLOT_BYTES, VECTOR_SLOT_BYTES};
use super::gc::MarkBits;
use super::{Heap, HeapObjectData, IdentifierData};
use crate::census::imp::{self, Arena, Scan, Variant, round8, string_bytes, vector_bytes};
use crate::tagged_value::TaggedValue;
use num_bigint::BigInt;
use std::time::Instant;

/// Whether an object's payload has `Drop` glue (#931): `needs_drop` of each
/// field's type, as the compiler sees it, so that a payload made plain
/// flips its variant's flag with no table to edit. Every field is named, no
/// `..`, so that a field added to a variant joins the answer or fails to
/// compile here. A sweep that frees an object whose payload needs `Drop`
/// runs Rust code; GC_PRD §6's "no heap object owns a Rust value" is the
/// share of objects for which this answers `false`.
pub(crate) fn payload_needs_drop(data: &HeapObjectData) -> bool {
    use HeapObjectData as H;
    fn nd<T>(_: &T) -> bool {
        std::mem::needs_drop::<T>()
    }
    match data {
        H::BigInt(b) => nd(b),
        H::Rational(r) => nd(r),
        H::Bytevector(v) => nd(v),
        H::Exception {
            kind,
            message,
            irritants,
        } => nd(kind) || nd(message) || nd(irritants),
        H::Port(p) => nd(p),
        H::Macro {
            id,
            literals,
            scopes,
            carried,
        } => nd(id) || nd(literals) || nd(scopes) || nd(carried),
        H::RecordType { name, fields } => nd(name) || nd(fields),
        H::Record {
            record_type,
            fields,
        } => nd(record_type) || nd(fields),
        H::Identifier(IdentifierData {
            name,
            scopes,
            source,
            written,
            relinked,
        }) => nd(name) || nd(scopes) || nd(source) || nd(written) || nd(relinked),
        H::Values(v) => nd(v),
        H::Ephemeron(e) => nd(e),
        H::VmContinuation { words } => nd(words),
        H::VmDelimitedContinuation { words } => nd(words),
        H::Free => false,
    }
}

/// An object's variant, its length (free variables, fields, values), and
/// its size in the headered layout of `PRD/GC_PRD.md` §6.
pub(super) fn object_info(data: &HeapObjectData) -> (Variant, usize, u64) {
    use HeapObjectData as H;
    fn digits(b: &BigInt) -> u64 {
        b.bits().div_ceil(64).max(1)
    }
    let (variant, len, bytes) = match data {
        H::BigInt(b) => (0, 0, 8 + 8 * digits(b)),
        H::Rational(r) => (1, 0, 8 + 8 * (digits(r.numer()) + digits(r.denom()))),
        // 2 and 3 are a flonum's and a complex number's, no arena object's
        // since 5c.10 (#1055): `Heap::census_alloc_block` counts them.
        H::Bytevector(v) => (5, v.len(), 8 + round8(v.len() as u64)),
        H::Exception { irritants, .. } => {
            (6, irritants.len(), 8 + 8 * (2 + irritants.len() as u64))
        }
        // 4 is a symbol's since 5c.6, 7 a primitive's, 14 a parameter's, 13 a tree-walker capture's,
        // 29 its closure's and 18 a specifier's, the rest since
        // 5c.5, and no arena object's (#1055): `Heap::census_alloc_block` counts them.
        H::Port(_) => (8, 0, 16),
        // Its literals and its carried relinks' records (#837), a word
        // each: the headered layout models the record's word alone, where
        // the byte account charges a relink its whole `CarriedRelink`, key
        // and all, since that layout has no place for the key's two
        // spellings and says nothing yet of where they go. A program makes
        // a relink where a generated macro keeps an identifier its
        // generator's expansion relinked (#837's second PR); this module's
        // test holds the term, whatever the lane's programs reach.
        H::Macro {
            literals, carried, ..
        } => {
            let n = literals.len() + *carried as usize;
            (9, n, 16 + 8 * n as u64)
        }
        // §6's record type, 64 B whatever its field count, whose field names
        // are a vector of their own, 8 + 8n: the model's two objects, counted
        // here as one. Its slots are its name and its fields' names, the
        // words 4g.5 holds (#1023).
        H::RecordType { fields, .. } => {
            let n = fields.len();
            (10, 1 + n, 64 + 8 + 8 * n as u64)
        }
        H::Record { fields, .. } => {
            let n = fields.len();
            (11, n, 8 + 8 * n as u64)
        }
        H::Identifier(_) => (12, 0, 24),
        // 15 and 30 are a promise's and its box's, 19 a prompt tag's, 20 a
        // label placeholder's, 21 a cell's and 26 a syntactic keyword's
        // marker's, no arena object's since 5c.10 (#1055):
        // `Heap::census_alloc_block` counts them.
        // 16 was `Library`, a variant nothing allocated (#930): reserved,
        // so that the others keep the numbers the study gave them.
        H::Values(v) => (17, v.len(), 8 + 8 * v.len() as u64),
        H::Ephemeron(_) => (22, 0, 24),
        // 23 is a VM closure's, which is no arena object since 5c.4
        // (#1055): `Heap::census_alloc_closure` counts it.
        // Its words, a value or a fixnum each (#945), as a vector's.
        H::VmContinuation { words } => (24, words.len(), 8 + 8 * words.len() as u64),
        H::VmDelimitedContinuation { words } => (25, words.len(), 8 + 8 * words.len() as u64),
        H::Free => (27, 0, 0),
        // 28 is a code descriptor's, which is no arena object since 5c.3
        // (#1055): `Heap::census_alloc_code` counts it.
        // A tree-walker closure (#990): its payload table entry's id.
    };
    (Variant(variant), len, bytes)
}

impl Heap {
    /// Record a pair, vector or string just allocated as `value`.
    pub(super) fn census_alloc(&self, value: TaggedValue) {
        if !self.census.on {
            return;
        }
        if value.is_pair() {
            imp::set_pair_base(self.regions().data_base().get() as u64);
            imp::alloc(
                Arena::Pair,
                self.census_granule(value),
                Variant(0),
                0,
                PAIR_SLOT_BYTES as u64,
                16,
                false,
            );
        } else if value.is_vector() {
            let index = value.heap_index();
            let elements = &self.vectors[index as usize];
            let today = VECTOR_SLOT_BYTES + super::account::vector_payload(elements);
            let len = elements.len();
            imp::alloc(
                Arena::Vector,
                index,
                Variant(0),
                len,
                today as u64,
                vector_bytes(len),
                false,
            );
        } else if value.is_string() {
            let index = value.heap_index();
            let chars = &self.strings[index as usize];
            let today = STRING_SLOT_BYTES + super::account::string_payload(chars);
            let len = chars.len();
            imp::alloc(
                Arena::String,
                index,
                Variant(0),
                len,
                today as u64,
                string_bytes(len),
                false,
            );
        }
    }

    /// Record the code descriptor `desc` just allocated, of `n` constants,
    /// charged `bytes` (5c.3, #1055): its slot its start granule in the
    /// blocks, as a pair's, and its counts the object variant it was
    /// before it moved, with §6's bytes, and no `Drop`.
    pub(super) fn census_alloc_code(&self, desc: TaggedValue, n: usize, bytes: usize) {
        if !self.census.on {
            return;
        }
        imp::set_pair_base(self.regions().data_base().get() as u64);
        imp::alloc_at(
            Arena::Pair,
            self.census_granule(desc),
            Arena::Object,
            Variant(imp::V_CODE),
            n,
            bytes as u64,
            48 + 8 * n as u64,
            false,
        );
    }

    /// Record the VM closure `closure` just allocated, of `n` free
    /// variables, charged `bytes` (5c.4, #1055): its slot its start granule
    /// in the blocks, as a descriptor's, and its counts the object variant
    /// it was before it moved, with §6's bytes, `8 + 8n` with no header,
    /// and no `Drop`.
    pub(super) fn census_alloc_closure(&self, closure: TaggedValue, n: usize, bytes: usize) {
        if !self.census.on {
            return;
        }
        imp::set_pair_base(self.regions().data_base().get() as u64);
        imp::alloc_at(
            Arena::Pair,
            self.census_granule(closure),
            Arena::Object,
            Variant(imp::V_CLOSURE),
            n,
            bytes as u64,
            8 + 8 * n as u64,
            false,
        );
    }

    /// Record the block object `object` just allocated, charged `bytes`
    /// (5c.5, #1055), of a fixed size, `headered` in §6: its slot
    /// its start granule, its counts those of `variant`, the object variant
    /// it was before it moved, and no `Drop`.
    pub(super) fn census_alloc_block(
        &self,
        object: TaggedValue,
        variant: usize,
        bytes: usize,
        headered: usize,
    ) {
        if !self.census.on {
            return;
        }
        imp::set_pair_base(self.regions().data_base().get() as u64);
        imp::alloc_at(
            Arena::Pair,
            self.census_granule(object),
            Arena::Object,
            Variant(variant),
            0,
            bytes as u64,
            headered as u64,
            false,
        );
    }

    /// The bytes and class of the object other than a pair at granule
    /// `granule`, if one starts there: what the survival scan of the blocks
    /// counts in place of a pair's for it (5c.3, 5c.4, #1055). Validated as
    /// the marker validates a word, and never refused with a panic, since
    /// the scan asks of granules a collection may have freed.
    fn census_block_object_at(&self, data: u64, granule: usize) -> Option<(u64, usize)> {
        let address = data + 16 * granule as u64;
        let regions = self.regions();
        let table = &super::layouts::CORE_LAYOUT;
        if let Some((kind, start)) =
            regions.object_start(table, patina_gc::Word::from_raw(address | 0b111))
        {
            // A parameter (5c.5). An immortal primitive is refused, as the
            // marker refuses one, and reads as 16 B of the pair's class.
            if kind == super::layouts::Parameter::KIND {
                let bytes = super::block_objects::PARAMETER_BYTES as u64;
                let class = imp::class_of(Arena::Object, Variant(imp::V_PARAMETER));
                return Some((bytes, class));
            }
            let handle = [
                (super::layouts::TwClosure::KIND, imp::V_TW_CLOSURE),
                (super::layouts::TwContinuation::KIND, imp::V_TW_CONTINUATION),
                (super::layouts::Specifier::KIND, imp::V_SPECIFIER),
            ];
            if let Some((_, variant)) = handle.into_iter().find(|&(k, _)| k == kind) {
                let bytes = super::block_objects::HANDLE_BYTES as u64;
                return Some((bytes, imp::class_of(Arena::Object, Variant(variant))));
            }
            // A binding's cell and record (5c.8).
            let binding = [
                (super::layouts::GlobalCell::KIND, imp::V_GLOBAL_CELL),
                (super::layouts::BindingRecord::KIND, imp::V_BINDING_RECORD),
            ];
            if let Some((_, variant)) = binding.into_iter().find(|&(k, _)| k == kind) {
                let bytes = super::block_records::RECORD_BYTES as u64;
                return Some((bytes, imp::class_of(Arena::Object, Variant(variant))));
            }
            // The kinds of a word or two (5c.10); an immortal marker is
            // refused as a primitive is.
            use super::block_boxes as boxes;
            let boxed = [
                (
                    super::layouts::MutableCell::KIND,
                    imp::V_CELL,
                    boxes::CELL_BYTES,
                ),
                (
                    super::layouts::Promise::KIND,
                    imp::V_PROMISE,
                    boxes::PROMISE_BYTES,
                ),
                (
                    super::layouts::PromiseBox::KIND,
                    imp::V_PROMISE_BOX,
                    boxes::PROMISE_BOX_BYTES,
                ),
                (
                    super::layouts::PromptTag::KIND,
                    imp::V_PROMPT_TAG,
                    boxes::PROMPT_TAG_BYTES,
                ),
                (
                    super::layouts::LabelPlaceholder::KIND,
                    imp::V_PLACEHOLDER,
                    boxes::PLACEHOLDER_BYTES,
                ),
                (
                    super::layouts::Flonum::KIND,
                    imp::V_REAL,
                    super::block_numbers::FLONUM_BYTES,
                ),
                (
                    super::layouts::Complex::KIND,
                    imp::V_COMPLEX,
                    super::block_numbers::COMPLEX_BYTES,
                ),
            ];
            if let Some((_, variant, bytes)) = boxed.into_iter().find(|&(k, ..)| k == kind) {
                let class = imp::class_of(Arena::Object, Variant(variant));
                return Some((bytes as u64, class));
            }
            // A symbol (5c.6), sized by its header; the scan does not count
            // the name a long one's entry holds.
            let symbol = imp::class_of(Arena::Object, Variant(imp::V_SYMBOL));
            if kind == super::layouts::LongSymbol::KIND {
                return Some((super::symbols::LONG_BYTES as u64, symbol));
            }
            if [
                super::layouts::Symbol::KIND,
                super::layouts::LoneSymbol::KIND,
            ]
            .contains(&kind)
            {
                // SAFETY: the header of the symbol `object_start` found.
                let header = unsafe { start.cast::<u64>().read() };
                let bytes = super::symbols::symbol_bytes((header >> 16) as usize);
                return Some((bytes as u64, symbol));
            }
            if kind != super::layouts::Code::KIND {
                return None;
            }
            // SAFETY: the header of the descriptor `object_start` found.
            let header = unsafe { start.cast::<u64>().read() };
            let n = (header >> 16) as usize;
            let bytes = super::layouts::Code::LAYOUT.size_for(n)? as u64;
            return Some((bytes, imp::class_of(Arena::Object, Variant(imp::V_CODE))));
        }
        // A closure, sized by its descriptor's count: `object_start`
        // validated the descriptor as the marker does.
        let (kind, start) =
            regions.object_start(table, patina_gc::Word::from_raw(address | 0b110))?;
        if kind != super::layouts::Closure::KIND {
            return None;
        }
        // SAFETY: word 0 of the closure `object_start` found, its descriptor.
        let code = unsafe { start.cast::<u64>().read() };
        // SAFETY: a descriptor of this heap, which `object_start` validated,
        // read only for its counts.
        let code = unsafe { TaggedValue::from_word(patina_gc::Word::from_raw(code)) };
        let words = self.counts_of_code(code).words;
        let bytes = super::block_closures::closure_bytes(words) as u64;
        Some((bytes, imp::class_of(Arena::Object, Variant(imp::V_CLOSURE))))
    }

    /// The census's slot of the pair `value`: its granule's number in the
    /// data (5b.5, #1054).
    fn census_granule(&self, value: TaggedValue) -> u32 {
        let address = patina_gc::Address::of_word(value.to_word()).get();
        ((address - self.regions().data_base().get()) / 16) as u32
    }

    /// Record an object just allocated as `value`, from what
    /// [`object_info`] and the byte account said of it before it moved
    /// into its slot.
    pub(super) fn census_alloc_object(
        &self,
        value: TaggedValue,
        info: Option<(Variant, usize, u64)>,
        payload: usize,
    ) {
        if let Some((variant, len, headered)) = info {
            let today = (OBJECT_SLOT_BYTES + payload) as u64;
            let drops = payload_needs_drop(&self.objects[value.heap_index() as usize]);
            imp::alloc(
                Arena::Object,
                value.heap_index(),
                variant,
                len,
                today,
                headered,
                drops,
            );
        }
    }

    /// Classify every occupied slot as live or dead, young or old, before
    /// the sweep frees the dead, and record the collection.
    pub(super) fn census_collection(&self, marks: &MarkBits) {
        if !self.census.on {
            return;
        }
        let start = Instant::now();
        let mut scan = Scan::default();
        // A pair's slot is its granule in the data since pairs moved into
        // the blocks (5b.5, #1054), and the slots are the committed
        // granules; its mark is the collector's, as the sweep reads it.
        let data = self.regions().data_base().get() as u64;
        let granules = self.region.as_ref().map_or(0, |region| {
            region.spaces().pool().committed_blocks() as usize
                * patina_gc::space::blocks::GRANULES_PER_BLOCK
        });
        imp::scan_arena(
            &mut scan,
            Arena::Pair,
            granules,
            |i| {
                let word = patina_gc::Word::from_raw((data + 16 * i as u64) | 0b011);
                // SAFETY: a word only `survives` reads, which asks the
                // collector whether the granule starts a marked object; the
                // census asks only of a granule it recorded a pair in.
                let pair = unsafe { TaggedValue::from_word(word) };
                self.survives(marks, pair)
            },
            // A code descriptor's start granule is its slot too (5c.3), and a
            // VM closure's (5c.4).
            |i| self.census_block_object_at(data, i).unwrap_or((16, 0)),
        );
        imp::scan_arena(
            &mut scan,
            Arena::Vector,
            self.vectors.len(),
            |i| marks.vectors.get(i),
            |i| (vector_bytes(self.vectors[i].len()), 1),
        );
        imp::scan_arena(
            &mut scan,
            Arena::String,
            self.strings.len(),
            |i| marks.strings.get(i),
            |i| (string_bytes(self.strings[i].len()), 2),
        );
        imp::scan_arena(
            &mut scan,
            Arena::Object,
            self.objects.len(),
            |i| marks.objects.get(i),
            |i| {
                let (variant, _, bytes) = object_info(&self.objects[i]);
                (bytes, imp::class_of(Arena::Object, variant))
            },
        );
        scan.scan_us = start.elapsed().as_micros() as u64;
        imp::collected(scan);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A variant's `Drop` flag is its payload's types' (#931): owning a
    /// buffer or an `Rc` needs `Drop`, words, ids and flags do not. Each
    /// kind here is built by a literal; the rest follow from the same
    /// function, which names every field of every variant. A payload made
    /// plain flips its row here, which is the point of reading it. Each
    /// row also agrees with the field list GC stage 4g's gate holds
    /// (`payload_fields_needing_drop`, #1027), and the kinds 4g made plain
    /// or left owning have rows of their own.
    #[test]
    fn a_variants_drop_flag_is_its_payloads_types() {
        let rows: Vec<(&str, HeapObjectData, bool)> = vec![
            // Plain since its location became an id in the document
            // tables (#791), and its scope set one in the scope-set table
            // (#788).
            (
                "Identifier",
                HeapObjectData::Identifier(IdentifierData {
                    name: TaggedValue::NULL,
                    scopes: crate::heap::scope_sets::ScopeSetId::EMPTY,
                    source: crate::heap::documents::SourceId::NONE,
                    written: true,
                    relinked: false,
                }),
                false,
            ),
            ("Bytevector", HeapObjectData::Bytevector(vec![1]), true),
            (
                "Values",
                HeapObjectData::Values(vec![TaggedValue::NULL]),
                true,
            ),
            (
                "VmContinuation",
                HeapObjectData::VmContinuation {
                    words: Box::new([TaggedValue::NULL]),
                },
                true,
            ),
            ("Free", HeapObjectData::Free, false),
            // 4g's kinds still in the arena: plain since 4g.1 (#1019), and
            // owning a `Box` of words still (4g.5, 4g.6, 4g.8).
            (
                "Ephemeron",
                HeapObjectData::Ephemeron(Some((TaggedValue::NULL, TaggedValue::NULL))),
                false,
            ),
            (
                "RecordType",
                HeapObjectData::RecordType {
                    name: TaggedValue::FALSE,
                    fields: Box::new([]),
                },
                true,
            ),
            (
                "Record",
                HeapObjectData::Record {
                    record_type: TaggedValue::FALSE,
                    fields: Box::new([]),
                },
                true,
            ),
            (
                "Macro",
                HeapObjectData::Macro {
                    id: crate::heap::host_payloads::tests::any_id(),
                    literals: Box::new([]),
                    scopes: crate::heap::scope_sets::ScopeSetId::EMPTY,
                    carried: 0,
                },
                true,
            ),
        ];
        let listed = crate::heap::payload_fields_needing_drop();
        for (name, data, drops) in &rows {
            assert_eq!(payload_needs_drop(data), *drops, "{name}");
            let prefix = format!("{name}.");
            let in_list = listed.iter().any(|field| field.starts_with(&prefix));
            assert_eq!(in_list, *drops, "{name}: the gate's field list");
        }
    }

    /// The census sizes a macro object by its header and a word for each
    /// literal and each carried relink's record (#837): a plain macro is 16
    /// bytes and no length, and one with a literal and a relink is 32 and
    /// 2. A program makes a relink only in a generated macro that keeps a
    /// relinked identifier, which the census's own lane, which runs
    /// programs, need not reach.
    #[test]
    fn a_macros_relinks_are_words_of_the_object() {
        // The relinks are the payload's (#1026), counted by the object.
        let sized = |literals: Vec<TaggedValue>, carried: u32| {
            let (_, len, bytes) = object_info(&HeapObjectData::Macro {
                id: crate::heap::host_payloads::tests::any_id(),
                literals: literals.into_boxed_slice(),
                scopes: crate::heap::scope_sets::ScopeSetId::EMPTY,
                carried,
            });
            (len, bytes)
        };
        assert_eq!(sized(vec![], 0), (0, 16));
        assert_eq!(sized(vec![TaggedValue::fixnum(7)], 1), (2, 32));
    }
}
