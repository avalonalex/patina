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
//!
//! **The table is weak** (SD2 and ruling 8 on #782): no marking takes it for
//! a root. A major drops the entries of the symbols it found dead
//! ([`Heap::dead_interned`], step 6 of its epilogue, and
//! [`InternTable::remove`]), so a name interned again makes a new symbol, of
//! the same hash. What a program can see of that is nothing, by three rules:
//! whatever holds a symbol's word is traced, or holds it for no longer than
//! a call beneath which nothing collects; an ephemeron holds an interned key
//! as an ordinary field ([`Heap::is_strong_key`]), so that no program sees
//! one broken whose key it can make again; and a symbol's hash is its
//! name's. `docs/GC_DESIGN.md` §9.2 has the rules, and the tests that hold
//! them.

use std::hash::{BuildHasher, RandomState};
use std::rc::Rc;

use super::block_pairs::collector_out;
use super::host_payloads::HostPayload;
use super::layouts::{LongSymbol, Symbol};
use super::{GC_CHECK, Heap};
use crate::tagged_value::TaggedValue;
use patina_gc::space::blocks::SMALL_MAX;
use patina_gc::{Address, HostId, Word};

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
pub(super) struct Slot {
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

    /// Whether the table holds `symbol`, whose name is `name`. It compares
    /// words, and reads no symbol.
    fn holds(&self, name: &str, symbol: TaggedValue) -> bool {
        self.find(self.hash(name), |held| held == symbol).is_some()
    }

    /// Add `symbol`, whose name's keyed hash is `hash` and which the table
    /// does not hold.
    fn insert(&mut self, hash: u64, symbol: TaggedValue) {
        if (self.len + 1) * 4 > self.slots.len() * 3 {
            self.resize((self.slots.len() * 2).max(FIRST));
        }
        Self::place(&mut self.slots, Slot { hash, symbol });
        self.len += 1;
    }

    /// Forget the symbols of `dead`, slots of this table: each is found by
    /// its hash and its word, no name read, since a major has freed them,
    /// and the entries of its probe that follow it move up into its place. A
    /// table left at most an eighth full, as a burst of names leaves one, is
    /// made again at the size that holds what is left half full.
    pub(super) fn remove(&mut self, dead: &[Slot]) {
        for slot in dead {
            self.remove_one(*slot);
        }
        let size = (self.len * 2).next_power_of_two().max(FIRST);
        if !dead.is_empty() && size * 4 <= self.slots.len() {
            self.resize(size);
        }
    }

    fn remove_one(&mut self, dead: Slot) {
        let mask = self.slots.len() - 1;
        let mut hole = dead.hash as usize & mask;
        while self.slots[hole].symbol != dead.symbol {
            assert!(!self.slots[hole].is_empty(), "a slot of this table");
            hole = (hole + 1) & mask;
        }
        let mut next = (hole + 1) & mask;
        while !self.slots[next].is_empty() {
            // It moves unless its probe starts after the hole.
            let home = self.slots[next].hash as usize & mask;
            if next.wrapping_sub(home) & mask >= next.wrapping_sub(hole) & mask {
                self.slots[hole] = self.slots[next];
                hole = next;
            }
            next = (next + 1) & mask;
        }
        self.slots[hole] = EMPTY;
        self.len -= 1;
    }

    /// Make the table one of `size` slots, over the same symbols.
    fn resize(&mut self, size: usize) {
        let old = std::mem::replace(&mut self.slots, vec![EMPTY; size]);
        for slot in old.into_iter().filter(|slot| !slot.is_empty()) {
            Self::place(&mut self.slots, slot);
        }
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

/// The name of the symbol at `start`, whose header is `header`.
///
/// # Safety
///
/// `start` is the first byte of a [`Symbol`] of a heap's blocks, with its
/// reservation's provenance, and nothing frees it for `'a`.
#[inline(always)]
unsafe fn name_at<'a>(start: std::ptr::NonNull<u8>, header: u64) -> &'a str {
    // SAFETY: the caller's: a symbol holds as many bytes after its hash as
    // its header says, which `alloc_symbol` copied from a `str` and nothing
    // writes again.
    unsafe {
        let name = start.byte_add(NAME).as_ptr();
        std::str::from_utf8_unchecked(std::slice::from_raw_parts(name, (header >> 16) as usize))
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

    /// The slots of the interned symbols `live` answers dead, for
    /// [`InternTable::remove`] to drop once the heap is not borrowed. It
    /// allocates where there is one.
    pub(super) fn dead_interned(&self, mut live: impl FnMut(TaggedValue) -> bool) -> Vec<Slot> {
        (self.intern_table.slots.iter())
            .filter(|slot| !slot.is_empty() && !live(slot.symbol))
            .copied()
            .collect()
    }

    /// Whether `value` is a symbol the heap's intern table holds.
    pub(crate) fn is_interned_symbol(&self, value: TaggedValue) -> bool {
        self.get_symbol_name(value)
            .is_some_and(|name| self.intern_table.holds(name, value))
    }

    /// Whether an ephemeron whose key is `key` holds it as an ordinary
    /// field: an interned symbol, which a program can make again from its
    /// name (ruling 8 on #782). For the markings: a major has the heap's
    /// collector out, so this reads the symbol by the reservation's base,
    /// where [`Heap::is_interned_symbol`] asks the collector.
    ///
    /// # Safety
    ///
    /// `key` is a word of this heap that no collection has freed: the key of
    /// an ephemeron marking reached and nothing has broken, whose key every
    /// earlier major marked.
    ///
    /// # Panics
    ///
    /// Where `key`'s address is outside the heap's reservation.
    pub(super) unsafe fn is_strong_key(&self, key: TaggedValue) -> bool {
        use super::block_objects::{HEADER_CODE, LONG_SYMBOL, SYMBOL};
        if !key.is_block_object() {
            return false;
        }
        let address = Address::of_word(key.to_word()).get();
        assert!(
            self.reservation_range.contains(&address),
            "an ephemeron's key outside the heap's reservation"
        );
        // SAFETY: an address of the reservation, 16-aligned
        // (`Address::of_word`), of an object the caller promises is there,
        // so its header, the first word of every block object under `111`,
        // is initialized, and a marking writes no object.
        let (start, header) = unsafe {
            let start = self
                .reservation_base
                .with_addr(std::num::NonZeroUsize::new_unchecked(address));
            (start, start.cast::<u64>().read())
        };
        match header & HEADER_CODE {
            SYMBOL => {
                // SAFETY: a symbol, by its header, whose name follows its
                // hash, as `Heap::get_symbol_name` reads it.
                let name = unsafe { name_at(start, header) };
                self.intern_table.holds(name, key)
            }
            LONG_SYMBOL => {
                // SAFETY: a long symbol, by its header: its third word is
                // its payload's id, which `alloc_symbol` wrote.
                let id = unsafe { start.byte_add(LONG_NAME).cast::<u64>().read() };
                HostId::from_word(Word::from_raw(id)).is_some_and(|id| {
                    self.intern_table
                        .holds(&self.handles.payloads().name(id), key)
                })
            }
            _ => false,
        }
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
                let at = Address::of_word(tv.to_word());
                name_at(self.regions().ptr_in_data(at), header)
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
        let held: Vec<_> = symbols.iter().map(|(_, symbol)| *symbol).collect();
        collect_from(&mut heap, &held);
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
    /// sweep, of an interned symbol and of one no table holds alike. A live
    /// symbol's is kept with it.
    #[test]
    fn a_dead_long_names_payload_is_dropped_by_the_drain_not_the_sweep() {
        let shared: SharedHeap = crate::new_shared_heap();
        let name = "n".repeat(INLINE_MAX + 1);
        let (kept, dead) = {
            let mut heap = shared.borrow_mut();
            heap.intern_symbol(&"d".repeat(INLINE_MAX + 1));
            (heap.intern_symbol(&name), heap.alloc_symbol(&name))
        };
        assert_eq!(shared.borrow().host_payload_counts().0, 3);
        collect_from(&mut shared.borrow_mut(), &[kept]);
        assert_freed(&shared.borrow(), dead, "the symbol no root reaches");
        assert_eq!(shared.borrow().host_payload_counts(), (3, 2));
        finalize_after_collection(&shared);
        assert_eq!(shared.borrow().host_payload_counts(), (1, 0));
        assert_eq!(shared.borrow().get_symbol_name(kept), Some(&*name));
    }

    /// A collection drops the entries of the symbols nothing holds and no
    /// other: each held one is still found by its name, and each dropped one
    /// is made again, another object of the same hash. The table gives back
    /// what a burst of names took.
    #[test]
    fn a_collection_prunes_the_symbols_nothing_holds() {
        let count = if cfg!(miri) { 60 } else { 3 * FIRST };
        let mut heap = Heap::new();
        let name = |i: usize| format!("name-{i}");
        let made: Vec<_> = (0..count).map(|i| heap.intern_symbol(&name(i))).collect();
        let grown = heap.intern_table.slots.len();
        let held: Vec<_> = made.iter().copied().step_by(7).collect();
        collect_from(&mut heap, &held);
        assert_eq!(heap.stats().symbols, held.len());
        for i in 0..count {
            let hash = symbol_name_hash(&name(i));
            if i % 7 == 0 {
                assert_eq!(heap.get_symbol_name(made[i]), Some(&*name(i)));
                assert_eq!(heap.intern_symbol(&name(i)), made[i]);
            } else {
                let keyed = heap.intern_table.hash(&name(i));
                assert_eq!(heap.interned(keyed, &name(i)), None, "{i} was dropped");
                let again = heap.intern_symbol(&name(i));
                assert_eq!(heap.symbol_hash(again), Some(hash));
            }
        }
        assert_eq!(heap.stats().symbols, count);
        collect_from(&mut heap, &[]);
        assert_eq!(heap.stats().symbols, 0);
        assert!(heap.intern_table.slots.len() == FIRST && grown >= FIRST);
    }

    /// The table against a model of it, through random inserts and removals
    /// by batches, over hashes of few values so that the probes run long and
    /// wrap: what is held is found, what is not is not.
    #[test]
    fn removals_keep_every_probe_whole() {
        let rounds = if cfg!(miri) { 4 } else { 200 };
        let mut table = InternTable::new();
        let mut model: std::collections::BTreeMap<i64, u64> = Default::default();
        let (mut state, mut next) = (1u64, 0i64);
        let mut random = |below: u64| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) % below
        };
        for _ in 0..rounds {
            for _ in 0..random(80) {
                // Sixty homes about the table's end.
                let hash = (FIRST as u64 - 30 + random(60)) | (random(4) << 32);
                table.insert(hash, TaggedValue::fixnum(next));
                model.insert(next, hash);
                next += 1;
            }
            let dead: Vec<_> = (model.iter())
                .filter(|_| random(2) == 0)
                .map(|(&n, &hash)| Slot {
                    hash,
                    symbol: TaggedValue::fixnum(n),
                })
                .collect();
            table.remove(&dead);
            for slot in &dead {
                model.remove(&slot.symbol.as_fixnum().unwrap());
                assert_eq!(table.find(slot.hash, |held| held == slot.symbol), None);
            }
            assert_eq!(table.len(), model.len());
            for (&n, &hash) in &model {
                let symbol = TaggedValue::fixnum(n);
                assert_eq!(table.find(hash, |held| held == symbol), Some(symbol));
            }
        }
    }

    /// An ephemeron keyed by an interned symbol keeps it, of a short name
    /// and of a long one, though nothing else holds the key: a program would
    /// make the key again from its name, and find the ephemeron broken
    /// (ruling 8 on #782). One keyed by a symbol no table holds is broken as
    /// any other.
    #[test]
    fn an_ephemeron_holds_an_interned_key() {
        let mut heap = Heap::new();
        let long = "k".repeat(INLINE_MAX + 1);
        let keys = [
            heap.intern_symbol("key"),
            heap.intern_symbol(&long),
            heap.alloc_symbol("key"),
            heap.alloc_symbol(&long),
        ];
        let made = keys.map(|key| {
            let datum = heap.alloc_pair(key, TaggedValue::fixnum(1));
            (heap.alloc_ephemeron(key, datum), datum)
        });
        let roots = made.map(|(ephemeron, _)| ephemeron);
        for _ in 0..2 {
            collect_from(&mut heap, &roots);
            for (i, (ephemeron, datum)) in made.into_iter().enumerate() {
                let pair = (i < 2).then_some((keys[i], datum));
                assert_eq!(heap.ephemeron_state(ephemeron), Some(pair), "key {i}");
            }
        }
        assert_eq!(heap.intern_symbol("key"), keys[0]);
        assert_eq!(heap.intern_symbol(&long), keys[1]);
        collect_from(&mut heap, &[]);
        assert_eq!(heap.stats().symbols, 0, "with their ephemerons");
    }
}
