//! Symbols in the collector's blocks, and the heap's intern table (GC stage
//! 5c.6, #1055; `PRD/GC_PRD.md` §6, §9.5 and §9.8).
//!
//! **The object.** A header, whose length is the name's in bytes, the name's
//! hash ([`symbol_name_hash`]), and the name in UTF-8, in the non-moving
//! space: a symbol is allocated old, since most live as long as the program.
//! A name too long for the space, over [`INLINE_MAX`] bytes, is a host
//! payload instead (E8 on #1055), and its symbol a header, the hash and the
//! entry's id. Every word is written as the object is made, and never again,
//! so both kinds are `never_barrier`, and a name can be lent for as long as
//! the heap is borrowed: only `&mut Heap` allocates, collects or sweeps.
//!
//! **The word.** The object's address under the tag `111`, read as `1111` by
//! its header, as the other headered kinds' (`heap/block_objects.rs`).
//!
//! **The intern table** ([`InternTable`]) finds a name's one symbol. It holds
//! words alone, with a piece of each name's *keyed* hash, seeded per heap
//! (ruling 8 (4) on #782): the hash a symbol holds is fixed, so a program
//! could choose names that collide under it. It names no symbol made outside
//! it: a relinked spelling's (#837) and a prompt tag's name are symbols no
//! table holds.

use std::hash::{BuildHasher, RandomState};
use std::rc::Rc;

use super::block_pairs::collector_out;
use super::host_payloads::HostPayload;
use super::layouts::{LongSymbol, Symbol};
use super::{GC_CHECK, Heap};
use crate::tagged_value::TaggedValue;
use patina_gc::space::blocks::SMALL_MAX;
use patina_gc::{Address, HostId};

/// The byte offsets of a symbol's words after its header.
const HASH: usize = std::mem::offset_of!(Symbol, hash);
const NAME: usize = size_of::<Symbol>();
const LONG_NAME: usize = std::mem::offset_of!(LongSymbol, name);

// The hash is the word `Heap::headered` answers beside the header, in both
// kinds, and the name the bytes after it.
const _: () = {
    assert!(HASH == 8 && NAME == 16);
    assert!(std::mem::offset_of!(LongSymbol, hash) == 8 && LONG_NAME == 16);
};

/// The longest name a symbol holds in place.
pub(super) const INLINE_MAX: usize = SMALL_MAX - NAME;

/// What a symbol of a long name takes in the blocks.
pub(crate) const LONG_BYTES: usize = match LongSymbol::LAYOUT.size_for(0) {
    Some(bytes) => bytes,
    None => panic!("a fixed-size kind"),
};

/// What a symbol of a name of `len` bytes takes in the blocks.
pub(crate) const fn symbol_bytes(len: usize) -> usize {
    if len > INLINE_MAX {
        return LONG_BYTES;
    }
    match Symbol::LAYOUT.size_for(len) {
        Some(bytes) => bytes,
        None => panic!("a name the header can count"),
    }
}

/// What a symbol of a name of `len` bytes is charged: a long name's entry
/// holds the name for it.
pub(super) const fn charged_bytes(len: usize) -> usize {
    symbol_bytes(len) + if len > INLINE_MAX { len } else { 0 }
}

/// A symbol's hash, of its name: FNV-1a over the name's characters, with a
/// fixed seed, so that it is the same in every run and every heap, and the
/// same for a symbol made again from its name after a collection took it
/// (`PRD/GC_PRD.md` §9.8, row 11). It is what `equal?` hashing always gave a
/// symbol; the symbol holds it, so neither hash reads the name. A program
/// can choose names that collide, as it can choose strings; the intern
/// table is not indexed by it.
pub(super) fn symbol_name_hash(name: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325; // FNV offset basis
    for c in name.chars() {
        h ^= c as u64;
        h = h.wrapping_mul(0x100000001b3); // FNV prime
    }
    h
}

/// The heap's intern table: open addressing with linear probing over a
/// power of two of slots, at most three quarters of them used.
#[derive(Debug)]
pub(super) struct InternTable {
    slots: Vec<Slot>,
    len: usize,
    /// The heap's own key: std's, drawn at random for each table.
    key: RandomState,
}

/// A slot: an interned symbol's word and its name's keyed hash, or an empty
/// one, whose word is `()`. The hash spares a probe the read of a name
/// that differs, and a growth every name.
#[derive(Clone, Copy, Debug)]
struct Slot {
    hash: u64,
    symbol: TaggedValue,
}

const EMPTY: Slot = Slot {
    hash: 0,
    symbol: TaggedValue::NULL,
};

impl Slot {
    fn is_empty(self) -> bool {
        self.symbol == TaggedValue::NULL
    }
}

/// The slots a table's first symbol makes room for: a session interns the
/// standard library's names, over a thousand.
const FIRST: usize = 2048;

impl InternTable {
    pub(super) fn new() -> Self {
        InternTable {
            slots: Vec::new(),
            len: 0,
            key: RandomState::new(),
        }
    }

    /// The symbols the table holds.
    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// The symbols the table holds, in no order.
    pub(super) fn symbols(&self) -> impl Iterator<Item = TaggedValue> + '_ {
        (self.slots.iter())
            .filter(|slot| !slot.is_empty())
            .map(|slot| slot.symbol)
    }

    /// Forget every symbol: the teardown's.
    pub(super) fn clear(&mut self) {
        self.slots = Vec::new();
        self.len = 0;
    }

    fn hash(&self, name: &str) -> u64 {
        self.key.hash_one(name)
    }

    /// The symbol of keyed hash `hash` whose name `named` accepts.
    #[inline]
    fn find(&self, hash: u64, named: impl Fn(TaggedValue) -> bool) -> Option<TaggedValue> {
        let mask = self.slots.len().checked_sub(1)?;
        let mut at = hash as usize & mask;
        loop {
            let slot = self.slots[at];
            if slot.is_empty() {
                return None;
            }
            if slot.hash == hash && named(slot.symbol) {
                return Some(slot.symbol);
            }
            at = (at + 1) & mask;
        }
    }

    /// Add `symbol`, whose name's keyed hash is `hash` and which the table
    /// does not hold.
    fn insert(&mut self, hash: u64, symbol: TaggedValue) {
        if (self.len + 1) * 4 > self.slots.len() * 3 {
            let size = (self.slots.len() * 2).max(FIRST);
            let old = std::mem::replace(&mut self.slots, vec![EMPTY; size]);
            for slot in old.into_iter().filter(|slot| !slot.is_empty()) {
                Self::place(&mut self.slots, slot);
            }
        }
        Self::place(&mut self.slots, Slot { hash, symbol });
        self.len += 1;
    }

    /// Put `slot` in the first empty one of its probe.
    fn place(slots: &mut [Slot], slot: Slot) {
        let mask = slots.len() - 1;
        let mut at = slot.hash as usize & mask;
        while !slots[at].is_empty() {
            at = (at + 1) & mask;
        }
        slots[at] = slot;
    }
}

impl Heap {
    /// Intern a symbol (returns existing if already interned)
    pub fn intern_symbol(&mut self, name: &str) -> TaggedValue {
        let hash = self.intern_table.hash(name);
        if let Some(symbol) = self.interned(hash, name) {
            return symbol;
        }
        let symbol = self.alloc_symbol(name);
        self.intern_table.insert(hash, symbol);
        symbol
    }

    /// The interned symbol named `name`, whose keyed hash is `hash`.
    #[inline]
    fn interned(&self, hash: u64, name: &str) -> Option<TaggedValue> {
        self.intern_table
            .find(hash, |symbol| self.get_symbol_name(symbol) == Some(name))
    }

    /// Whether `value` is a symbol the heap's intern table holds.
    pub(crate) fn is_interned_symbol(&self, value: TaggedValue) -> bool {
        self.get_symbol_name(value)
            .is_some_and(|name| self.interned(self.intern_table.hash(name), name) == Some(value))
    }

    /// A symbol object named `name`, with its name's hash
    /// ([`symbol_name_hash`]): the one constructor of a symbol, interned by
    /// its caller or by none.
    ///
    /// # Panics
    ///
    /// While a collection has the collector out.
    pub(super) fn alloc_symbol(&mut self, name: &str) -> TaggedValue {
        let bytes = symbol_bytes(name.len());
        let long = name.len() > INLINE_MAX;
        let charged = charged_bytes(name.len());
        self.note_alloc(charged);
        self.block_objects_since_gc += 1;
        self.block_bytes_since_gc += charged;
        let Some(region) = self.region.as_ref() else {
            collector_out()
        };
        let start = region.alloc_old(&self.mutator, bytes);
        let (header, id) = if long {
            let id = (self.handles.payloads()).register(HostPayload::Name(Rc::from(name)));
            (LongSymbol::LAYOUT.header_word(0), Some(id))
        } else {
            (Symbol::LAYOUT.header_word(name.len() as u64), None)
        };
        // SAFETY: initializing stores into the `bytes` bytes `alloc_old`
        // just took for this heap's carrier: 16-aligned, of the data,
        // reached through the reservation's provenance, and named by no word
        // until this one is made. The last word is written first, fixnum 0,
        // since the name, or a long one's id, need not reach the granule's
        // end; `bytes` is the layout's size for the name, so every store is
        // inside it.
        unsafe {
            let words = start.cast::<u64>();
            words.byte_add(bytes - 8).write(0);
            words.byte_add(bytes - 16).write(0);
            words.write(header.expect("a symbol's header").raw());
            words.byte_add(HASH).write(symbol_name_hash(name));
            match id {
                Some(id) => words.byte_add(LONG_NAME).write(id.to_word().raw()),
                None => start
                    .byte_add(NAME)
                    .copy_from_nonoverlapping(std::ptr::NonNull::from(name).cast(), name.len()),
            }
        }
        let symbol = self.object_word(start);
        if let Some(id) = id {
            self.handles.payloads().set_owner(id, symbol);
        }
        #[cfg(feature = "gc-census")]
        self.census_alloc_block(symbol, crate::census::imp::V_SYMBOL, charged, bytes);
        symbol
    }

    /// The name of the symbol `tv`, or `None` if it is none.
    #[inline]
    pub fn get_symbol_name(&self, tv: TaggedValue) -> Option<&str> {
        let (header, _) = self.headered(tv)?;
        if header & super::block_objects::HEADER_CODE == super::block_objects::SYMBOL {
            // SAFETY: a symbol of this heap, by its header, which holds as
            // many bytes of UTF-8 after its hash as the header says
            // (`alloc_symbol` copied them from a `str`). Nothing writes them
            // again, and nothing frees them while the heap is borrowed.
            return Some(unsafe {
                let at = Address::new(Address::of_word(tv.to_word()).get() + NAME);
                let bytes = std::slice::from_raw_parts(
                    self.regions().ptr_in_data(at).as_ptr(),
                    (header >> 16) as usize,
                );
                std::str::from_utf8_unchecked(bytes)
            });
        }
        self.long_name(tv)
    }

    /// [`Heap::get_symbol_name`] for a symbol of a long name, or none.
    #[cold]
    #[inline(never)]
    fn long_name(&self, tv: TaggedValue) -> Option<&str> {
        let id = self.long_name_id(tv)?;
        let name = self.handles.payloads().name(id);
        // SAFETY: the entry's `Rc` holds the name, and only the drain and
        // the teardown drop an entry, each through `&mut Heap`.
        Some(unsafe { &*Rc::as_ptr(&name) })
    }

    /// The payload of the symbol `tv`'s name, if its name is a long one.
    pub(super) fn long_name_id(&self, tv: TaggedValue) -> Option<HostId> {
        let (header, _) = self.headered(tv)?;
        if header & super::block_objects::HEADER_CODE != super::block_objects::LONG_SYMBOL {
            return None;
        }
        let at = Address::new(Address::of_word(tv.to_word()).get() + LONG_NAME);
        HostId::from_word(self.regions().word_slot(at).load())
    }

    /// The hash the symbol `tv` holds, or `None` if it is none.
    #[inline]
    pub(super) fn symbol_hash(&self, tv: TaggedValue) -> Option<u64> {
        use super::block_objects::{HEADER_CODE, LONG_SYMBOL, SYMBOL};
        let (header, hash) = self.headered(tv)?;
        matches!(header & HEADER_CODE, SYMBOL | LONG_SYMBOL).then(|| {
            let hash = hash.load();
            debug_assert!(!GC_CHECK || hash != patina_gc::GC_POISON);
            hash.raw()
        })
    }

    /// Whether `a` and `b`, two words that differ, are symbols of one name:
    /// one at least is a symbol no table holds, since two interned ones
    /// would be one word. `equal?`'s answer for two symbols, and `eqv?`'s.
    #[cold]
    pub(super) fn are_namesakes(&self, a: TaggedValue, b: TaggedValue) -> bool {
        let name = self.get_symbol_name(a);
        name.is_some() && name == self.get_symbol_name(b)
    }

    /// `eqv?` of `a` and `b`, two objects that are not one, of which at
    /// least one is no arena object: a symbol and an identifier are one if
    /// the identifier's name is the symbol, since each spelling is one
    /// interned symbol (#790). A relinked identifier's name is a symbol no
    /// table holds, which shares its spelling with the symbol quote
    /// stripping interns, so its spelling is compared.
    #[cold]
    pub(super) fn names_eqv(&self, a: TaggedValue, b: TaggedValue) -> bool {
        let names = |symbol, other| {
            (self.identifier(other)).is_some_and(|data| {
                data.name == symbol || (data.relinked && self.are_namesakes(data.name, symbol))
            })
        };
        if a.is_block_object() && b.is_block_object() {
            self.are_namesakes(a, b)
        } else if a.is_block_object() {
            names(a, b)
        } else {
            names(b, a)
        }
    }

    /// Check if value is a symbol
    #[inline]
    pub fn is_symbol(&self, tv: TaggedValue) -> bool {
        use super::block_objects::{HEADER_CODE, LONG_SYMBOL, SYMBOL};
        self.headered(tv)
            .is_some_and(|(header, _)| matches!(header & HEADER_CODE, SYMBOL | LONG_SYMBOL))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::finalize::finalize_after_collection;
    use crate::heap::sentinels::assert_freed;
    use crate::heap::trace_sentinels::collect_from;
    use crate::{ScopeSet, SharedHeap};

    /// A name of every length about the granule's and the longest one held
    /// in place reads back, from a header's count or a payload, with its
    /// hash, and interns to the one word. The last byte of each is one a
    /// character of several bytes ends in, so a name cut short is no
    /// UTF-8.
    #[test]
    fn a_name_of_any_length_reads_back() {
        let mut heap = Heap::new();
        let mut symbols = Vec::new();
        for len in (2..=34).chain([INLINE_MAX - 1, INLINE_MAX, INLINE_MAX + 1, 3 * INLINE_MAX]) {
            let name = format!("{}λ", "a".repeat(len - 2));
            assert_eq!(name.len(), len);
            let symbol = heap.intern_symbol(&name);
            assert!(heap.is_symbol(symbol) && symbol.is_block_object());
            assert_eq!(heap.long_name_id(symbol).is_some(), len > INLINE_MAX);
            symbols.push((name, symbol));
        }
        symbols.push((String::new(), heap.intern_symbol("")));
        collect_from(&mut heap, &[]);
        for (name, symbol) in &symbols {
            assert_eq!(heap.get_symbol_name(*symbol), Some(name.as_str()));
            assert_eq!(heap.symbol_hash(*symbol), Some(symbol_name_hash(name)));
            assert_eq!(heap.intern_symbol(name), *symbol);
        }
        assert_eq!(heap.stats().symbols, symbols.len());
    }

    /// The table finds each of its names across every growth, and answers
    /// none for a name it was not given.
    #[test]
    fn the_table_finds_every_name_as_it_grows() {
        let count = if cfg!(miri) { 200 } else { 3 * FIRST };
        let mut heap = Heap::new();
        let before = heap.stats().symbols;
        let symbols: Vec<_> = (0..count)
            .map(|i| heap.intern_symbol(&format!("name-{i}")))
            .collect();
        assert_eq!(heap.stats().symbols, before + count);
        assert!(heap.intern_table.slots.len().is_power_of_two());
        for (i, symbol) in symbols.iter().enumerate() {
            assert_eq!(heap.intern_symbol(&format!("name-{i}")), *symbol);
        }
        assert_eq!(
            heap.stats().symbols,
            before + count,
            "each found, none made"
        );
        let absent = "name";
        assert_eq!(heap.interned(heap.intern_table.hash(absent), absent), None);
    }

    /// A symbol no table holds is `eqv?` and `equal?` to one of its name,
    /// and is not the interned one; a symbol and an identifier are `eqv?`
    /// where the identifier's name is the symbol, or its relinked spelling
    /// the symbol's; and neither is one with an object of another kind.
    #[test]
    fn symbols_and_identifiers_compare_by_name() {
        let mut heap = Heap::new();
        let interned = heap.intern_symbol("x");
        let alone = heap.alloc_symbol("x");
        let other = heap.intern_symbol("y");
        let written = heap.alloc_identifier("x".into(), ScopeSet::new());
        let relinked = heap.alloc_relinked_identifier(alone, ScopeSet::new());
        let bytes = heap.alloc_bytevector(b"x".to_vec());
        assert!(heap.is_interned_symbol(interned) && !heap.is_interned_symbol(alone));
        for (a, b, eqv, equal) in [
            (interned, alone, true, true),
            (interned, other, false, false),
            (alone, other, false, false),
            (interned, written, true, false),
            (interned, relinked, true, false),
            (alone, relinked, true, false),
            (alone, written, false, false),
            (other, written, false, false),
            (other, relinked, false, false),
            (interned, bytes, false, false),
        ] {
            for (a, b) in [(a, b), (b, a)] {
                assert_eq!(heap.values_eqv(a, b), eqv, "eqv? {a:?} {b:?}");
                assert_eq!(heap.values_equal(a, b), equal, "equal? {a:?} {b:?}");
            }
        }
    }

    /// A long name's payload, as the other host payloads: queued by the
    /// collection that finds its symbol dead, dropped by the drain, not the
    /// sweep. An interned symbol's is kept with it.
    #[test]
    fn a_dead_long_names_payload_is_dropped_by_the_drain_not_the_sweep() {
        let shared: SharedHeap = crate::new_shared_heap();
        let name = "n".repeat(INLINE_MAX + 1);
        let (kept, dead) = {
            let mut heap = shared.borrow_mut();
            (heap.intern_symbol(&name), heap.alloc_symbol(&name))
        };
        assert_eq!(shared.borrow().host_payload_counts().0, 2);
        collect_from(&mut shared.borrow_mut(), &[]);
        assert_freed(&shared.borrow(), dead, "the symbol no root reaches");
        assert_eq!(shared.borrow().host_payload_counts(), (2, 1));
        finalize_after_collection(&shared);
        assert_eq!(shared.borrow().host_payload_counts(), (1, 0));
        assert_eq!(shared.borrow().get_symbol_name(kept), Some(&*name));
    }
}
