//! `CodeObject` — the compiled representation of a single Scheme procedure.
//!
//! See VM_ISA.md §2.3.

use super::instruction::Instruction;
use patina_core::LinkTable;
use patina_core::core_expr::Symbol;
use patina_core::error::SourceLocation;
use patina_core::tagged_value::TaggedValue;
use patina_core::{Trace, TraceThroughRc};
use std::cell::Cell;
use std::fmt;
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, Ordering};

/// Identifies a `CodeObject`: a slot in one `VmState`'s code store, and the
/// generation of the code in it.
///
/// The VM gives code a slot when it loads it (`VmState::load_unit`), and a
/// slot whose code has been let go is given to later code, with the next
/// generation. The store therefore grows with the code loaded at once rather
/// than with all the code ever compiled (#352), and an id naming code that
/// has gone finds nothing rather than whatever took its slot: a lookup checks
/// the generation. A slot that has used every generation is not given out
/// again, so ids never repeat.
///
/// Before it is loaded, code is named by a [`CodeObjectId::label`], which
/// `MakeClosure` in the code around it uses too; loading replaces both. A
/// label is never in a store.
///
/// The slot is the low 32 bits and the generation the high 32, so a
/// first-generation id is its slot. A heap `VmClosure` holds the id as a
/// plain `u64`, and `patina_core::debug_format` prints it the way `Display`
/// does here.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct CodeObjectId(pub u64);

impl CodeObjectId {
    /// The generation labels are made in, which no loaded code has.
    const LABEL_GENERATION: u32 = u32::MAX;

    /// The id of generation `generation` of slot `slot`.
    #[inline(always)]
    pub fn new(slot: u32, generation: u32) -> Self {
        CodeObjectId((u64::from(generation) << 32) | u64::from(slot))
    }

    /// A name for code the compiler has not handed to a VM yet, distinct from
    /// every other label made in this compilation.
    pub fn label() -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        // Wrapping is harmless: a label only has to differ from the others in
        // its own compilation.
        CodeObjectId::new(
            COUNTER.fetch_add(1, Ordering::Relaxed),
            Self::LABEL_GENERATION,
        )
    }

    /// The slot this id names in its `VmState`'s code store.
    #[inline(always)]
    pub fn index(self) -> usize {
        self.0 as u32 as usize
    }

    /// Which of the code objects its slot has held this one is.
    #[inline(always)]
    pub fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }

    /// The id of the code its slot holds next, or `None` when the slot has
    /// used every generation and must not be given out again.
    pub fn next_generation(self) -> Option<Self> {
        let generation = self.generation().checked_add(1)?;
        (generation != Self::LABEL_GENERATION)
            .then(|| CodeObjectId::new(self.index() as u32, generation))
    }
}

/// `12` for the first code in slot 12, `12.3` for its fourth, and a label as
/// its number.
impl fmt::Display for CodeObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.generation() {
            0 | Self::LABEL_GENERATION => write!(f, "{}", self.index()),
            generation => write!(f, "{}.{}", self.index(), generation),
        }
    }
}

impl fmt::Debug for CodeObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.generation() == Self::LABEL_GENERATION {
            write!(f, "CodeObjectId(label {self})")
        } else {
            write!(f, "CodeObjectId({self})")
        }
    }
}

/// Index into `CodeObject::constants`.
pub type ConstIdx = u16;

/// Arity descriptor for a compiled procedure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arity {
    /// Exactly `n` arguments required.
    Fixed(u16),
    /// At least `n` arguments; excess are collected into a rest list.
    /// `Variadic(0)` accepts any number of arguments.
    Variadic(u16),
}

impl Arity {
    pub fn accepts(&self, n: usize) -> bool {
        match self {
            Arity::Fixed(k) => n == *k as usize,
            Arity::Variadic(k) => n >= *k as usize,
        }
    }
}

/// The compiled representation of a Scheme procedure (top-level or lambda).
///
/// A `CodeObject` is immutable after compilation and may be shared between
/// closures that share the same code but different captured environments.
///
/// Its trace (derived, #686) reports its constants, every heap value its
/// instructions can load: pinned, since a code object is shared through `Rc`
/// and never written, until stage 4e makes its constants a descriptor's. The
/// VM traces each loaded one from its code store ([`TraceThroughRc`]): a
/// form's code stays there only while a frame, a captured continuation or a
/// live closure can still run it (#338). Its link table, `links`, is not
/// traced from the store, but by code id (#836).
#[derive(Debug, Clone, Trace)]
pub struct CodeObject {
    /// Its slot and generation once loaded, a label before (see
    /// `CodeObjectId`).
    #[trace(skip, reason = "a code id")]
    pub id: CodeObjectId,

    /// Inferred or declared name (for stack traces and error messages).
    pub name: Option<Symbol>,

    /// The instruction stream.
    #[trace(
        skip,
        reason = "opcodes and register numbers; an immediate operand is a value that fits in the word, never a heap reference, which goes in `constants`"
    )]
    pub instructions: Vec<Instruction>,

    /// Constant pool: literals too large to inline in `LoadImmediate`
    /// (heap-allocated strings, exact rationals, etc.).
    pub constants: Vec<TaggedValue>,

    /// Total registers needed by this frame (assigned by Pass 4).
    #[trace(skip, reason = "a count")]
    pub num_regs: u16,

    /// Arity (fixed or variadic).
    #[trace(skip, reason = "argument counts")]
    pub arity: Arity,

    /// Maps instruction indices to source locations for error reporting.
    /// Sorted by pc; binary-search to resolve. An entry of no location
    /// (#792) marks code that has none, where an instruction would
    /// otherwise take the location before it.
    #[trace(skip, reason = "source positions")]
    pub source_map: Vec<(usize, Option<SourceLocation>)>,

    /// The possible register roots of a frame suspended at each pc, after
    /// completed expression temporaries have been retired (#423): a dense
    /// index into the unit's deduplicated bitsets (#905, [`RegisterMaps`]).
    /// Locals stay conservative. A collection's walk of the frames reports
    /// the included slots and clears the excluded ones, and a continuation
    /// capture clears them in its copy (#906); normal dispatch does no work
    /// for these maps. Hand-built code uses `None` to retain every slot.
    #[trace(skip, reason = "liveness bitsets, which hold no values")]
    pub register_roots: Option<RegisterMaps>,

    /// The unit's link table (#836): the spelling of each global operand
    /// (`LoadGlobal`, `StoreGlobal`, `Define`, `CallPrimitive` and the
    /// inline opcodes carry an index into it), made by pass 5 and shared by
    /// every member of the unit through this one `Rc`, and an entry beside
    /// each for the record it links, linked by `VmState::load_unit` in the
    /// namespace the unit was compiled in, before any read goes through it.
    /// Code with no global operand, the runtime's stubs among it, has an
    /// empty one; a stub's is never linked, and a table compiled and never
    /// loaded (`--dump`, the disassembler) serves its names alone.
    #[trace(
        skip,
        reason = "traced by its unit's code id (`VmState::trace_code_ids`), when a frame, a marked closure or the running code names the unit, never from the code store (4b's start decision 3)"
    )]
    pub links: Rc<LinkTable>,

    /// How many live VM closures run this code (#338). A frame holds its code
    /// itself, so the `Rc` count says whether a frame needs it; a closure names
    /// its code by id, so this is what says a closure does. Counted up where
    /// `MakeClosure` makes one and down when the collector frees one. It
    /// changes through a shared code object, and has no bearing on what the
    /// code does.
    #[trace(skip, reason = "a count")]
    pub live_closures: Cell<u32>,
}

impl TraceThroughRc for CodeObject {}

/// A loaded code object as the machine names it since #942's spike: its
/// heap descriptor (`HeapObjectData::VmCode`), the word a frame's header and
/// a closure hold, and its body, read out of the descriptor.
///
/// **The body pointer.** The heap's code store holds the body in the
/// descriptor's entry while the descriptor lives, and until the VM drains it
/// after the collection that found the descriptor dead (#942's spike,
/// representation (ii)). So a `CodeRef` is valid while its descriptor is
/// rooted: it is a value of the instruction that read it, and every
/// descriptor it names is rooted where a collection can run (a frame word,
/// a closure, `running`).
#[derive(Clone, Copy, Debug)]
pub struct CodeRef {
    /// The descriptor.
    pub desc: TaggedValue,
    body: std::ptr::NonNull<CodeObject>,
}

impl CodeRef {
    /// The code `desc` names, or `None` if it names no descriptor.
    #[inline(always)]
    pub fn of(heap: &patina_core::Heap, desc: TaggedValue) -> Option<CodeRef> {
        let parts = heap.vm_code_parts(desc)?;
        Some(CodeRef {
            desc,
            body: body_pointer(heap, desc, parts.body),
        })
    }

    /// The code the VM closure `closure` runs, or `None` if it is not a VM
    /// closure, or one retired: the call path's one read of the closure and
    /// one of its descriptor, under one borrow.
    #[inline(always)]
    pub fn of_closure(heap: &patina_core::Heap, closure: TaggedValue) -> Option<CodeRef> {
        Self::of(heap, heap.get_vm_closure_code(closure)?)
    }

    /// The code a VM closure's code word `word` names (tune-5): the body
    /// `cur_body` without a heap read where the word is `cur_desc`, the
    /// running code's; otherwise read unchecked, since a closure's code word
    /// is a live descriptor or, retired, `#f`.
    #[inline(always)]
    pub(crate) fn of_closure_word(
        heap: &patina_core::Heap,
        word: TaggedValue,
        cur_desc: TaggedValue,
        cur_body: *const CodeObject,
    ) -> Option<CodeRef> {
        if word.raw() == cur_desc.raw() {
            // SAFETY: the running code's body, which `running` roots.
            return Some(CodeRef {
                desc: word,
                body: unsafe { std::ptr::NonNull::new_unchecked(cur_body.cast_mut()) },
            });
        }
        if !word.is_object() {
            return None;
        }
        // SAFETY: a closure's code word that is an object is a descriptor,
        // which the closure keeps alive.
        let parts = unsafe { heap.vm_code_parts_unchecked(word) };
        Some(CodeRef {
            desc: word,
            body: body_pointer(heap, word, parts.body),
        })
    }

    /// The body's address.
    #[inline(always)]
    pub fn body_ptr(self) -> *const CodeObject {
        self.body.as_ptr()
    }
}

/// The body at `data`, the address the descriptor `desc` holds, checked in
/// a debug build against the heap's code store: the entry `desc` names is
/// its own and holds the body at that address.
#[inline(always)]
pub(crate) fn body_pointer(
    heap: &patina_core::Heap,
    desc: TaggedValue,
    data: *const (),
) -> std::ptr::NonNull<CodeObject> {
    if cfg!(debug_assertions) {
        assert!(
            heap.vm_code_is_stored::<CodeObject>(desc),
            "a code descriptor whose body the code store does not hold, or is not the VM's"
        );
    }
    // SAFETY: the address of an `Rc`'s value, which is never null; the VM
    // made every body a `CodeObject` (`VmState::load`, `load_unit`).
    unsafe { std::ptr::NonNull::new_unchecked(data.cast::<CodeObject>().cast_mut()) }
}

impl std::ops::Deref for CodeRef {
    type Target = CodeObject;

    #[inline(always)]
    fn deref(&self) -> &CodeObject {
        // SAFETY: the type's comment: the body lives while the machine does.
        unsafe { self.body.as_ref() }
    }
}

/// A code object's register maps (#905, GC_PRD §11.1 invariant 2): for each
/// pc, the id of the bitset of registers a frame suspended there may still
/// read, in a table of distinct bitsets its whole unit shares.
///
/// Register `r` is bit `r % 64` of word `r / 64` of its map. A register past
/// the map's words is dead: a tail call can leave a window larger than the
/// code it now runs needs.
///
/// Opaque outside the VM: pass 5 builds it ([`Self::from_parts`]) and the
/// runtime builds the stubs' ([`Self::all_live`]); only the walk of the
/// frames reads it, at a collection and at a capture.
#[derive(Debug, Clone)]
pub struct RegisterMaps {
    /// The map id of each pc, `0..=instructions.len()`, or [`Self::NEVER`]
    /// for a pc no frame is ever suspended at.
    index: Box<[u16]>,
    /// The unit's distinct maps, `width` words each, in one block that every
    /// member of the unit holds through its own `Rc`.
    maps: Rc<[u64]>,
    /// Words per map: the most any member of the unit needs, at least one.
    /// A member's maps are padded with zero words to it.
    width: usize,
}

impl RegisterMaps {
    /// The index entry of a pc no frame is ever suspended at.
    pub(crate) const NEVER: u16 = u16::MAX;

    /// A code object's maps over its unit's table `maps`, of `width` words a
    /// map, which `index` names by id.
    pub(crate) fn from_parts(index: Box<[u16]>, maps: Rc<[u64]>, width: usize) -> Self {
        debug_assert!(width > 0 && maps.len().is_multiple_of(width));
        debug_assert!(
            index
                .iter()
                .all(|&id| id == Self::NEVER || (id as usize + 1) * width <= maps.len()),
            "an index names a map past its unit's table"
        );
        RegisterMaps { index, maps, width }
    }

    /// Maps that keep every register at every pc of code `instructions`
    /// long, the pc past the end included: the runtime's stubs' (#905),
    /// whose register protocols are not compiler output and whose windows
    /// are at most 64 registers and never grow (`push_stub_frame`,
    /// `restart_stub`).
    pub(crate) fn all_live(instructions: usize) -> Self {
        RegisterMaps {
            index: vec![0; instructions + 1].into_boxed_slice(),
            maps: Rc::from([u64::MAX]),
            width: 1,
        }
    }

    /// The map of a frame suspended at `pc`, or `None` where no frame can be
    /// suspended: an entry of [`Self::NEVER`], or a pc past the end of the
    /// index.
    #[inline]
    pub(crate) fn at(&self, pc: usize) -> Option<&[u64]> {
        let id = *self.index.get(pc)?;
        if id == Self::NEVER {
            return None;
        }
        let start = id as usize * self.width;
        self.maps.get(start..start + self.width)
    }

    /// The unit's table, which every member's maps share.
    #[cfg(test)]
    pub(crate) fn table(&self) -> &Rc<[u64]> {
        &self.maps
    }

    /// Words per map in the unit's table.
    #[cfg(test)]
    pub(crate) fn width(&self) -> usize {
        self.width
    }

    /// Add these maps to `census`, counting their unit's table only if
    /// `tables`, the tables counted so far, does not hold it yet.
    pub(crate) fn count(
        &self,
        census: &mut RegisterMapCensus,
        tables: &mut rustc_hash::FxHashSet<*const u64>,
    ) {
        census.code_objects += 1;
        census.pcs += self.index.len();
        census.unmapped_pcs += self.index.iter().filter(|&&id| id == Self::NEVER).count();
        census.index_bytes += std::mem::size_of_val(&*self.index);
        if tables.insert(self.maps.as_ptr()) {
            census.units += 1;
            census.maps += self.maps.len() / self.width;
            census.map_bytes += std::mem::size_of_val(&*self.maps);
        }
    }
}

/// What the register maps of a machine's loaded code hold (#905), summed
/// over its code store by `VmBackend::register_map_census`: what a test
/// reads to measure their memory. Not an interface. Bytes are those the
/// blocks hold, before the allocator rounds them up, and without the five
/// words the maps take in each code object, or an `Rc`'s two counts.
#[doc(hidden)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RegisterMapCensus {
    /// Code objects with maps: every loaded one but hand-built code.
    pub code_objects: usize,
    /// Index entries, one per pc and one past each code object's end.
    pub pcs: usize,
    /// Of those, the entries of pcs no frame can be suspended at.
    pub unmapped_pcs: usize,
    /// The indexes' bytes, two an entry.
    pub index_bytes: usize,
    /// Distinct tables: one a unit, and one each stub.
    pub units: usize,
    /// The maps in those tables.
    pub maps: usize,
    /// The tables' bytes.
    pub map_bytes: usize,
}

impl CodeObject {
    /// Look up the source location for a given program counter: the last
    /// entry's at or before it, which may be none (#792).
    pub fn source_location(&self, pc: usize) -> Option<&SourceLocation> {
        let idx = self
            .source_map
            .partition_point(|(entry_pc, _)| *entry_pc <= pc);
        if idx == 0 {
            None
        } else {
            self.source_map[idx - 1].1.as_ref()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CodeObjectId;

    #[test]
    fn an_id_is_its_slot_and_generation() {
        let id = CodeObjectId::new(7, 3);
        assert_eq!((id.index(), id.generation()), (7, 3));
        assert_eq!(CodeObjectId::new(7, 0).0, 7);
        assert_eq!(id.to_string(), "7.3");
        assert_eq!(CodeObjectId::new(7, 0).to_string(), "7");
    }

    #[test]
    fn a_slot_is_given_out_until_its_generations_run_out() {
        let id = CodeObjectId::new(7, 0);
        assert_eq!(id.next_generation(), Some(CodeObjectId::new(7, 1)));
        // The last generation before the one labels are made in.
        let last = CodeObjectId::new(7, u32::MAX - 1);
        assert_eq!(last.next_generation(), None);
        assert_eq!(
            CodeObjectId::new(7, u32::MAX - 2).next_generation(),
            Some(last)
        );
    }

    #[test]
    fn labels_are_distinct_and_never_a_loaded_generation() {
        let (a, b) = (CodeObjectId::label(), CodeObjectId::label());
        assert_ne!(a, b);
        assert_eq!(a.generation(), CodeObjectId::LABEL_GENERATION);
        assert_eq!(a.next_generation(), None);
    }
}
