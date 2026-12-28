//! `CodeObject` — the compiled representation of a single Scheme procedure.
//!
//! See VM_ISA.md §2.3.

use super::instruction::Instruction;
use patina_core::LinkTable;
use patina_core::error::SourceLocation;
use patina_core::tagged_value::TaggedValue;
use patina_core::{Trace, TraceThroughRc};
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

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
/// `MakeClosure` in the code around it uses too; loading replaces both, the
/// one with the id and the other with the index of the code's descriptor in
/// the maker's constants (#942). A label is never in a store.
///
/// The slot is the low 32 bits and the generation the high 32, so a
/// first-generation id is its slot. A code descriptor holds the id as its
/// `unit`, a plain `u64`, which the sweep that frees it reports (#943) and
/// `patina_core::debug_format` prints the way `Display` does here.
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

    /// Whether this is a label, which names code not loaded yet.
    #[inline(always)]
    pub fn is_label(self) -> bool {
        self.generation() == Self::LABEL_GENERATION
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

/// Index into `CodeObject::constants`. Not a `u16`, which code with more
/// constants than that overflowed, to load another one (#1412).
pub type ConstIdx = u32;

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

/// The compiled representation of a Scheme procedure (top-level or lambda),
/// as the compiler hands it to a VM: its body, its constants and its unit's
/// link table.
///
/// A `CodeObject` is immutable after compilation and may be shared between
/// closures that share the same code but different captured environments.
/// It reads as its body ([`CodeBody`], through `Deref`), so a field of the
/// body is a field of the code object.
///
/// The load splits it (#946): the body goes into the heap's code store, and
/// the constants and the link table into the code's descriptor
/// (a `T_CODE` object and its code store entry, #942, #943, #1055), which hold and trace both. Code
/// read through a descriptor ([`CodeRef`]) is its body alone, which holds no
/// heap value and no shared state.
///
/// Its trace (derived, #686) reports its constants, every heap value its
/// instructions can load: pinned, since a code object is never written once
/// made. Only code not loaded yet is a `CodeObject`.
#[derive(Debug, Clone, Trace)]
pub struct CodeObject {
    /// What the load puts in the code store.
    #[trace(skip, reason = "a code body holds no value (`CodeBody`)")]
    pub body: CodeBody,

    /// Constant pool: literals too large to inline in `LoadImmediate`
    /// (heap-allocated strings, exact rationals, etc.). The load moves the
    /// pool to the code's descriptor, with the descriptors of the code its
    /// `MakeClosure`s name added, and the dispatch loop reads it there
    /// (#942, decision D3 on #782).
    pub constants: Vec<TaggedValue>,

    /// The unit's link table (#836): the spelling of each global operand
    /// (`LoadGlobal`, `StoreGlobal`, `Define`, `CallPrimitive` and the
    /// inline opcodes carry an index into it), made by pass 5 and shared by
    /// every member of the unit through this one `Rc`, and an entry beside
    /// each for the record it links, linked by `VmState::load_unit` in the
    /// namespace the unit was compiled in, before any read goes through it.
    /// The load hands it to each member's descriptor, which holds and
    /// traces it (#943), and the dispatch loop reads it there, through its
    /// cache of the running code (#946). Code with no global operand, the
    /// runtime's stubs among it, has an empty one; a stub's is never linked,
    /// and a table compiled and never loaded (`--dump`, the disassembler)
    /// serves its names alone.
    #[trace(
        skip,
        reason = "traced by each of its unit's code descriptors once loaded, whose code store entries hold it beside the body (#943, #1055), never from a code store (4b's start decision 3); a table not loaded links nothing"
    )]
    pub links: Rc<LinkTable>,
}

impl std::ops::Deref for CodeObject {
    type Target = CodeBody;

    #[inline(always)]
    fn deref(&self) -> &CodeBody {
        &self.body
    }
}

impl std::ops::DerefMut for CodeObject {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut CodeBody {
        &mut self.body
    }
}

/// A code object's body (#946): the part of it the heap's code store holds
/// once it is loaded, which the dispatch loop runs. Immutable once loaded,
/// but for the unit's escaped bit, an atomic flag; it holds no heap value,
/// since its constants and link table are its descriptor's, and nothing
/// shared but through an `Arc`: so it is `Send + Sync` (C11, `PRD/GC_PRD.md`
/// §18.6), asserted below.
#[derive(Debug, Clone)]
pub struct CodeBody {
    /// Its slot and generation once loaded, a label before (see
    /// `CodeObjectId`).
    pub id: CodeObjectId,

    /// Inferred or declared name (for stack traces and error messages): an
    /// `Arc`, read only where a procedure is shown or an error is made.
    pub name: Option<Arc<str>>,

    /// The instruction stream: opcodes and register numbers; an immediate
    /// operand is a value that fits in the word, never a heap reference,
    /// which goes in the constants.
    pub instructions: Vec<Instruction>,

    /// Total registers needed by this frame (assigned by Pass 4).
    pub num_regs: u16,

    /// Arity (fixed or variadic).
    pub arity: Arity,

    /// The free variables a closure of the code captures, `MakeClosure`'s
    /// operands, which its descriptor counts for the collector and the
    /// heap's closure accessors (5c.4, #1055): 0 for code no closure is made
    /// of, a unit's top-level code.
    pub num_free: u16,

    /// Maps instruction indices to source locations for error reporting.
    /// Sorted by pc; binary-search to resolve. An entry of no location
    /// (#792) marks code that has none, where an instruction would
    /// otherwise take the location before it.
    pub source_map: Vec<(usize, Option<SourceLocation>)>,

    /// The registers live in a frame suspended at each pc (#1410,
    /// `compiler::liveness`), a variable's no longer than a temporary's: a
    /// dense index into the unit's deduplicated bitsets (#905,
    /// [`RegisterMaps`]). A collection's walk of the frames reports
    /// the included slots and clears the excluded ones, and a continuation
    /// capture clears them in its copy (#906); normal dispatch does no work
    /// for these maps. Hand-built code uses `None` to retain every slot.
    pub register_roots: Option<RegisterMaps>,

    /// Whether a reference to one of its unit's descriptors can outlive the
    /// unit's form (#943, `PRD/GC_PRD.md` §9.7): shared by every member of
    /// the unit, and set by `MakeClosure` in any member and by a capture
    /// over a frame of one. A finished form whose unit never escaped is
    /// released at once, with no collection; an escaped one lives while a
    /// descriptor of it is marked. It has no bearing on what the code does.
    pub escaped: Escaped,

    /// What the compiled tier keeps of it.
    pub tier: Tier,
}

// C11 (`PRD/GC_PRD.md` §18.6, #946): a code body is `Send + Sync`, so that
// under `threaded` one loaded unit can serve every carrier. What holds one
// today does not need it to be: the heap's code store, behind the heap's
// `Rc`. Its link table, whose entries are `Cell`s and whose namespace an
// `Rc`, is its descriptor's.
const _: () = {
    const fn send_sync<T: Send + Sync>() {}
    send_sync::<CodeBody>();
};

/// A unit's escaped bit (#943): one per unit, which each member's
/// [`CodeBody::escaped`] shares, so that `MakeClosure` sets it with one
/// store through the running code, and the store's release of a finished
/// form reads it once. A fresh one for code built by hand or loaded alone.
///
/// **Relaxed** (#946): the bit is a monotonic flag that publishes nothing
/// — no data is read on the strength of it but the bit itself. Until it is
/// set, only the carrier running the unit's form holds a reference to the
/// unit's code, since a reference anything else could hold is what sets it;
/// so the first set is that carrier's own, and its one reader,
/// `VmState::release_unit_if_unescaped`, runs on that carrier after the
/// form's run, which sees the set by program order alone, whatever the
/// ordering. A set after the first changes nothing; the capture walk's set
/// (`gc_roots::retire_snapshot`) runs on that carrier too. A relaxed store
/// and load compile to the plain byte store and load the `Cell` made.
///
/// The argument holds while one carrier runs a unit's forms and walks its
/// frames. Under `threaded`, with one body serving every carrier, a set
/// made on another carrier, or by a collector on another thread, is seen by
/// a handshake at the safe point, not by program order, and a release on
/// one carrier racing a `MakeClosure` on another is a logic race no
/// ordering fixes: stage 5 decides the bit's protocol there.
#[derive(Debug, Clone, Default)]
pub struct Escaped(Arc<AtomicBool>);

impl Escaped {
    /// Record that the unit escaped: one plain store.
    #[inline(always)]
    pub fn set(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether the unit escaped.
    #[inline]
    pub fn get(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Whether `self` and `other` are one unit's bit.
    pub fn shares(&self, other: &Escaped) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// What the compiled tier keeps of a body (`PRD/JIT_PRD.md` §5, #1441): where
/// its machine code is, what a call from compiled code asks of it, and how many
/// entries it waits for that. Nothing, in a build without the feature `jit`.
#[derive(Debug, Default)]
pub struct Tier {
    /// The machine code's address, or 0 while there is none.
    #[cfg(feature = "jit")]
    entry: std::sync::atomic::AtomicUsize,
    /// One more than the arguments that a call from compiled code passes. It is
    /// 0, which no call is, where the interpreter makes the call: while there is
    /// no machine code, and for a body with a list of the rest.
    #[cfg(feature = "jit")]
    takes: std::sync::atomic::AtomicU32,
    /// The bytes of its registers.
    #[cfg(feature = "jit")]
    window: std::sync::atomic::AtomicU32,
    /// The entry that has the body compiled, counted from the next one, which
    /// is 1. At 0 none does: a stub of the runtime's, or a body that is not to
    /// be compiled.
    #[cfg(feature = "jit")]
    wait: std::sync::atomic::AtomicU32,
    /// The entries that it has waited for in all, once `wait` is at an end.
    #[cfg(feature = "jit")]
    waited: std::sync::atomic::AtomicU32,
}

/// A copy of a body is another body, which has no machine code.
impl Clone for Tier {
    fn clone(&self) -> Self {
        Tier::default()
    }
}

#[cfg(feature = "jit")]
impl Tier {
    #[inline(always)]
    pub(crate) fn entry(&self) -> usize {
        self.entry.load(Ordering::Relaxed)
    }

    /// Where compiled code finds the entry, the arguments and the window, in
    /// bytes from the [`CodeBody`]: 8, 4 and 4 of them.
    pub(crate) const OFFSETS: [i32; 3] = {
        use std::mem::offset_of;
        let tier = offset_of!(CodeBody, tier);
        [
            (tier + offset_of!(Tier, entry)) as i32,
            (tier + offset_of!(Tier, takes)) as i32,
            (tier + offset_of!(Tier, window)) as i32,
        ]
    };

    /// Have the `n`th entry since the body was loaded compile it. Whether that
    /// is to come: otherwise nothing changes.
    pub(crate) fn wait_until(&self, n: u32) -> bool {
        let more = n.saturating_sub(self.waited.load(Ordering::Relaxed));
        if more != 0 {
            self.wait.store(more, Ordering::Relaxed);
            self.waited.store(n, Ordering::Relaxed);
        }
        more != 0
    }

    /// Have no machine code, for good.
    #[cfg(test)]
    pub(crate) fn forget(&self) {
        self.takes.store(0, Ordering::Relaxed);
        self.entry.store(0, Ordering::Relaxed);
        self.wait.store(0, Ordering::Relaxed);
    }

    /// Have the body compiled once it has waited for as many entries again.
    pub(crate) fn wait_as_long_again(&self) {
        self.wait_until(self.waited.load(Ordering::Relaxed).saturating_mul(2));
    }

    /// Count an entry. Whether it is the one that has the body compiled, which
    /// leaves none that does.
    #[inline(always)]
    pub(crate) fn count(&self) -> bool {
        let wait = self.wait.load(Ordering::Relaxed);
        if wait != 0 {
            self.wait.store(wait - 1, Ordering::Relaxed);
        }
        wait == 1
    }
}

#[cfg(feature = "jit")]
impl CodeBody {
    /// The machine code of the body is at `entry`, for good.
    pub(crate) fn set_entry(&self, entry: usize) {
        let takes = match self.arity {
            Arity::Fixed(count) => u32::from(count) + 1,
            Arity::Variadic(_) => 0,
        };
        let window = u32::from(self.num_regs) * 8;
        self.tier.window.store(window, Ordering::Relaxed);
        self.tier.takes.store(takes, Ordering::Relaxed);
        self.tier.entry.store(entry, Ordering::Relaxed);
    }
}

impl TraceThroughRc for CodeObject {}

/// Loaded code as the machine names it since #942: its heap descriptor
/// (a `T_CODE` object, #1055), the word a frame's header and a closure
/// hold, and its body (#946), read out of the descriptor.
///
/// **The body pointer.** The body is the value of a `Box<CodeBody>` the
/// VM made at the load (`VmState::load`, `VmState::load_unit`), which the
/// heap's code store holds in the descriptor's entry, its one owner, while
/// the descriptor lives and its unit has not been released (#943). A
/// `CodeRef` is a value of the instruction that read it, never kept past a
/// safe point; every descriptor it can be read from is rooted there — a
/// frame's code word, a closure, `RunningCode`, a stub's slot on `VmState`
/// — so a sweep does not find it dead, and its unit is not released: the
/// VM releases a unit before its descriptors die only at its form's end,
/// once no frame of it is left, and only if it never escaped, so that no
/// closure or captured frame names it; and a stub's is never let go. So the
/// body outlives every `CodeRef` to it.
#[derive(Clone, Copy, Debug)]
pub struct CodeRef {
    /// The descriptor.
    pub desc: TaggedValue,
    body: std::ptr::NonNull<CodeBody>,
}

impl CodeRef {
    /// The code `desc` names, or `None` if it names no descriptor, or one
    /// whose unit has been released.
    #[inline(always)]
    pub fn of(heap: &patina_core::Heap, desc: TaggedValue) -> Option<CodeRef> {
        let parts = heap.vm_code_parts(desc)?;
        Some(CodeRef {
            desc,
            body: body_pointer(heap, desc, parts.body),
        })
    }

    /// The code that `desc`, the code word of a frame or of a closure, names,
    /// read unchecked in a plain build: what a call, a return and a walk of
    /// frames read where the code changes. Since 5c.3 (#1055) the checked
    /// read [`Self::of`] validates the word as the marker does, which a
    /// capture's walk paid at every run of frames (`ctakdeep` +10%
    /// instructions). `None` for a word that is no block object, as a retired
    /// closure's `#f`.
    ///
    /// # Safety
    ///
    /// `desc`, if a block object, is a live descriptor whose body its entry
    /// holds:
    /// - a frame's code word, on the stack or in a copy of it, which the
    ///   frame roots and whose unit the frame keeps in use (the type's
    ///   comment);
    /// - or a closure's, which the closure keeps alive, and whose unit
    ///   escaped when the closure was made (`CodeBody::escaped`), so that it
    ///   is not released before the descriptor dies (#943).
    ///
    /// A check build checks it.
    #[inline(always)]
    pub unsafe fn of_word(heap: &patina_core::Heap, desc: TaggedValue) -> Option<CodeRef> {
        if !desc.is_headered() {
            return None;
        }
        // SAFETY: the caller's contract.
        let parts = unsafe { heap.vm_code_parts_unchecked(desc) };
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
        let word = heap.get_vm_closure_code(closure)?;
        // SAFETY: a closure's code word.
        unsafe { Self::of_word(heap, word) }
    }

    /// A closure of the constant `code`, with `count` free variables, which
    /// `value` answers.
    ///
    /// # Safety
    ///
    /// The operands are those of a `MakeClosure` of this code, which runs.
    #[inline(always)]
    pub(crate) unsafe fn make_closure(
        self,
        heap: &patina_core::Heap,
        code: usize,
        count: usize,
        value: impl FnMut(usize) -> TaggedValue,
    ) -> TaggedValue {
        // SAFETY: the running code's descriptor, which its frame roots, and one
        // of its constants, by the contract.
        let (parts, code) = unsafe {
            let parts = heap.vm_code_parts_unchecked(self.desc);
            debug_assert!(code < parts.len);
            let code = *parts.constants.add(code);
            (parts, code)
        };
        // The closure holds no environment: its code reads the namespace its
        // unit's link table was linked in, which is the maker's, since a
        // unit's members share one table (`load_unit`).
        debug_assert!(
            (heap.vm_code_parts(code)).is_some_and(|made| std::ptr::eq(made.links, parts.links)),
            "a closure of code that does not share its maker's link table (#836)"
        );
        // It can outlive the form: its unit, the maker's, escapes (#943).
        self.escaped.set();
        // SAFETY: the descriptor its unit's load made for the member (#942),
        // live while the running one holds it, which a check build checks.
        unsafe { heap.alloc_vm_closure_unchecked(code, count, value) }
    }

    /// The body's address.
    #[inline(always)]
    pub fn body_ptr(self) -> *const CodeBody {
        self.body.as_ptr()
    }

    /// A code reference for hand-built code, with `desc` for its
    /// descriptor's word: a stand-in where no descriptor holds the code,
    /// for the tests of the register stack, which compares and stores a
    /// frame's code word and never reads through it, or a descriptor a test
    /// made of `code`. `code` outlives the reference.
    #[cfg(test)]
    pub(crate) fn hand_built(desc: TaggedValue, code: &Rc<CodeObject>) -> CodeRef {
        CodeRef {
            desc,
            body: std::ptr::NonNull::from(&code.body),
        }
    }
}

/// The body at `data`, the address the descriptor `desc` holds, checked in
/// a debug build against the heap's code store: the entry `desc` names is
/// its own and holds a `CodeBody` at that address.
#[inline(always)]
pub(crate) fn body_pointer(
    heap: &patina_core::Heap,
    desc: TaggedValue,
    data: *const (),
) -> std::ptr::NonNull<CodeBody> {
    debug_assert!(
        heap.vm_code_is_stored::<CodeBody>(desc),
        "a code descriptor whose body the code store does not hold, or is not the VM's"
    );
    // SAFETY: the address the code store's entry keeps, from the pointer
    // `Box::into_raw` made of the body's box, which is never null; the VM
    // made every body a `CodeBody` (`VmState::load`, `VmState::load_unit`),
    // which a debug build checks above.
    unsafe { std::ptr::NonNull::new_unchecked(data.cast::<CodeBody>().cast_mut()) }
}

impl std::ops::Deref for CodeRef {
    type Target = CodeBody;

    #[inline(always)]
    fn deref(&self) -> &CodeBody {
        // SAFETY: the body outlives the reference (the type's comment).
        unsafe { self.body.as_ref() }
    }
}

/// A code object's register maps (#905, GC_PRD §11.1 invariant 2): for each
/// pc, the id of the bitset of registers a frame suspended there may still
/// read, in a table of distinct bitsets its whole unit shares.
///
/// Register `r` is bit `r % 64` of word `r / 64` of its map. A register past
/// the map's words is dead.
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
    /// member of the unit holds through its own `Arc` (C11, #946).
    maps: Arc<[u64]>,
    /// Words per map: the most any member of the unit needs, at least one.
    /// A member's maps are padded with zero words to it.
    width: usize,
}

impl RegisterMaps {
    /// The index entry of a pc no frame is ever suspended at.
    pub(crate) const NEVER: u16 = u16::MAX;

    /// A code object's maps over its unit's table `maps`, of `width` words a
    /// map, which `index` names by id.
    pub(crate) fn from_parts(index: Box<[u16]>, maps: Arc<[u64]>, width: usize) -> Self {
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
            maps: Arc::from([u64::MAX]),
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

    /// The bytes of the unit's table, which every member's maps share: its
    /// `Arc` allocation.
    pub(crate) fn table_bytes(&self) -> usize {
        2 * size_of::<usize>() + size_of_val(&*self.maps)
    }

    /// The unit's table, which every member's maps share.
    #[cfg(test)]
    pub(crate) fn table(&self) -> &Arc<[u64]> {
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
/// words the maps take in each code object, or an `Arc`'s two counts.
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

impl CodeBody {
    /// The bytes the body keeps in Rust, its box included, which its
    /// descriptor's entry charges as external bytes (#1354): its
    /// instructions, its source map and its name, and its index into the
    /// unit's register maps. Not the maps, which the unit's members share and
    /// its link table charges once ([`RegisterMaps::table_bytes`]); nor what
    /// the source map's locations name, the documents and expansion chains
    /// that other code and the syntax tables share.
    pub(crate) fn heap_bytes(&self) -> usize {
        let CodeBody {
            id: _,
            name,
            instructions,
            num_regs: _,
            arity: _,
            num_free: _,
            source_map,
            register_roots,
            escaped: _,
            tier: _,
        } = self;
        size_of::<CodeBody>()
            + instructions.capacity() * size_of::<Instruction>()
            + source_map.capacity() * size_of::<(usize, Option<SourceLocation>)>()
            + (name.as_ref()).map_or(0, |name| 2 * size_of::<usize>() + name.len())
            + (register_roots.as_ref()).map_or(0, |maps| size_of_val(&*maps.index))
    }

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
