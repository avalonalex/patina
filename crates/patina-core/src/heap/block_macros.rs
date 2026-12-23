//! Macros in the collector's blocks (`PRD/GC_PRD.md` §6's host handle; GC
//! stage 5c.10, #1055).
//!
//! **The object** is 32 B, headered under `111` as the kinds of
//! `heap/block_objects.rs` are. Its header's payload counts the relinked
//! identifiers its body carries (#837), so that one that carries none
//! answers none without reading the table. Then come the id of its host
//! payload ([`MacroPayload`], 4g.8, #1026), its compiled rules and those
//! relinks, dropped in the drain as a closure's payload is; the literals
//! the rules name by index (`LiteralId`), a vector of its own, or `#f`
//! where they name none, so that no `CompiledMacro` holds a word (#718);
//! and the id of its template scopes' set.
//!
//! **The set** is that of every scope the body holds off the heap
//! (`CompiledMacro::template_scopes`), interned in the heap's scope-set
//! table when the object is made. Its word is an `entry`, as an
//! identifier's location is (`heap/block_identifiers.rs`), so a marking
//! notes the set while the macro lives (#789). It is the empty set's, 0,
//! for a macro whose templates hold no scope.
//!
//! It goes to the pairs' lane: a program makes few, most of them for good.
//! Nothing writes the object after it is made.

use std::rc::Rc;

use super::block_objects::{Lane, MACRO, SECOND, kind_bytes};
use super::host_payloads::{HostPayload, MacroPayload};
use super::layouts::Macro;
use super::scope_sets::ScopeSetId;
use super::{GC_CHECK, Heap, HostId, check_storable};
use crate::binding_record::CarriedRelink;
use crate::compiled_macro::{CompiledMacro, LiteralId};
use crate::tagged_value::TaggedValue;
use patina_gc::{Address, HeapSlot, Word};

pub(crate) const MACRO_BYTES: usize = kind_bytes(&Macro::LAYOUT);
const SCOPES: usize = std::mem::offset_of!(Macro, scopes);

// The words `alloc_macro_over` writes are the kind's, in order.
const _: () = {
    assert!(std::mem::offset_of!(Macro, payload) == 8 && MACRO_BYTES == 32);
    assert!(std::mem::offset_of!(Macro, literals) == SECOND && SCOPES == 24);
};

/// The bytes `carried` relinks take, which the account charges their macro
/// (#837), though its payload holds them (#1026).
pub(super) const fn relink_bytes(carried: usize) -> usize {
    carried * size_of::<CarriedRelink>()
}

/// The template scopes' set's id in a macro's word: a fixnum.
#[inline(always)]
pub(super) fn set_of(word: Word) -> ScopeSetId {
    ScopeSetId::from_bits((word.raw() >> 3) as u32)
}

impl Heap {
    /// Allocate a macro object: `body`, and the `literals` its patterns and
    /// templates name by index (#718), with the set of the scopes `body`
    /// holds interned in the scope-set table (#789). It carries no relinks,
    /// whatever its body: `Cx::alloc_macro_with_relinks` makes one that does.
    ///
    /// The body and its relinks go into the host payload table, which
    /// charges the body as external bytes until classification queues it
    /// (`CompiledMacro::heap_bytes`), and the frames the body holds, its
    /// definition frame and each foreign expansion's, are charged once in
    /// the epoch, a namespace not at all (#1026; Q4 (a), the owner's ruling
    /// of 2026-12-04; ruling 6 on #782).
    pub fn alloc_macro(
        &mut self,
        body: Rc<CompiledMacro>,
        literals: Vec<TaggedValue>,
    ) -> TaggedValue {
        self.alloc_macro_with_relinks(body, literals, Vec::new())
    }

    /// [`alloc_macro`](Self::alloc_macro) for a generated macro that
    /// carries relinked identifiers (#837): `relinks` are the ones among
    /// `literals`, each with the record a generator's expansion relinked it
    /// to, which the object's host payload holds from here on, traced
    /// through the object (#1026).
    ///
    /// A check build refuses a relink whose record is a placeholder, a
    /// read-through record or the heap's by-name record
    /// (`Record::refused_as_a_link`): a later expansion pins the record in
    /// its unit's link table, where the linked read would find `UNBOUND`
    /// through any of the three for good. No record `Cx::relink_link`
    /// answers is one.
    ///
    /// Core's alone: a `CarriedRelink` is an unbranded record, live only
    /// while something roots it, so the one way to store one from outside
    /// this crate is `Cx::alloc_macro_with_relinks`, whose `Carried` a
    /// context branded. The caller here keeps each record live until the
    /// object holds it.
    pub(crate) fn alloc_macro_with_relinks(
        &mut self,
        body: Rc<CompiledMacro>,
        literals: Vec<TaggedValue>,
        relinks: Vec<CarriedRelink>,
    ) -> TaggedValue {
        if GC_CHECK {
            literals.iter().for_each(|&l| check_storable(l, "macro"));
            for relink in &relinks {
                // The read of the record's flags is what holds it to a live
                // record of a kind a link names; its word is a pair's, never
                // a retired register's, so `check_storable` has nothing to
                // ask of it.
                let record = relink.link().record();
                if let Some(kind) = record.refused_as_a_link(self) {
                    super::carried_record_of_the_wrong_kind(relink.spelling(), kind);
                }
            }
        }
        // Every macro object is made here, so every one's template scopes
        // are in the table: id 0, with no lookup, where they are none.
        let scopes = self.scope_sets.intern(body.template_scopes());
        let carried = u32::try_from(relinks.len()).expect("more than 2^32 relinks in one macro");
        // A frame the body holds, its definition frame or a foreign
        // expansion's, is charged once in the epoch, as a closure's frame
        // is (ruling 6 on #782; Q4 (a), the owner's ruling of 2026-12-04):
        // a namespace, as every top-level and library macro's is, charges
        // nothing, and the mark counts what lives (#1026).
        let epoch = self.account.frame_epoch;
        let frames: usize = (body.definition_env.iter())
            .chain(body.foreign_expansions.iter().map(|(_, env)| env))
            .map(|env| env.charge_captured(epoch))
            .sum();
        self.note_frames(frames);
        let payload = MacroPayload::new(body, relinks.into_boxed_slice());
        let id = (self.handles.payloads()).register(HostPayload::Macro(Rc::new(payload)));
        let literals = match literals.is_empty() {
            true => TaggedValue::FALSE,
            false => self.alloc_vector(literals),
        };
        let object = self.alloc_macro_over(id, literals, scopes, carried);
        self.handles.payloads().set_owner(id, object);
        object
    }

    /// The object of [`Self::alloc_macro_with_relinks`], over the payload
    /// `id`, the vector `literals`, or `#f`, the set `scopes`, and the count
    /// of the relinks the payload carries.
    pub(super) fn alloc_macro_over(
        &mut self,
        id: HostId,
        literals: TaggedValue,
        scopes: ScopeSetId,
        carried: u32,
    ) -> TaggedValue {
        // The relinks' bytes with the object's, as a major finds them live.
        let relinks = relink_bytes(carried as usize);
        self.account.shared.count(relinks);
        self.block_bytes_since_gc += relinks;
        let object = self.alloc_words(
            [
                MACRO | u64::from(carried) << 16,
                id.to_word().raw(),
                literals.raw(),
                TaggedValue::fixnum(scopes.index() as i64).raw(),
            ],
            Lane::Pairs,
        );
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(
            object,
            crate::census::imp::V_MACRO,
            MACRO_BYTES + relinks,
            MACRO_BYTES,
        );
        object
    }

    /// Check if value is a macro
    #[inline]
    pub fn is_macro(&self, tv: TaggedValue) -> bool {
        self.headered_as(tv, MACRO).is_some()
    }

    /// The macro `tv`'s words: its payload's id, its literals' vector or
    /// `#f`, its template scopes' set, and how many relinks it carries.
    pub(super) fn macro_words(
        &self,
        tv: TaggedValue,
    ) -> Option<(HostId, TaggedValue, ScopeSetId, u32)> {
        let (carried, payload) = self.headered_as(tv, MACRO)?;
        let literals = Self::read_object_word(tv, self.second_slot(tv));
        let start = Address::of_word(tv.to_word()).get();
        let scopes: &HeapSlot = self.regions().word_slot(Address::new(start + SCOPES));
        let id = HostId::from_word(payload.load()).expect("a macro's payload id");
        Some((id, literals, set_of(scopes.load()), carried as u32))
    }

    /// The compiled body of the macro `tv`, cloned out of its host payload
    /// (#1026), or `None` if `tv` is no macro.
    #[inline]
    pub fn get_macro(&self, tv: TaggedValue) -> Option<Rc<CompiledMacro>> {
        let (id, ..) = self.macro_words(tv)?;
        Some(Rc::clone(&self.handles.payloads().macro_payload(id).body))
    }

    /// The literal `id` of the macro object `mac`: `None` if `mac` is no
    /// macro or has no such literal (#718).
    #[inline]
    pub fn macro_literal(&self, mac: TaggedValue, id: LiteralId) -> Option<TaggedValue> {
        let (_, literals, ..) = self.macro_words(mac)?;
        if !literals.is_vector() {
            return None;
        }
        self.vector_slice(literals).get(id.index()).copied()
    }

    /// The relinked identifiers the macro object `mac` carries (#837),
    /// cloned out of its payload (#1026): empty, without allocating or
    /// reading the table, if `mac` is no macro or carries none.
    #[inline]
    pub(crate) fn macro_relinks(&self, mac: TaggedValue) -> Vec<CarriedRelink> {
        match self.macro_words(mac) {
            None | Some((_, _, _, 0)) => Vec::new(),
            Some((id, ..)) => self.handles.payloads().macro_payload(id).relinks.to_vec(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::HeapObjectType;
    use crate::heap::host_payloads::tests::compiled_macro;
    use crate::heap::trace_sentinels::collect_from;

    /// A macro reads back what it was made of, before and after a
    /// collection: its body, its literals by index, and nothing past them;
    /// and one with none answers none.
    #[test]
    fn a_macro_reads_back() {
        let mut heap = Heap::new();
        let body = compiled_macro(None);
        let literals = vec![TaggedValue::fixnum(4), TaggedValue::TRUE];
        let mac = heap.alloc_macro(Rc::clone(&body), literals.clone());
        let plain = heap.alloc_macro(Rc::clone(&body), vec![]);
        for _ in 0..2 {
            for m in [mac, plain] {
                assert!(m.is_block_object() && heap.is_macro(m));
                assert_eq!(heap.get_object_type(m), HeapObjectType::Macro);
                assert_eq!(heap.type_name(m), "macro");
                assert!(Rc::ptr_eq(&heap.get_macro(m).unwrap(), &body));
                assert!(heap.macro_relinks(m).is_empty());
            }
            for (index, literal) in literals.iter().enumerate() {
                let id = LiteralId::new(index);
                assert_eq!(heap.macro_literal(mac, id), Some(*literal));
                assert_eq!(heap.macro_literal(plain, id), None);
            }
            assert_eq!(heap.macro_literal(mac, LiteralId::new(2)), None);
            collect_from(&mut heap, &[mac, plain]);
        }
        let pair = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        for other in [pair, TaggedValue::FALSE, heap.alloc_real(0.5)] {
            assert!(!heap.is_macro(other) && heap.get_macro(other).is_none());
            assert_eq!(heap.macro_literal(other, LiteralId::new(0)), None);
        }
    }

    /// The header's count and the set's word keep the whole of 32 bits.
    #[test]
    fn a_macros_ids_keep_their_bits() {
        let mut heap = Heap::new();
        let mac = heap.alloc_macro(compiled_macro(None), vec![]);
        let (id, ..) = heap.macro_words(mac).unwrap();
        let set = ScopeSetId::from_bits(u32::MAX);
        let wide = heap.alloc_macro_over(id, TaggedValue::FALSE, set, u32::MAX);
        assert_eq!(
            heap.macro_words(wide),
            Some((id, TaggedValue::FALSE, set, u32::MAX))
        );
    }
}
