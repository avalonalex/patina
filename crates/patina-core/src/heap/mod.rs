//! Heap - Arena-based allocation for TaggedValue heap objects
//!
//! This module provides the heap arena for allocating objects that don't fit
//! in immediate TaggedValues. The heap uses typed storage for common object
//! types to avoid dynamic dispatch.
//!
//! ## Heap Object Types
//!
//! - **Pairs**: Cons cells `(car . cdr)`
//! - **Vectors**: Mutable arrays
//! - **Strings**: Immutable UTF-8 strings
//! - **Objects**: Other types (BigInt, Rational, Symbol, etc.)
//!
//! ## Memory Management
//!
//! Currently uses simple arena allocation without garbage collection.
//! Future versions will add reference counting or tracing GC.
//!
//! ## Module Organization
//!
//! - `mod.rs`: Core heap types, allocation, and non-numeric operations
//! - `numeric.rs`: All numeric operations (arithmetic, division, complex, number theory)
//! - `gc.rs`: Mark-and-sweep garbage collection (see `docs/GC_DESIGN.md`)

mod account;
mod arena_space;
pub mod attrs;
mod block_pairs;
pub mod budget;
#[cfg(feature = "gc-census")]
mod census;
mod check;
mod code_store;
pub mod config;
pub mod cx;
mod documents;
mod drop_fields;
mod finalize;
pub mod gc;
#[doc(hidden)]
pub use drop_fields::payload_fields_needing_drop;
pub mod handles;
mod host_payloads;
pub mod interrupt;
// `CoreModel`, the production object model (5a.4, #1053), whose walk state
// and heap a visitor of the contract reads (5a.3), and whose table nothing
// reads yet. The model is re-exported at the crate root.
#[doc(hidden)]
pub mod layouts;
pub mod mutator;
mod numeric;
mod port_table;
pub mod reservation;
mod scope_sets;
// Sentinel values for the collector's field tests (#623): patina-core's own
// tests, and other crates' under `test-support`.
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub mod sentinels;
mod source;
pub use source::ExpansionStamp;
pub(crate) use source::Stamping;
#[cfg(test)]
mod fixpoint_tests;
pub mod table;
pub mod telemetry;
pub mod trace;
#[cfg(test)]
pub(crate) mod trace_sentinels;
// Core's walks of the structures shared off the heap through `Rc`, and the
// walk state every slot visitor answers (D1 (b) on #1053).
mod verify;
pub(crate) mod walks;
pub use walks::TreeWalks;
// The adapter a crate that forbids unsafe code registers what it owns
// through (Q3 (a) on #1053): the `unsafe impl RootProvider` is core's.
mod weak_roots;
pub use weak_roots::WeakRoots;

use crate::tagged_value::{HeapIndex, TaggedValue};
use account::ByteAccount;
pub(crate) use account::FilePortCharge;
#[cfg(test)]
pub(crate) use account::cps_continuation_payload;
pub use account::{
    ExternalAccounter, ExternalBytes, FILE_PORT_BYTES, GcThreshold, OBJECT_SLOT_BYTES,
    PAIR_SLOT_BYTES, STRING_SLOT_BYTES, VECTOR_SLOT_BYTES, descriptor_limit,
    descriptor_pressure_threshold,
};
pub use check::CheckCell;
use check::SlotChecks;
pub(crate) use code_store::CodeStore;
pub use code_store::DeadCode;
use documents::{DocumentTable, SourceId};
pub use finalize::teardown;
use handles::{HandleTable, Owned, OwnedEnvironment};
pub use host_payloads::HostId;
pub(crate) use host_payloads::{HostPayload, HostPayloadTable};
use num_bigint::BigInt;
use num_rational::BigRational;
// What a `SlotVisitor` takes (5a.3, #1053).
pub use patina_gc::{Address, HeapSlot, Word};
pub use port_table::PortId;
#[cfg(any(test, feature = "test-support"))]
pub use port_table::registered_port_tables;
pub(crate) use port_table::{PortTable, open_output_files};
use scope_sets::{ScopeSetId, ScopeSetTable};
use std::cell::{Cell, RefCell};
use std::pin::Pin;
use std::rc::Rc;

// ============================================================================
// Shared Heap Type
// ============================================================================

/// The heap a backend allocates on, shared by the components that reach it:
/// the backend, its machine, and the handles that root values on it.
///
/// **In the embedding API's promise as a name** (#831, `docs/README.md`,
/// "Changing the embedding API"): `SharedHeap` and [`new_shared_heap`] are
/// inside, so a signature that names them changes only by #601's convention.
/// What the handle holds is not promised: it is a type of its own since
/// 5a.0.6 (#1053), so that stage 5e can change its inside, and what its
/// `borrow()` reaches, [`Heap`]'s methods, are the raw layer, as
/// [`HeapCell`] and [`WeakHeap`] are. Stage 5e deletes the `RefCell`
/// (`PRD/GC_PRD.md` §19).
#[derive(Clone)]
pub struct SharedHeap(Rc<HeapCell>);

impl std::ops::Deref for SharedHeap {
    type Target = HeapCell;

    #[inline(always)]
    fn deref(&self) -> &HeapCell {
        &self.0
    }
}

/// Opaque: the alias was `Debug` through [`Heap`]'s derive, and a host that
/// derives `Debug` over a handle still compiles.
impl std::fmt::Debug for SharedHeap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SharedHeap")
    }
}

impl std::fmt::Debug for HeapCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HeapCell")
    }
}

impl SharedHeap {
    /// A handle that does not keep the heap alive: for an observer of the
    /// heap's teardown. Raw, as [`WeakHeap`] is.
    #[doc(hidden)]
    pub fn downgrade(&self) -> WeakHeap {
        WeakHeap(Rc::downgrade(&self.0))
    }
}

/// The cell a [`SharedHeap`] points to: the heap behind today's dynamic
/// borrow check, with a `RefCell`'s `borrow` and `borrow_mut` and no other
/// way in (5a.0.6, #1053). A function that borrows the heap for a call
/// takes `&HeapCell`, to which a `&SharedHeap` coerces. Raw: outside the
/// embedding API's promise.
#[repr(transparent)]
pub struct HeapCell(RefCell<Heap>);

impl HeapCell {
    /// [`RefCell::borrow`].
    #[inline(always)]
    #[track_caller]
    pub fn borrow(&self) -> std::cell::Ref<'_, Heap> {
        self.0.borrow()
    }

    /// [`RefCell::borrow_mut`].
    #[inline(always)]
    #[track_caller]
    pub fn borrow_mut(&self) -> std::cell::RefMut<'_, Heap> {
        self.0.borrow_mut()
    }

    /// [`RefCell::try_borrow`].
    #[inline(always)]
    pub fn try_borrow(&self) -> Result<std::cell::Ref<'_, Heap>, std::cell::BorrowError> {
        self.0.try_borrow()
    }

    /// [`RefCell::try_borrow_mut`].
    #[inline(always)]
    pub fn try_borrow_mut(&self) -> Result<std::cell::RefMut<'_, Heap>, std::cell::BorrowMutError> {
        self.0.try_borrow_mut()
    }

    /// [`RefCell::try_borrow_unguarded`].
    ///
    /// # Safety
    ///
    /// As `RefCell::try_borrow_unguarded`: the heap must not be borrowed
    /// mutably while the reference this answers is alive.
    #[inline(always)]
    pub unsafe fn try_borrow_unguarded(&self) -> Result<&Heap, std::cell::BorrowError> {
        // SAFETY: the caller's contract is `RefCell::try_borrow_unguarded`'s.
        unsafe { self.0.try_borrow_unguarded() }
    }
}

/// A [`SharedHeap`] that does not keep the heap alive
/// ([`SharedHeap::downgrade`]). Raw: outside the embedding API's promise.
#[doc(hidden)]
#[derive(Clone)]
pub struct WeakHeap(std::rc::Weak<HeapCell>);

impl WeakHeap {
    /// A handle to no heap.
    pub const fn new() -> Self {
        Self(std::rc::Weak::new())
    }

    /// The heap, while something else keeps it alive.
    pub fn upgrade(&self) -> Option<SharedHeap> {
        self.0.upgrade().map(SharedHeap)
    }

    /// How many [`SharedHeap`]s keep the heap alive.
    pub fn strong_count(&self) -> usize {
        self.0.strong_count()
    }
}

impl Default for WeakHeap {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for WeakHeap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WeakHeap")
    }
}

/// Whether the stale-reference checks are compiled in (#621): every debug
/// build, and a release build with `patina-core`'s `gc-check` feature, which
/// the release GC lane enables. A plain release build — the shipped binary —
/// has this `false`, and every check below folds away with it.
///
/// What it turns on, for every stale heap reference the collector can tell
/// apart from a live one:
/// - marking that reaches a slot already free when the collection began
///   panics (`sweep_arena` in `gc.rs`, `docs/GC_DESIGN.md` §11 item 5);
/// - every arena accessor panics on a reference to a freed slot, and on one
///   to a slot that has been freed and reused since the reference was made,
///   which it tells apart by the generation stamp in the reference
///   (`heap/check.rs`);
/// - marking panics on a root or traced edge whose slot was freed and reused
///   (`GcVisitor::visit`).
///
/// It also turns on the VM's check of its liveness maps (#625): a register a
/// map calls dead is filled with [`TaggedValue::DEAD_SLOT`] rather than
/// `UNSPECIFIED`, the VM panics where one is read, and the heap's mutators and
/// the constructors the VM stores register values through panic where one
/// would be stored (`check_storable`).
pub const GC_CHECK: bool = cfg!(any(debug_assertions, feature = "gc-check"));

/// Panic, in a check build, if `value` is a retired register's fill about to
/// be stored where a later read would find it (#625). The VM checks its own
/// reads of registers; this is the second line, for a dead word that left a
/// register by a path that skipped those checks, so that it fails at the
/// store rather than at a read far from the wrong map.
///
/// It guards every store through the funnel (`Cx::store`, `Heap::store` and
/// `try_store`, `Fresh::init`), which since #708 the VM's inline
/// `vector-set!` and `WriteCell` take too; the mutators the
/// funnel writes through (`set_car`, `set_cdr`, `vector_set`,
/// `write_mutable_cell`, `set_vm_closure_free_var`); and the constructors the
/// VM moves register values into the heap through: `alloc_pair`, and with it
/// `list_from_iter` and `list_from_iter_with_tail` (a call's rest list),
/// `alloc_vector`, `alloc_mutable_cell` (`AllocCell`) and `alloc_vm_closure`
/// (`MakeClosure`'s captures). The other constructors (records, promises,
/// `values` and the rest) are not checked: what they store is a primitive's
/// arguments, which came through `reg_at` or out of the heap.
#[inline(always)]
fn check_storable(value: TaggedValue, into: &'static str) {
    if GC_CHECK && value == TaggedValue::DEAD_SLOT {
        stored_a_retired_register(into);
    }
}

/// A check build's failure: a macro's carried relink over a record of a
/// kind no link names (#837).
#[cold]
#[inline(never)]
fn carried_record_of_the_wrong_kind(spelling: &str, kind: &str) -> ! {
    panic!(
        "a macro's carried relink for {spelling:?} holds {kind}, which no relinked link \
         names (#837)"
    );
}

#[cold]
#[inline(never)]
fn stored_a_retired_register(into: &str) -> ! {
    panic!(
        "store of a retired register into a {into}: the VM's liveness map \
         called a live register dead (#625, docs/GC_DESIGN.md §11)"
    )
}

/// Write `value` into a word of the arenas: where the funnel's stores land
/// (#711). A plain store in the default build. Under `threaded` it is a
/// relaxed atomic one, so that a carrier reading the word sees some value
/// written to it, never a torn one (§18.2's memory model). Nothing runs that
/// build before stage 9, and `--all-features` clippy lints it.
#[inline(always)]
fn store_word(word: &mut TaggedValue, value: TaggedValue) {
    #[cfg(not(feature = "threaded"))]
    {
        *word = value;
    }
    #[cfg(feature = "threaded")]
    {
        use std::sync::atomic::{AtomicU64, Ordering};
        const {
            assert!(std::mem::align_of::<TaggedValue>() == std::mem::align_of::<AtomicU64>());
        }
        // SAFETY: a `TaggedValue` is a `u64` (`repr(transparent)`), aligned
        // as an `AtomicU64` is (asserted above), and the word is borrowed
        // mutably, so nothing else reaches it during the store.
        let word = unsafe { AtomicU64::from_ptr(std::ptr::from_mut(word).cast::<u64>()) };
        word.store(value.raw(), Ordering::Relaxed);
    }
}

/// Create a new shared heap, inside the embedding API's promise as
/// [`SharedHeap`] is (#831).
pub fn new_shared_heap() -> SharedHeap {
    SharedHeap(Rc::new(HeapCell(RefCell::new(Heap::new()))))
}

// ============================================================================
// Heap Object Types
// ============================================================================

/// Type tag for generic heap objects (TAG_OBJECT)
///
/// Objects with the TAG_OBJECT tag use this sub-tag in their header
/// to identify the actual type.
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeapObjectType {
    BigInt = 0,
    Rational = 1,
    Real = 2,
    Complex = 3,
    Symbol = 4,
    Bytevector = 5,
    Port = 6,
    Macro = 7,
    Record = 8,
    RecordType = 9,
    Continuation = 10,
    PromptTag = 11,
    Promise = 12,
    Parameter = 13,
    /// Reserved: no object has this type. A library was a heap object in
    /// name only, a variant nothing allocated, deleted by #930; the number
    /// stays so that the others keep theirs.
    Library = 14,
    Environment = 15,
    Exception = 16,
    Identifier = 17,
    Procedure = 18,
    Values = 19,
    LabelPlaceholder = 20,
    /// VM bytecode closure (patina-vm Phase 2)
    VmClosure = 21,
    /// Mutable cell for captured variables that are `set!` after capture (patina-vm Phase 2)
    MutableCell = 22,
    /// A full VM continuation: its payload of words (#945)
    VmContinuation = 23,
    /// A delimited VM continuation: its payload of words (#945)
    VmDelimitedContinuation = 24,
    /// Tombstone left by the GC sweep; the slot is on the free list awaiting reuse
    Free = 25,
    /// A syntactic keyword as a binding (`begin`, `if`, `else`, …)
    CoreSyntax = 26,
    Ephemeron = 27,
    /// A VM code descriptor (#942): a compiled procedure's constants, and
    /// its body's entry in the heap's code store.
    VmCode = 28,
    /// A tree-walker closure (#990)
    Closure = 29,
    /// A promise's box, which `delay-force` shares between promises
    /// (SRFI 45, 4g.3, #1021). Internal: no program value has this type.
    PromiseBox = 30,
}

/// What [`Heap::vm_code_parts`] answers: raw pointers to what a VM code
/// descriptor holds outside the object arena. They hold while the
/// descriptor lives and its body has not been released
/// ([`Heap::release_vm_code`]): the body in the code store's entry, the
/// constants in the descriptor's own buffer, and its unit's link table
/// behind the descriptor's `Rc`, none of which moves when the arena grows
/// (#942, decision D3 on #782; #946).
#[derive(Debug, Clone, Copy)]
pub struct VmCodeParts {
    /// The body's data pointer: the VM's `CodeBody`.
    pub body: *const (),
    /// The constants' first word.
    pub constants: *const TaggedValue,
    /// How many constants there are.
    pub len: usize,
    /// The VM's id of the code.
    pub unit: u64,
    /// Its unit's link table, which the descriptor holds (#943), and the
    /// body does not since 4e.6 (#946).
    pub links: *const crate::link_table::LinkTable,
}

/// The address of the link table a descriptor holds, or null for a
/// released one, which holds none: what [`VmCodeParts::links`] answers.
#[inline(always)]
fn links_pointer(
    links: &Option<Rc<crate::link_table::LinkTable>>,
) -> *const crate::link_table::LinkTable {
    links.as_ref().map_or(std::ptr::null(), Rc::as_ptr)
}

/// What [`Heap::release_vm_code`] takes out of a released descriptor, for
/// the VM to drop with no heap borrow open (#943): its body, and its unit's
/// link table, which may hold the last reference to a namespace.
pub struct ReleasedCode {
    pub body: Box<dyn std::any::Any>,
    pub links: Option<Rc<crate::link_table::LinkTable>>,
}

/// The entry of the heap's code store that a VM code descriptor owns, and
/// the address of the body the entry holds (`heap/code_store.rs`, #942).
/// Its fields are core's: only the store's own paths make, release or read
/// one, so no descriptor can name an entry it does not own.
///
/// Not `Clone`, nor is [`HeapObjectData`] since #942: a copy of a
/// descriptor's payload would name its owner's entry and body, both gone
/// when the owner goes.
#[derive(Debug, PartialEq, Eq)]
pub struct CodeEntry {
    /// The entry's number in the store, or `u32::MAX` for none.
    index: u32,
    /// The body's address, which the entry holds, or null with no entry:
    /// derived from the pointer the entry keeps (`code_store`'s module
    /// docs), so a read through it keeps that pointer's provenance.
    body: *const (),
}

impl CodeEntry {
    /// What a descriptor holds once it owns no entry: its body released
    /// before it died ([`Heap::release_vm_code`]).
    pub(crate) const RELEASED: CodeEntry = CodeEntry {
        index: u32::MAX,
        body: std::ptr::null(),
    };

    /// What a check build writes for a released descriptor's body address
    /// (#943, `PRD/GC_PRD.md` §9.7): an address no allocation has, so that
    /// a read through a released descriptor that skipped every check faults
    /// rather than reading a freed body.
    pub(crate) const POISON: CodeEntry = CodeEntry {
        index: u32::MAX,
        body: std::ptr::without_provenance(0xDEAD_C0DE_DEAD_C0D0),
    };

    /// The entry's number in the store.
    #[inline(always)]
    pub(crate) fn index(&self) -> u32 {
        self.index
    }

    /// The body's address, null for [`Self::RELEASED`].
    #[inline(always)]
    pub(crate) fn body(&self) -> *const () {
        self.body
    }

    /// Whether the descriptor owns an entry still.
    #[inline(always)]
    pub(crate) fn is_owned(&self) -> bool {
        self.index != u32::MAX
    }
}

/// State of a promise for lazy evaluation
///
/// Uses TaggedValue for efficient storage without Value conversion overhead.
#[derive(Debug, Clone, Copy)]
pub enum PromiseState {
    /// Not yet evaluated - contains the thunk to evaluate
    Delayed(TaggedValue),
    /// Evaluated - contains the cached result
    Forced(TaggedValue),
}

/// An identifier's payload (#791): a symbol, two ids and two flags, so it
/// is `Copy`, owns nothing, and has no `Drop`. The ids are core's alone: no
/// code outside `patina-core` can name a [`ScopeSetId`] or a [`SourceId`].
#[derive(Debug, Clone, Copy)]
pub struct IdentifierData {
    /// Its spelling's symbol (#790): the interned symbol of the spelling,
    /// which the identifier's trace visits, except a relinked identifier's
    /// (`relinked`).
    pub(crate) name: TaggedValue,
    /// The id of its scope set's entry in the heap's scope-set table
    /// (#788), which holds each set once.
    pub(crate) scopes: ScopeSetId,
    /// The id of its location's entry in the heap's document tables
    /// (#791), or none: where it was read or expanded, its expansion chain,
    /// and the span of the list it heads if it heads one. A copy takes its
    /// original's id. It is set when the identifier is made, or by the
    /// reader or an expansion's stamp within the context that made it
    /// (`heap/documents.rs`).
    pub(crate) source: SourceId,
    /// A written program name, which has the binding behavior of a symbol.
    pub(crate) written: bool,
    /// Whether `name` is a relinked spelling's symbol (#837): a symbol
    /// object the intern table does not hold, so that a spelling bound
    /// nowhere is no name to any reader and a redefined library's
    /// spellings are not kept for good (#790). Only the identifiers that
    /// carry it hold it, and its trace keeps it alive.
    pub(crate) relinked: bool,
}

/// Generic heap object data
///
/// This enum holds the actual data for objects that use TAG_OBJECT. A
/// payload that changes after the object is made is a plain field that only
/// the funnel writes ([`Cx::store`](crate::Cx::store), [`Heap::store`]),
/// through `&mut Heap`, and a read goes through an accessor that answers by
/// value (#708): a cell's value and a parameter's (#930), an ephemeron's
/// pair (4g.1, #1019), a promise box's state (4g.3, #1021) and a record's
/// fields (4g.6, #1024), which held theirs in an `Interior`, a `RefCell`
/// only core could borrow, until GC stage 4g. What keeps code outside the
/// heap module from writing one is that it is lent no object at all: since
/// 5a.0.5 (#1053) `Heap::get_object` is the heap module's own, and code
/// outside it asks an object's kind ([`Heap::get_object_type`]) and reads
/// each kind through its accessor, as the datum writer and `debug_format`
/// do. Until then it could match a lent object on its kind, and could not
/// assign through the match (`E0594`); now the read itself is refused:
///
/// ```compile_fail,E0624
/// use patina_core::TaggedValue;
/// use patina_core::heap::{Heap, HeapObjectData};
///
/// fn read_by_hand(heap: &Heap, parameter: TaggedValue) -> Option<TaggedValue> {
///     match heap.get_object(parameter) {
///         HeapObjectData::Parameter { value, .. } => Some(*value),
///         _ => None,
///     }
/// }
/// ```
///
/// Its twin asks the kind and reads through the accessor, and compiles:
///
/// ```
/// use patina_core::TaggedValue;
/// use patina_core::heap::{Heap, HeapObjectType};
///
/// fn read_by_accessor(heap: &Heap, parameter: TaggedValue) -> Option<TaggedValue> {
///     match heap.get_object_type(parameter) {
///         HeapObjectType::Parameter => heap.parameter_parts(parameter).map(|(value, _)| value),
///         _ => None,
///     }
/// }
/// ```
///
/// Adding a variant? The GC tracer's exhaustive match in
/// `heap/gc.rs::trace_object_children` will fail to compile until you add an
/// arm. Put the variant in the leaf arm ONLY if it embeds no `TaggedValue`,
/// `Rc<Environment>`, `Rc<CpsContinuation>`, `CpsExpr`, or a [`HostId`],
/// whose payload the arm traces — a value-bearing
/// variant misfiled as a leaf is a use-after-free, not a compile error.
///
/// Not `Clone`: nothing copies a heap object's payload, and the VM's code
/// descriptors (#942) own an entry of the heap's code store, which a copy
/// would name without owning.
#[derive(Debug)]
pub enum HeapObjectData {
    BigInt(BigInt),
    Rational(BigRational),
    Real(f64),
    Complex {
        real: TaggedValue,
        imag: TaggedValue,
    },
    Symbol(Rc<str>),
    Bytevector(Vec<u8>),
    /// Exception object with kind, message, and irritants (as TaggedValues)
    Exception {
        kind: crate::error::ExceptionKind,
        message: String,
        irritants: Vec<TaggedValue>,
    },
    Procedure(Rc<crate::procedure::Procedure>),
    /// A port: its entry in the heap's `PortTable`, which holds the port
    /// itself (#785).
    Port(PortId),
    /// A `syntax-rules` transformer. Its compiled rules and the relinks it
    /// carries are a host payload under `id` (`MacroPayload`, 4g.8, #1026),
    /// traced from here and dropped in the drain, as a closure's are. The
    /// literals the rules name by index (`LiteralId`) are this object's,
    /// held and traced here so that no `CompiledMacro` holds a word (#718).
    Macro {
        id: HostId,
        literals: Box<[TaggedValue]>,
        /// The id of the set of every scope the body holds off the heap
        /// (`CompiledMacro::template_scopes`), interned in the heap's
        /// scope-set table when the object is made and marked when it is
        /// traced, as an identifier's set is, so that the table's report
        /// counts those scopes while the macro lives (#789). The empty
        /// set's id, 0, for a macro whose templates hold no scope.
        scopes: ScopeSetId,
        /// How many relinked identifiers the payload carries (#837): so
        /// that the account charges them as the object's own, and a macro
        /// that carries none answers none without reading the table.
        carried: u32,
    },
    /// A record type (4g.5, #1023): its name and its fields' names, each a
    /// symbol's word, traced. Its identity is its word: `define-record-type`
    /// is generative, and each `%make-record-type` allocates a new one.
    RecordType {
        name: TaggedValue,
        fields: Box<[TaggedValue]>,
    },
    Record {
        /// Its type's word, a `RecordType` object (4g.4, #1022): traced, and
        /// what `%record-type-of` answers, so a type read from a record is
        /// the one object, `eq?` to the binding and canonical for an
        /// ephemeron's key (PRD §9.5, §6's word 0).
        record_type: TaggedValue,
        /// Its fields, a plain field (4g.6, #1024) that only the funnel
        /// writes, through `&mut Heap` ([`Heap::write_record_field`]).
        fields: Box<[TaggedValue]>,
    },
    Identifier(IdentifierData),
    /// A tree-walker capture: a first-class continuation. Its
    /// `Rc<CpsContinuation>` is a host payload, held by the heap's
    /// `HostPayloadTable` under `id` (#988): the sweep that frees the object
    /// drops nothing, and the drain after the collection drops the payload.
    Continuation {
        id: HostId,
        /// What the account holds for it outside its slot: the
        /// continuation's own allocation and its stacks at capacity
        /// (`account::cps_continuation_payload`), measured when it was made,
        /// as a VM capture carries what it copied (#635). Its frames and
        /// levels are charged to the frame account (#991).
        bytes: usize,
    },
    /// A tree-walker closure (#990): its lambda's shape and the frame it
    /// captured are a host payload, held by the heap's `HostPayloadTable`
    /// under `id`. The sweep that frees the object drops nothing, and the
    /// drain after the collection drops the payload; a call clones both
    /// `Rc`s out (`Heap::closure_parts`). Its payload is charged nothing,
    /// a constant (`payload_bytes`): the shape is code, and the frame it
    /// captured is charged to the frame account at its first capture in an
    /// epoch (#991).
    Closure {
        id: HostId,
    },
    Parameter {
        /// Its value: a plain field, which only the funnel writes
        /// ([`ParamValue`](crate::ParamValue)), through `&mut Heap` (#930).
        /// A `parameterize` saves and restores it through
        /// `%parameterize-swap!`, so a parameter holds one value, never a
        /// stack of them.
        value: TaggedValue,
        converter: Option<TaggedValue>,
    },
    /// A promise: the word of its box (SRFI 45, 4g.3, #1021). Forcing a
    /// `delay-force` chain re-points the inner promise at the outer's box
    /// (`Heap::promise_update`), so the two share one memoized value.
    Promise(TaggedValue),
    /// A promise's box: its state, a thunk or a value. Reached only through
    /// a promise's word; no program holds a box. Written through `&mut Heap`
    /// by the funnel's promise slots and by `Heap::promise_update`.
    PromiseBox(PromiseState),
    Values(Vec<TaggedValue>),
    /// An environment specifier (`environment`, `interaction-environment`,
    /// …): its environment is a host payload (#992, GC stage 4f.7), which
    /// the object's `HostId` names, reported by the object's arm and traced
    /// by `trace_host`, and dropped in the drain, never in the sweep (D4). `mutable` is read in
    /// the slot.
    EnvironmentSpecifier {
        id: HostId,
        mutable: bool,
    },
    /// A continuation prompt tag. Its identity is its word: `abort-current-
    /// continuation` finds the innermost prompt whose tag is `eq?` to its
    /// argument, on both backends. Plain fields (4g.2, #1020): `name` is
    /// the symbol the tag was made with, which only `write` reads, and `id`
    /// numbers it in that output, nothing else.
    PromptTag {
        id: u64,
        name: TaggedValue,
    },
    LabelPlaceholder(usize),
    /// A mutable cell used to box variables that are `set!` after being captured
    /// by a VM closure. The cell holds the current value and is shared by
    /// reference among all closures that captured the same binding. A plain
    /// field, which only the funnel writes
    /// ([`CellValue`](crate::CellValue)), through `&mut Heap` (#930).
    MutableCell(TaggedValue),
    /// SRFI 124 ephemeron: a key/datum pair whose key the collector holds
    /// *weakly*, and whose datum it keeps alive only while the key is.
    ///
    /// Opaque to `write` and `display` (`#<ephemeron>`): SRFI 124 gives
    /// ephemerons no external representation, and showing the key would make a
    /// broken pair look like one holding `#f`.
    ///
    /// `None` once the collector has *broken* the pair. That is a distinct
    /// state rather than a pair of `#f`s, because SRFI 124 lets a key
    /// legitimately be `#f` and such a pair is not broken until collected.
    /// A plain field (4g.1, #1019): the collector breaks a pair after its
    /// mark phase, through `&mut Heap` (`break_ephemeron`), and nothing else
    /// writes it. PRD §9.9's form, `BWP` in key and datum, waits for stage
    /// 5's tag map.
    Ephemeron(Option<(TaggedValue, TaggedValue)>),
    /// A VM bytecode closure: its code's descriptor + captured free
    /// variables. It holds no environment: the namespace its code reads,
    /// writes and defines in is its unit's link table's, set when the VM
    /// loaded the unit, and the descriptor holds and traces that table
    /// (#836, #942, #943).
    VmClosure {
        /// The code's descriptor, a [`HeapObjectData::VmCode`]: what keeps
        /// the code loaded while the closure lives (#943).
        code: TaggedValue,
        free_vars: Vec<TaggedValue>,
    },
    /// A VM code descriptor (#942): a compiled procedure's constants, which
    /// this object holds and traces, nested descriptors among them; its
    /// unit's link table, which it holds and traces too (#943); and its
    /// body, which the heap's code store holds in the entry this object owns
    /// (`heap/code_store.rs`). `entry` names the entry and the body's
    /// address, which the VM reads on a switch of code with no access to the
    /// store. `unit` is the number the VM gave the code, which the sweep
    /// that frees this object reports with its body (the code-release hook,
    /// [`Heap::take_dead_vm_code`]).
    ///
    /// A unit's code lives while any of its descriptors is marked (#943,
    /// `PRD/GC_PRD.md` §9.7). The body leaves its entry once: when a sweep
    /// finds this object dead, or earlier, when the VM releases the code's
    /// unit as its form finishes, a unit that never escaped
    /// ([`Heap::release_vm_code`]). A released descriptor is poisoned: it
    /// holds no entry, no link table and [`Heap::RELEASED_VM_CODE_UNIT`],
    /// and in a check build its body address is [`CodeEntry::POISON`] and
    /// marking it panics, since nothing may reference it.
    VmCode {
        entry: CodeEntry,
        constants: Box<[TaggedValue]>,
        unit: u64,
        links: Option<Rc<crate::link_table::LinkTable>>,
    },
    /// A full VM continuation (`call/cc`), as decision 18's interim shape
    /// has it (GC stage 4e.5, #945; Q1 (a) on #782): one object whose
    /// payload is a boxed slice of words, written once, when the object is
    /// made, and never again. The VM lays the words out (its
    /// `types::continuation`): a head of its captured extents, each a heap
    /// vector or `()` (#944), and of fixnums, then a copy of its register
    /// stack's words, frames and registers (#908). Every word is a value
    /// or a fixnum, so the payload is traced word by word as a vector is,
    /// with no knowledge of frames, and charged as heap bytes from the
    /// allocation (D6 on #782, the rule #606 set).
    ///
    /// The registers a frame's map calls dead hold what the VM retires them
    /// with (`DEAD_SLOT` in a check build), which no store into the heap
    /// accepts and which the VM alone reads, and refuses: the allocation
    /// does not check the words, and only the VM makes one.
    ///
    /// Until 4e.5 the payload lived in a weak side table on `VmState`,
    /// behind a handle charged its size, and traced only once marking had
    /// reached the handle (`trace_weak_ids`).
    VmContinuation {
        /// The payload.
        words: Box<[TaggedValue]>,
    },
    /// A delimited VM continuation: a full one's shape, with the VM's
    /// delimited head (#945).
    VmDelimitedContinuation {
        /// The payload.
        words: Box<[TaggedValue]>,
    },
    /// A syntactic keyword bound as a value, so that import sets and export
    /// resolution can reach it through the ordinary path. Interned once per
    /// heap — see `Heap::core_syntax`.
    CoreSyntax(crate::core_syntax::CoreForm),
    /// Tombstone written by the GC sweep. Overwriting the dead slot (rather
    /// than leaving stale data until reuse) drops `Rc` payloads eagerly,
    /// which is what breaks closure ↔ environment cycles. Accessing a Free
    /// slot through `get_object` is a use-after-free bug.
    Free,
}

impl HeapObjectData {
    /// Get the type tag for this object
    #[inline]
    pub fn object_type(&self) -> HeapObjectType {
        match self {
            HeapObjectData::BigInt(_) => HeapObjectType::BigInt,
            HeapObjectData::Rational(_) => HeapObjectType::Rational,
            HeapObjectData::Real(_) => HeapObjectType::Real,
            HeapObjectData::Complex { .. } => HeapObjectType::Complex,
            HeapObjectData::Symbol(_) => HeapObjectType::Symbol,
            HeapObjectData::Bytevector(_) => HeapObjectType::Bytevector,
            HeapObjectData::Exception { .. } => HeapObjectType::Exception,
            HeapObjectData::Procedure(_) => HeapObjectType::Procedure,
            HeapObjectData::Port(_) => HeapObjectType::Port,
            HeapObjectData::Macro { .. } => HeapObjectType::Macro,
            HeapObjectData::RecordType { .. } => HeapObjectType::RecordType,
            HeapObjectData::Record { .. } => HeapObjectType::Record,
            HeapObjectData::Identifier(_) => HeapObjectType::Identifier,
            HeapObjectData::Continuation { .. } => HeapObjectType::Continuation,
            HeapObjectData::Closure { .. } => HeapObjectType::Closure,
            HeapObjectData::Parameter { .. } => HeapObjectType::Parameter,
            HeapObjectData::Promise(_) => HeapObjectType::Promise,
            HeapObjectData::PromiseBox(_) => HeapObjectType::PromiseBox,
            HeapObjectData::Values(_) => HeapObjectType::Values,
            HeapObjectData::EnvironmentSpecifier { .. } => HeapObjectType::Environment,
            HeapObjectData::PromptTag { .. } => HeapObjectType::PromptTag,
            HeapObjectData::LabelPlaceholder(_) => HeapObjectType::LabelPlaceholder,
            HeapObjectData::VmClosure { .. } => HeapObjectType::VmClosure,
            HeapObjectData::VmCode { .. } => HeapObjectType::VmCode,
            HeapObjectData::MutableCell(_) => HeapObjectType::MutableCell,
            HeapObjectData::Ephemeron(_) => HeapObjectType::Ephemeron,
            HeapObjectData::VmContinuation { .. } => HeapObjectType::VmContinuation,
            HeapObjectData::VmDelimitedContinuation { .. } => {
                HeapObjectType::VmDelimitedContinuation
            }
            HeapObjectData::CoreSyntax(_) => HeapObjectType::CoreSyntax,
            HeapObjectData::Free => HeapObjectType::Free,
        }
    }
}

// ============================================================================
// Heap Arena
// ============================================================================

/// How a chain of cdrs ends: [`Heap::spine`], whose tail is a word, and
/// [`Cx::spine`](crate::Cx::spine), whose tail is a `Value<'gc>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpineEnd<V = TaggedValue> {
    /// `()`: the chain is a proper list.
    Null,
    /// Some other value, which ends an improper list.
    Improper(V),
    /// The chain comes back to a pair it has already passed.
    Circular,
}

/// Heap arena for managing TaggedValue allocations
///
/// **The raw layer** (#831): `Heap`'s methods are outside the embedding API's
/// promise (`docs/README.md`, "Changing the embedding API"). They change
/// without a deprecated twin, and promise only the rules documented on them.
/// A host reaches them through a `SharedHeap`'s `borrow()`, such as that of
/// the heap the raw `Interpreter::backend().heap()` answers.
///
/// Uses typed storage for common object types to avoid dynamic dispatch.
/// Each object type has its own vector for cache-friendly access.
///
/// # Example
///
/// ```ignore
/// let mut heap = Heap::new();
///
/// // Allocate a pair
/// let pair = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::fixnum(2));
/// assert_eq!(heap.car(pair).as_fixnum_unchecked(), 1);
/// assert_eq!(heap.cdr(pair).as_fixnum_unchecked(), 2);
///
/// // Allocate a vector
/// let vec = heap.alloc_vector(vec![TaggedValue::fixnum(1), TaggedValue::fixnum(2)]);
/// assert_eq!(heap.vector_len(vec), 2);
/// ```
#[derive(Debug)]
pub struct Heap {
    /// Pair storage: (car, cdr) tuples
    pairs: Vec<(TaggedValue, TaggedValue)>,

    /// Vector storage
    vectors: Vec<Vec<TaggedValue>>,

    /// String storage (mutable Vec<char> for O(1) character access)
    strings: Vec<Vec<char>>,

    /// Generic object storage (BigInt, Rational, Symbol, etc.)
    objects: Vec<HeapObjectData>,

    /// Symbol intern table (name -> object index)
    symbol_table: std::collections::HashMap<String, TaggedValue>,

    /// Every scope set an identifier carries, once, by the id the identifier
    /// holds (`heap/scope_sets.rs`, #788). A plain field under the heap's
    /// borrow, as `symbol_table` is: no id leaves core (decision 18 on #782,
    /// pending the owner's ruling).
    scope_sets: ScopeSetTable,

    /// Where each identifier was read or expanded, once, by the id the
    /// identifier holds (`heap/documents.rs`, #791). A plain field under
    /// the heap's borrow, as the scope-set table is (decision 18 on #782,
    /// ruled 2026-11-26).
    documents: DocumentTable,

    /// Syntactic-keyword intern table, the exact shape of `symbol_table`:
    /// keyed by the thing being interned. Allocated lazily on first use and
    /// then permanent, because a marker *is* the identity of a form — two
    /// lookups of `begin` must return the same object however many
    /// environments it has been copied between.
    ///
    /// Rooted in `GcVisitor::new` beside `symbol_table`, and for the same
    /// reason — a dangling index here would break any collector, so it is a
    /// heap invariant rather than collector policy.
    ///
    /// [`CoreForm`]: crate::core_syntax::CoreForm
    core_syntax_table: std::collections::HashMap<crate::core_syntax::CoreForm, TaggedValue>,

    /// The heap's default continuation prompt tag, made on first use: what
    /// `(default-continuation-prompt-tag)` answers on every call, and the
    /// tag of a prompt installed with none, on both backends (#957), as
    /// Racket keeps one constant default tag. Rooted in `GcVisitor::new`, as
    /// `core_syntax_table` is: collecting it would let the next use make a
    /// different tag, which an abort to the first could not find.
    default_prompt_tag: Option<TaggedValue>,

    /// The interpreter's metadata: its feature set, command line, file
    /// system and library query (#703). Not heap storage. It needs to reach
    /// three places that never see each other — the desugarer's
    /// `cond-expand`, the library parser's and the `features` primitive — and
    /// until they take a `Cx`, which carries it, the heap is the one
    /// per-instance thing all three hold. (An earlier attempt threaded the
    /// feature set through each `Desugarer` construction site instead,
    /// missed four, and left `(features)` disagreeing with `cond-expand`.)
    /// Here by `Rc`, so a boundary can make a `Cx` with it (#704), until #707
    /// moves it to the hosts. It also holds the interpreter's current ports
    /// (#618), which teardown ([`teardown`]) puts back to the standard ones.
    instance: Rc<crate::instance::Instance>,

    /// Free list for pairs (indices of freed pairs)
    free_pairs: Vec<HeapIndex>,

    /// Free list for vectors
    free_vectors: Vec<HeapIndex>,

    /// Free list for strings
    free_strings: Vec<HeapIndex>,

    /// Free list for objects
    free_objects: Vec<HeapIndex>,

    /// Free list for the object slots of VM code descriptors, which no
    /// other object takes (`Heap::alloc_code_object`, #942).
    free_code_objects: Vec<HeapIndex>,

    /// Each arena's stale-reference state — every slot's generation, and
    /// whether it is free (`heap/check.rs`). Zero-sized without the checks.
    pair_checks: SlotChecks,
    vector_checks: SlotChecks,
    string_checks: SlotChecks,
    object_checks: SlotChecks,

    /// Allocations since the last GC: what `PATINA_GC_STRESS` counts.
    allocs_since_gc: usize,

    /// Bytes allocated, reclaimed and found live (`heap/account.rs`, #606):
    /// what the adaptive trigger counts and `(gc-stats)` reports.
    account: ByteAccount,

    /// The counts at which `note_alloc` raises the collection-pending flag.
    /// [`GcThreshold::NEVER`] (the default) is inert: only `request_gc`
    /// raises the flag. A backend installs its policy's threshold via
    /// `GcController::current_threshold` when heap and controller are paired,
    /// and `GcController::collect` re-installs it after each collection, as
    /// does `GcController::finish_collection` when the collection's finish
    /// moved L (the adaptive `2·L` term changes only at those two).
    gc_threshold: GcThreshold,

    /// The carrier (`heap/mutator.rs`), over its `Mutator`'s words
    /// (`patina_gc::mutator`, #699): `note_alloc` and `request_gc` post a
    /// collection there, zeroing its poll word, and `sweep` takes the post.
    /// It lives outside the heap's `RefCell`, shared by a pinned `Rc` with
    /// the machines ([`Heap::mutator`]), so a backend safe point is a
    /// single load with no borrow: the point of the design §6.1 trigger
    /// redesign, since the safe point used to ask a question whose answer
    /// only changes when something allocates.
    mutator: Pin<Rc<mutator::Carrier>>,

    /// What each collection cost and why it ran, the pause and MMU
    /// figures, and K16's high-water marks (`heap/telemetry.rs`, #648).
    telemetry: telemetry::Telemetry,

    /// The values and environments hosts keep across evaluations, each
    /// rooted until its handle is dropped, and the environments hosts hold by
    /// their own `Rc` (`heap/handles.rs`, #605, #620). Rooted in
    /// `GcVisitor::new`, beside the intern tables.
    handles: Rc<HandleTable>,

    /// Open `AssertNoGc` scopes: windows that must not reach a GC poll
    /// (`gc::AssertNoGc`, #624). Counted in check builds only
    /// (`GC_CHECK`), and asserted zero at every poll site. Shared through an
    /// `Rc<Cell>`, as the carrier is through an `Rc`, so a scope opens and
    /// closes without a heap borrow and a dispatch loop hoists the handle
    /// out of its loop.
    open_assert_no_gc: Rc<Cell<u32>>,

    /// Collections performed, and slots reclaimed by the last one. Recorded
    /// by `sweep` so `(gc-stats)` can report real collector activity without
    /// reaching into a backend-private collector.
    gc_collections: u64,
    gc_last_swept: usize,
    /// [`Heap::gc_last_ephemeron_checks`].
    pub(crate) gc_last_ephemeron_checks: u64,
    /// The objects the last collection found live, of every kind, by count
    /// (5a.0.8b, #1053): `live-bytes`' count, which like it moves only at a
    /// collection, and which no arena's layout decides.
    gc_live_objects: usize,

    /// Collections a primitive asked for at its call (`(gc)`, through
    /// `patina_primitives::Step::Collect`) where collection is deferred, and
    /// that were posted for a later safe point instead
    /// ([`Heap::defer_collection`], #639): `(gc-stats)`'s
    /// `deferred-collections`, which keeps the deferred windows visible.
    gc_deferred_collections: u64,

    /// Collections that descriptor pressure posted (`Heap::charge_file_port`,
    /// #607): `(gc-stats)`'s `descriptor-collections`.
    descriptor_collections: u64,

    /// A test's switch (#639): while set, [`GcController::safe_point`]
    /// collects nothing on this heap, so the only collections are the ones
    /// primitives ask for at their calls (`GcController::collect_at_call`).
    /// What lets a test show that `(gc)` collects at its call rather than at
    /// the safe point after it, which today comes before the caller's next
    /// instruction anyway (GC_PRD stage 3 removes that poll). Compiled only
    /// with `test-support`, a dev-dependency feature, so no build that ships
    /// has it.
    ///
    /// [`GcController::safe_point`]: crate::GcController::safe_point
    #[cfg(feature = "test-support")]
    skip_safe_points: bool,
    /// This heap's part of the GC census (#651): counted among the
    /// process's heaps, and measured when it is the first.
    #[cfg(feature = "gc-census")]
    census: crate::census::imp::HeapCensus,
    /// The range of the heap's reservation of address space (5a.2, #1053;
    /// `reservation::heap_reservation`), which its collector holds:
    /// [`Heap::reservation_range`].
    reservation_range: std::ops::Range<usize>,
    /// The heap's collector (5a.12c, #1053): `MarkRegion<CoreModel>` over
    /// the heap's reservation, which drives every collection, with the
    /// arenas lent as its foreign space (`heap/arena_space.rs`). No object
    /// is in its blocks before pairs move at stage 5b (#1054). `None` only
    /// while a collection has it out ([`Heap::take_region`]). Dropped with
    /// the heap, its reservation is unmapped. Last, so that it goes after
    /// everything else the heap holds.
    region: Option<patina_gc::MarkRegion<layouts::CoreModel>>,
}

/// `eqv?` on two inexact reals: identical bit patterns, not IEEE `==`.
///
/// R7RS 6.1 holds `eqv?` on inexact numbers only when they "yield the same
/// results ... when passed as arguments to any other procedure that can be
/// defined as a finite composition of Scheme's standard arithmetic
/// procedures". IEEE `==` misses that in both directions: it reports `+nan.0`
/// unequal to itself, and reports `0.0` equal to `-0.0` even though
/// `(/ 1.0 0.0)` is `+inf.0` while `(/ 1.0 -0.0)` is `-inf.0`.
///
/// Numeric `=` must NOT use this -- there IEEE semantics are correct. See
/// `numeric.rs` `num_equal`. `tagged_value_hash_depth` hashes reals by bit
/// pattern too, with all NaNs collapsed to one bucket, so hashing agrees.
#[inline]
fn real_eqv(a: f64, b: f64) -> bool {
    a.to_bits() == b.to_bits()
}

impl Heap {
    /// The interpreter's metadata (#703), which a boundary that holds the
    /// heap passes to the `Cx` it makes (#704). Here until #707 moves it to
    /// the hosts; the accessors below read and write it meanwhile.
    pub fn instance(&self) -> &Rc<crate::instance::Instance> {
        &self.instance
    }

    /// The configured program name followed by its arguments. A fresh
    /// interpreter starts with just `"patina"`, never the host process's flags.
    pub fn command_line(&self) -> std::cell::Ref<'_, [String]> {
        self.instance.command_line()
    }

    /// Configure `(command-line)`, keeping its required program-name element
    /// separate so even a program with no arguments has a nonempty list.
    pub fn set_command_line(&mut self, program_name: String, arguments: Vec<String>) {
        self.instance.set_command_line(program_name, arguments);
    }

    /// Install the runtime's non-loading library query before bootstrap.
    pub fn set_library_availability(
        &mut self,
        availability: Rc<dyn crate::features::LibraryAvailability>,
    ) {
        self.instance.set_library_availability(availability);
    }

    /// Clone the query handle, then release the heap borrow before calling it.
    pub fn library_availability(&self) -> Option<Rc<dyn crate::features::LibraryAvailability>> {
        self.instance.library_availability()
    }

    /// The feature identifiers `cond-expand` treats as true, which R7RS §4.2.1
    /// requires `(features)` to return — one list, one owner.
    pub fn features(&self) -> std::cell::Ref<'_, crate::features::FeatureRegistry> {
        self.instance.features()
    }

    /// Read the feature set and close it to further additions.
    ///
    /// The three consumers (`cond-expand` in the desugarer, `cond-expand` in
    /// the library parser, and the `features` primitive) read it through this
    /// rather than [`Heap::features`], which is what makes
    /// [`Heap::add_feature`]'s construction-only rule enforceable.
    pub fn features_and_close(&mut self) -> std::cell::Ref<'_, crate::features::FeatureRegistry> {
        self.instance.features_and_close()
    }

    /// Advertise one more feature. Backends call this once at construction to
    /// name themselves (`patina-vm`, `patina-tree-walker`), which is what lets
    /// a portable test file write `(cond-expand (patina-vm …) (else …))`
    /// instead of the harness carrying which backend it is.
    ///
    /// **Construction only, and enforced rather than trusted.** `cond-expand`
    /// is resolved at desugar time and baked into the `CoreExpr`, while
    /// `(features)` is read at run time — so a feature added after anything has
    /// been expanded makes the two disagree for that identifier, which is the
    /// invariant this whole arrangement exists to hold. The first read marks
    /// the set closed, and a later add trips an assertion in debug builds
    /// instead of producing a program whose `cond-expand` and `(features)`
    /// describe different implementations ([`Instance::add_feature`]).
    ///
    /// [`Instance::add_feature`]: crate::instance::Instance::add_feature
    pub fn add_feature(&mut self, name: &str) {
        self.instance.add_feature(name);
    }

    /// The root providers registered with this heap: register one to have
    /// every collection trace it until its token drops (#682).
    pub fn root_set(&self) -> &Rc<gc::RootSet> {
        self.handles.root_set()
    }

    /// Create a new empty heap
    pub fn new() -> Self {
        Self::with_capacity(0, 0, 0)
    }

    /// Create a heap with pre-allocated capacity. Its `PortTable` is
    /// registered with the thread's registry of tables, for exit to write
    /// out the file ports a program leaves open (#786).
    pub fn with_capacity(pairs: usize, vectors: usize, strings: usize) -> Self {
        let mutator = mutator::Carrier::new();
        let telemetry = telemetry::Telemetry::new();
        let account = ByteAccount::new(Pin::clone(&mutator));
        let handles = HandleTable::new(telemetry.heap_id, account.external_bytes_handle());
        port_table::register(handles.ports());
        let scope_sets = ScopeSetTable::new(account.external_bytes_handle());
        let documents = DocumentTable::new(account.external_bytes_handle());
        let reservation = reservation::heap_reservation();
        let base = reservation.base().addr().get();
        let reservation_range = base..base + reservation.size();
        let region = patina_gc::MarkRegion::with_reservation(reservation).unwrap_or_else(|error| {
            panic!("patina: the heap's collector over its reservation: {error} (#1053)")
        });
        if verify::protect_free_runs_from_env() {
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            region.spaces().set_protect_free_runs(true);
        }
        Self {
            instance: Rc::new(crate::instance::Instance::default()),
            pairs: Vec::with_capacity(pairs),
            vectors: Vec::with_capacity(vectors),
            strings: Vec::with_capacity(strings),
            objects: Vec::new(),
            symbol_table: std::collections::HashMap::new(),
            scope_sets,
            documents,
            core_syntax_table: std::collections::HashMap::new(),
            default_prompt_tag: None,
            free_pairs: Vec::new(),
            free_vectors: Vec::new(),
            free_strings: Vec::new(),
            free_objects: Vec::new(),
            free_code_objects: Vec::new(),
            pair_checks: SlotChecks::new(),
            vector_checks: SlotChecks::new(),
            string_checks: SlotChecks::new(),
            object_checks: SlotChecks::new(),
            allocs_since_gc: 0,
            account,
            gc_threshold: GcThreshold::NEVER,
            mutator,
            telemetry,
            handles,
            open_assert_no_gc: Rc::new(Cell::new(0)),
            gc_collections: 0,
            gc_last_swept: 0,
            gc_last_ephemeron_checks: 0,
            gc_live_objects: 0,
            gc_deferred_collections: 0,
            descriptor_collections: 0,
            #[cfg(feature = "test-support")]
            skip_safe_points: false,
            #[cfg(feature = "gc-census")]
            census: crate::census::imp::HeapCensus::new(),
            reservation_range,
            region: Some(region),
        }
    }

    /// The heap's collector, out of the heap for one collection, which
    /// lends it the heap beside it (`MarkSweepCollector`); put back with
    /// [`Heap::put_region`].
    pub(crate) fn take_region(&mut self) -> patina_gc::MarkRegion<layouts::CoreModel> {
        self.region
            .take()
            .expect("the heap's collector, taken out by a collection already running")
    }

    /// The collector [`Heap::take_region`] took out, back.
    pub(crate) fn put_region(&mut self, region: patina_gc::MarkRegion<layouts::CoreModel>) {
        debug_assert!(self.region.is_none(), "a second collector put back");
        self.region = Some(region);
    }

    /// The heap's reservation of address space, in bytes of the address
    /// space (5a.2, #1053): nothing is allocated from it before pairs move
    /// into blocks at stage 5b (#1054). For the teardown test, the
    /// `many_heaps` probe and
    /// `heap::budget`'s test under a real address-space limit.
    #[doc(hidden)]
    pub fn reservation_range(&self) -> std::ops::Range<usize> {
        self.reservation_range.clone()
    }

    /// The pair slots the next allocations take, the last first: a test's
    /// view of the free list, for the tests of a key that must not outlive
    /// its cell (#834; spike 4b.1's reuse test, #829).
    #[cfg(test)]
    pub(crate) fn free_pair_slots(&self) -> &[HeapIndex] {
        &self.free_pairs
    }

    /// Whether the last collection swept the object `value` named and
    /// nothing has been allocated in its place since: how a test shows a
    /// collection reclaimed something, in words that hold for every
    /// representation (5b.4, #1054). An arena slot answers from its free
    /// list; a block pair answers from its granule once 5b.5 moves pairs.
    /// Read right after a collection, before anything allocates.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn was_swept(&self, value: TaggedValue) -> bool {
        // Read under the tag: a block pair's word has no index.
        let index = || value.heap_index();
        if value.is_pair() && self.is_block_pair(value) {
            // A granule's answer comes with the move (5b.5's second PR).
            false
        } else if value.is_pair() {
            self.free_pairs.contains(&index())
        } else if value.is_vector() {
            self.free_vectors.contains(&index())
        } else if value.is_string() {
            self.free_strings.contains(&index())
        } else if value.is_object() {
            self.free_objects.contains(&index()) || self.free_code_objects.contains(&index())
        } else {
            false
        }
    }

    // =========================================================================
    // Handles (heap/handles.rs, #605)
    // =========================================================================

    /// A handle on `value`, which roots it until the handle is dropped: how a
    /// host keeps a value from one evaluation to the next.
    pub fn hold(&self, value: TaggedValue) -> Owned {
        self.handles.hold(value)
    }

    /// The value `handle` holds, raw: the next collection after the handle
    /// is dropped may free it. Panics on a handle from another heap, or one
    /// kept past this heap's teardown.
    pub fn held(&self, handle: &Owned) -> TaggedValue {
        self.handles.get(handle)
    }

    /// Make `handle` hold `value`. Panics as [`Heap::held`] does.
    pub fn set_held(&self, handle: &Owned, value: TaggedValue) {
        self.handles.replace(handle, value);
    }

    /// How many handles on this heap are alive.
    pub fn handle_count(&self) -> usize {
        self.handles.len()
    }

    /// The heap's list of its namespaces' placeholder stores (#836), which
    /// a namespace's first weak entry registers its store on
    /// (`Environment::link_record`).
    #[inline]
    pub(crate) fn placeholder_list(&self) -> &Rc<crate::placeholder_store::PlaceholderList> {
        self.handles.placeholders()
    }

    /// A handle on `env`, an environment of this heap, which roots it and
    /// what is bound in it until the handle is dropped (#620).
    ///
    /// Deprecated (#831): it holds any environment of the heap, a frame
    /// included, where a host's comes from `Interpreter::new_environment`.
    /// The VM refuses to evaluate in a frame it holds, with an error naming
    /// its kind, where the tree-walker evaluates in one (#835).
    /// [`Heap::hold_namespace`] holds only a namespace (#835); this goes at
    /// stage 5e.
    #[deprecated(
        note = "use `Interpreter::new_environment`, which answers an environment held; this \
                holds any environment of the heap, a frame included, and goes at stage 5e (#831)"
    )]
    pub fn hold_environment(&self, env: Rc<crate::environment::Environment>) -> OwnedEnvironment {
        self.assert_own(&env);
        self.handles.hold_environment(env)
    }

    /// A handle on `env`, a namespace of this heap — the global namespace, a
    /// library's, a specifier's, or a host namespace — which roots it and
    /// what is bound in it until the handle is dropped (#620). Panics on a
    /// frame or a frame of temporaries, as on another heap's environment: a
    /// handle holds a namespace (#831's ruling on question 1, #835). Raw, as
    /// `Heap` is. Keep the handle for as long as the namespace is in use: a
    /// collection while no handle holds a namespace nothing else roots (one
    /// `Environment::with_heap` made, or a host namespace whose handles were
    /// all dropped) frees what is bound there, and holding it again does not
    /// bring that back (#857, #839).
    pub fn hold_namespace(&self, env: Rc<crate::environment::Environment>) -> OwnedEnvironment {
        self.assert_own(&env);
        assert!(
            env.is_namespace(),
            "a frame or a frame of temporaries: a handle holds only a namespace (#831)"
        );
        self.handles.hold_environment(env)
    }

    /// A handle on `global`, a backend's global environment, of this heap:
    /// a namespace through [`Heap::hold_namespace`], and until stage 5e a
    /// frame through the deprecated holder, so that a host backend, or a
    /// tree-walker `Evaluator`, whose global is a frame keeps running
    /// (#839; question 4 (b), ruled 2026-11-16). What
    /// `Backend::global_namespace` answers. Not an interface: it loses its
    /// frame branch, or goes, at 5e. Deprecated with the holder its frame
    /// branch reaches, since it holds any environment of the heap as that
    /// one does: a host holds a namespace with [`Heap::hold_namespace`].
    #[doc(hidden)]
    #[deprecated(
        note = "workspace-internal: `Backend::global_namespace`'s route, which holds a frame global \
                through the deprecated holder until stage 5e; hold a namespace with \
                `hold_namespace` (#839)"
    )]
    #[allow(
        deprecated,
        reason = "a frame global is held through the deprecated holder until it goes at stage 5e \
                  (#839, question 4 (b))"
    )]
    pub fn hold_global(&self, global: Rc<crate::environment::Environment>) -> OwnedEnvironment {
        if global.is_namespace() {
            self.hold_namespace(global)
        } else {
            self.hold_environment(global)
        }
    }

    /// A new host namespace over `parent`, this heap's parentless namespace,
    /// held (#835): what `Interpreter::new_environment` answers. A host
    /// namespace is made only here, so none that is not held leaves core.
    /// Panics as `Environment::host_namespace` does on any other parent.
    ///
    /// Borrow-free beyond `&self`: the namespace's charge goes through the
    /// heap's account handle, and nothing is allocated in the arenas.
    pub fn new_host_namespace(
        &self,
        parent: &Rc<crate::environment::Environment>,
    ) -> OwnedEnvironment {
        self.assert_own(parent);
        self.hold_namespace(Rc::new(crate::environment::Environment::host_namespace(
            Rc::clone(parent),
        )))
    }

    /// The environment `handle` holds. The handle roots it, not this `Rc`:
    /// keep the handle while the environment is in use. A collection while
    /// no handle holds a namespace that nothing else roots (one
    /// `Environment::with_heap` made, or a host namespace whose handles were
    /// all dropped) frees what is bound there, and holding this `Rc` again
    /// with [`Heap::hold_namespace`] does not bring that back (#857, #839).
    /// Panics as [`Heap::held`] does.
    pub fn held_environment(
        &self,
        handle: &OwnedEnvironment,
    ) -> Rc<crate::environment::Environment> {
        self.handles.get_environment(handle)
    }

    /// Trace `env`, an environment of this heap that a host holds by its own
    /// `Rc`, at every collection for as long as anything holds it (#620).
    /// Tracking one twice tracks it once.
    pub fn track_environment(&self, env: &Rc<crate::environment::Environment>) {
        self.assert_own(env);
        self.handles.track(env);
    }

    /// Panic unless `env` allocates in this heap: tracing another heap's
    /// environment would mark its slots in this one's bits.
    fn assert_own(&self, env: &crate::environment::Environment) {
        assert!(
            env.heap_id() == self.id(),
            "an environment of another heap: a handle roots only its own heap's"
        );
    }

    /// This heap's number, which its collector's log names it by
    /// (`Telemetry::heap_id`) and its environments carry
    /// ([`Environment::heap_id`](crate::environment::Environment::heap_id)).
    #[inline]
    pub fn id(&self) -> u64 {
        self.telemetry.heap_id
    }

    // =========================================================================
    // GC bookkeeping (see heap/gc.rs and docs/GC_DESIGN.md)
    // =========================================================================

    /// Allocations since the last collection.
    pub fn allocs_since_gc(&self) -> usize {
        self.allocs_since_gc
    }

    /// The single invariant of the trigger design: the pending flag is up
    /// whenever either count has reached its threshold (or `(gc)` raised it
    /// directly). Descriptor pressure is compared where a file port opens
    /// (`Heap::charge_file_port`), the only place its count grows.
    #[inline]
    fn refresh_gc_pending(&self) {
        if self.allocs_since_gc >= self.gc_threshold.allocations
            || self.bytes_since_gc() >= self.gc_threshold.bytes
        {
            self.account.shared.raise_pending();
        }
    }

    /// Sets the frame epoch, for the test that forces its wrap (#991).
    #[cfg(test)]
    pub(crate) fn set_frame_epoch_for_test(&mut self, epoch: u32) {
        assert!((1..=crate::environment::EPOCH_MAX).contains(&epoch));
        self.account.frame_epoch = epoch;
        self.account.shared.frame_epoch.set(epoch);
    }

    /// The frame epoch now (#991), for the tests.
    #[cfg(test)]
    pub(crate) fn frame_epoch(&self) -> u32 {
        self.account.frame_epoch
    }

    /// The frame account's two figures (#991): what the last marking counted,
    /// and what has been charged since the last sweep, by captures and, since
    /// 4f.6b, by the growth of frames charged this epoch. For the tests.
    #[cfg(test)]
    pub(crate) fn frame_account(&self) -> (usize, usize) {
        (
            self.account.frames_held,
            self.account.frames_charged + self.account.shared.frames_grown(),
        )
    }

    /// Count `bytes` of frames a capture charged (#991,
    /// `Environment::charge_captured`): toward `bytes-allocated` and the
    /// trigger, as an allocation's, and into the frame account the driver
    /// settles after the sweep (`Heap::settle_frames`,
    /// `ByteAccount::frames_charged`); not toward the allocations,
    /// since no object was made. A capture's charge alone: a frame's growth
    /// after it goes through `ExternalBytes::charge_frame_growth` (4f.6b),
    /// since the define that grows a frame has no heap.
    #[inline]
    fn note_frames(&mut self, bytes: usize) {
        if bytes == 0 {
            return;
        }
        self.account.frames_charged += bytes;
        if self.account.shared.count(bytes) >= self.gc_threshold.bytes {
            self.account.shared.raise_pending();
        }
    }

    /// Count one allocation of `bytes` — its slot and its payload
    /// (`heap/account.rs`) — raising the collection-pending flag when the
    /// policy's threshold is crossed. Called by every `alloc_*`; this is
    /// where the collection decision is *made*, so safe points only have to
    /// read the flag (design §6.1).
    ///
    /// The byte count is shared with the external-bytes handles
    /// (`heap/account.rs`), which add to it without the heap.
    #[inline]
    fn note_alloc(&mut self, bytes: usize) {
        self.allocs_since_gc += 1;
        let since_gc = self.account.shared.count(bytes);
        if self.allocs_since_gc >= self.gc_threshold.allocations
            || since_gc >= self.gc_threshold.bytes
        {
            self.account.shared.raise_pending();
        }
    }

    /// The heap's carrier (`heap/mutator.rs`, #699). A machine clones the
    /// handle once, at its construction, so that its safe point is a single
    /// load of the poll word with no `RefCell` borrow.
    pub fn mutator(&self) -> &Pin<Rc<mutator::Carrier>> {
        &self.mutator
    }

    /// A handle that posts events to this heap's carrier from any thread, or
    /// from a signal handler (`heap/interrupt.rs`, #701). It outlives the
    /// heap harmlessly: once the carrier is dropped, its posts do nothing.
    pub fn interrupt_handle(&self) -> interrupt::InterruptHandle {
        self.mutator.interrupt_handle()
    }

    /// The collector attributes of this heap (`patina_gc::attrs`, #699), fixed
    /// for its life.
    pub fn gc_attrs(&self) -> attrs::GcAttrs {
        attrs::GcAttrs::ARENA
    }

    /// The installed threshold: each count's limit, `usize::MAX` for one the
    /// GC mode does not use. What `(gc-stats)` shows beside each count.
    pub fn gc_threshold(&self) -> GcThreshold {
        self.gc_threshold
    }

    /// Install the threshold at which `note_alloc` raises the pending flag.
    /// Called with `GcController::current_threshold` when heap and
    /// controller are paired, again after each collection, and once more
    /// when the collection's finish moved L (the adaptive term changes only
    /// at those two). Raises the flag immediately if a count already exceeds
    /// the new threshold, and never lowers it.
    pub fn set_gc_threshold(&mut self, threshold: GcThreshold) {
        self.gc_threshold = threshold;
        // Mirrored where an external charge, which has no heap, compares.
        self.account.shared.threshold.set(threshold.bytes);
        self.refresh_gc_pending();
    }

    /// Ask for a collection at the next backend safe point.
    ///
    /// Raises the pending flag — honored regardless of the installed
    /// threshold — and `sweep` lowers it. `(gc)` no longer comes here: it
    /// collects at its call (`GcController::collect_at_call`, #639), and
    /// posts through [`Heap::defer_collection`] only where it cannot.
    pub fn request_gc(&mut self) {
        self.account.shared.raise_pending();
    }

    /// Post a collection that was asked for at a call where collection is
    /// deferred — a nested loop, a library body loaded under a holder's guard
    /// — for the next safe point that may collect, and count it (#639). What
    /// `GcController::collect_at_call` does when it cannot collect.
    pub fn defer_collection(&mut self) {
        self.request_gc();
        self.gc_deferred_collections += 1;
    }

    /// Collections performed against this heap.
    pub fn gc_collections(&self) -> u64 {
        self.gc_collections
    }

    /// Slots reclaimed by the most recent collection.
    pub fn gc_last_swept(&self) -> usize {
        self.gc_last_swept
    }

    /// How many times the last collection's ephemeron fixpoint asked
    /// whether an ephemeron's key was marked: once per ephemeron marking
    /// reached since 5a.12b (#609), where the round-based fixpoint before it
    /// asked once per pending ephemeron per round, about n²/2 times on a
    /// chain of n built against the marking's order. What #609's counted
    /// test reads; no measure of time.
    pub fn gc_last_ephemeron_checks(&self) -> u64 {
        self.gc_last_ephemeron_checks
    }

    /// The objects the most recent collection found live, of every kind:
    /// 0 before the first.
    pub fn gc_live_objects(&self) -> usize {
        self.gc_live_objects
    }

    /// Collections asked for at a call that were posted instead, because
    /// collection was deferred there ([`Heap::defer_collection`]).
    pub fn gc_deferred_collections(&self) -> u64 {
        self.gc_deferred_collections
    }

    /// Turn every safe point's collection on this heap off, or back on: the
    /// test switch `skip_safe_points` describes. Compiled only with
    /// `test-support`.
    #[cfg(feature = "test-support")]
    #[doc(hidden)]
    pub fn set_skip_safe_points(&mut self, skip: bool) {
        self.skip_safe_points = skip;
    }

    /// Whether the test switch is on.
    #[cfg(feature = "test-support")]
    pub(crate) fn skips_safe_points(&self) -> bool {
        self.skip_safe_points
    }

    // =========================================================================
    // Pair Operations
    // =========================================================================

    /// Allocate a new pair (cons cell).
    ///
    /// Callers may hold partial structures in Rust locals across `alloc_*`
    /// calls: collection runs only at the backend loops' safe points, never
    /// inside allocation (see `docs/GC_DESIGN.md` §6), so such partials
    /// need no GC root.
    #[inline]
    pub fn alloc_pair(&mut self, car: TaggedValue, cdr: TaggedValue) -> TaggedValue {
        check_storable(car, "pair");
        check_storable(cdr, "pair");
        self.note_alloc(PAIR_SLOT_BYTES);
        let pair = if let Some(free) = self.free_pairs.pop() {
            self.pairs[free as usize] = (car, cdr);
            // SAFETY: `free` is the pair arena's slot just written with
            // the new pair, in this heap.
            self.pair_checks.reuse(unsafe { TaggedValue::pair(free) })
        } else {
            let index = self.pairs.len() as HeapIndex;
            self.pairs.push((car, cdr));
            self.pair_checks.push();
            // SAFETY: `index` is the pair arena's slot just pushed with
            // the new pair, in this heap.
            unsafe { TaggedValue::pair(index) }
        };
        #[cfg(feature = "gc-census")]
        self.census_alloc(pair);
        pair
    }

    /// Get pair contents
    #[inline(always)]
    pub fn get_pair(&self, ptr: TaggedValue) -> (TaggedValue, TaggedValue) {
        debug_assert!(ptr.is_pair());
        self.pair_checks.check("pair", ptr);
        self.pairs[ptr.heap_index() as usize]
    }

    /// Whether `word` names a live pair in the generation it was made in
    /// (#621): false for a slot the sweep freed, and for one freed and
    /// reused since, in a check build; true in a plain release build, which
    /// keeps no generations. For a check build's own checks that a table
    /// outside the arenas names no freed pair (`PlaceholderList::check_swept`,
    /// #836), which report with their own message where the accessors would
    /// panic with the stale-reference check's.
    pub(crate) fn pair_is_live(&self, word: TaggedValue) -> bool {
        debug_assert!(word.is_pair());
        self.pair_checks.stamp(word) == word
    }

    /// Get car of a pair
    #[inline(always)]
    pub fn car(&self, ptr: TaggedValue) -> TaggedValue {
        self.get_pair(ptr).0
    }

    /// Get cdr of a pair
    #[inline(always)]
    pub fn cdr(&self, ptr: TaggedValue) -> TaggedValue {
        self.get_pair(ptr).1
    }

    /// Set car of a pair (for set-car!)
    #[inline(always)]
    pub(crate) fn set_car(&mut self, ptr: TaggedValue, value: TaggedValue) {
        debug_assert!(ptr.is_pair());
        self.pair_checks.check("pair", ptr);
        check_storable(value, "pair");
        crate::census::store(crate::census::Site::SetCar, Some(ptr), value);
        store_word(&mut self.pairs[ptr.heap_index() as usize].0, value);
    }

    /// Set cdr of a pair (for set-cdr!)
    #[inline(always)]
    pub(crate) fn set_cdr(&mut self, ptr: TaggedValue, value: TaggedValue) {
        debug_assert!(ptr.is_pair());
        self.pair_checks.check("pair", ptr);
        check_storable(value, "pair");
        crate::census::store(crate::census::Site::SetCdr, Some(ptr), value);
        store_word(&mut self.pairs[ptr.heap_index() as usize].1, value);
    }

    /// Store `value` into a binding cell's value word (#834,
    /// `binding_record.rs`): the funnel's checks, then the census at `site`
    /// with the cell as holder. Every store into a cell names its site: the
    /// cell may be old and the value young, an old-to-young edge stage 7's
    /// barrier must see. A cell is a pair, but this is not `set-car!`, so it
    /// never counts as `SetCar`.
    #[inline(always)]
    pub(crate) fn store_cell(
        &mut self,
        cell: TaggedValue,
        value: TaggedValue,
        site: crate::census::Site,
    ) {
        debug_assert!(cell.is_pair());
        self.pair_checks.check("pair", cell);
        check_storable(value, "binding cell");
        crate::census::store(site, Some(cell), value);
        store_word(&mut self.pairs[cell.heap_index() as usize].0, value);
    }

    /// Re-point a binding record at `cell` (#834, `binding_record.rs`).
    /// Logged at `EnvRecordRepoint` with the record as holder: the record
    /// may be old and the cell young, an old-to-young edge stage 7's barrier
    /// must see.
    #[inline]
    pub(crate) fn set_record_cell(&mut self, record: TaggedValue, cell: TaggedValue) {
        debug_assert!(record.is_pair() && cell.is_pair());
        self.pair_checks.check("pair", record);
        self.pair_checks.check("pair", cell);
        crate::census::store(crate::census::Site::EnvRecordRepoint, Some(record), cell);
        store_word(&mut self.pairs[record.heap_index() as usize].0, cell);
    }

    /// A read-through record (#835), or a placeholder (#836), becomes a
    /// record of its own over `cell` (`Record::adopt`): the cell in its car,
    /// logged at `EnvRecordRepoint` as any re-point is, then the flags fixnum
    /// 0 in its cdr where its parent's record or its placeholder flag was,
    /// logged at the same site as an immediate store.
    #[inline]
    pub(crate) fn adopt_record(&mut self, record: TaggedValue, cell: TaggedValue) {
        self.set_record_cell(record, cell);
        let flags = TaggedValue::fixnum(0);
        crate::census::store(crate::census::Site::EnvRecordRepoint, Some(record), flags);
        store_word(&mut self.pairs[record.heap_index() as usize].1, flags);
    }

    // =========================================================================
    // Vector Operations
    // =========================================================================

    /// Allocate a new vector
    pub fn alloc_vector(&mut self, elements: Vec<TaggedValue>) -> TaggedValue {
        if GC_CHECK {
            elements.iter().for_each(|&e| check_storable(e, "vector"));
        }
        self.note_alloc(VECTOR_SLOT_BYTES + account::vector_payload(&elements));
        let vector = if let Some(free) = self.free_vectors.pop() {
            self.vectors[free as usize] = elements;
            // SAFETY: `free` is the vector arena's slot just written with
            // the new vector, in this heap.
            self.vector_checks
                .reuse(unsafe { TaggedValue::vector(free) })
        } else {
            let index = self.vectors.len() as HeapIndex;
            self.vectors.push(elements);
            self.vector_checks.push();
            // SAFETY: `index` is the vector arena's slot just pushed with
            // the new vector, in this heap.
            unsafe { TaggedValue::vector(index) }
        };
        #[cfg(feature = "gc-census")]
        self.census_alloc(vector);
        vector
    }

    /// Allocate a vector filled with a value
    pub fn alloc_vector_fill(&mut self, len: usize, fill: TaggedValue) -> TaggedValue {
        self.alloc_vector(vec![fill; len])
    }

    /// Get vector length
    #[inline(always)]
    pub fn vector_len(&self, ptr: TaggedValue) -> usize {
        debug_assert!(ptr.is_vector());
        self.vector_checks.check("vector", ptr);
        self.vectors[ptr.heap_index() as usize].len()
    }

    /// Get vector element
    #[inline(always)]
    pub fn vector_ref(&self, ptr: TaggedValue, index: usize) -> TaggedValue {
        debug_assert!(ptr.is_vector());
        self.vector_checks.check("vector", ptr);
        self.vectors[ptr.heap_index() as usize][index]
    }

    /// The element at `index`, or `None` past the end: one element by
    /// value, where [`Self::vector_slice`] lends the whole payload. The VM's
    /// inline `vector-ref` reads through it, so that the instruction needs
    /// no slice once stage 5 lays a vector out in a block (#1053).
    #[inline(always)]
    pub fn vector_get(&self, ptr: TaggedValue, index: usize) -> Option<TaggedValue> {
        debug_assert!(ptr.is_vector());
        self.vector_checks.check("vector", ptr);
        self.vectors[ptr.heap_index() as usize].get(index).copied()
    }

    /// Set vector element (for vector-set!)
    #[inline(always)]
    pub(crate) fn vector_set(&mut self, ptr: TaggedValue, index: usize, value: TaggedValue) {
        self.vector_store(crate::census::Site::VectorSet, ptr, index, value);
    }

    /// [`Self::vector_set`], counted in the census at `site`: the funnel's
    /// vector stores, the VM's inline `vector-set!` apart (#708).
    #[inline(always)]
    pub(crate) fn vector_store(
        &mut self,
        site: crate::census::Site,
        ptr: TaggedValue,
        index: usize,
        value: TaggedValue,
    ) {
        debug_assert!(ptr.is_vector());
        self.vector_checks.check("vector", ptr);
        check_storable(value, "vector");
        crate::census::store(site, Some(ptr), value);
        store_word(&mut self.vectors[ptr.heap_index() as usize][index], value);
    }

    /// Get a slice of the vector
    pub fn vector_slice(&self, ptr: TaggedValue) -> &[TaggedValue] {
        debug_assert!(ptr.is_vector());
        self.vector_checks.check("vector", ptr);
        &self.vectors[ptr.heap_index() as usize]
    }

    /// An initializing store into element `index` of a vector no one else
    /// has seen yet: [`Fresh::init`](crate::Fresh::init)'s write. Checked as
    /// a store is, and not counted in the census, which counts the stores
    /// into objects already made. Panics past the end.
    #[inline]
    pub(crate) fn vector_init(&mut self, ptr: TaggedValue, index: usize, value: TaggedValue) {
        debug_assert!(ptr.is_vector());
        self.vector_checks.check("vector", ptr);
        check_storable(value, "vector");
        store_word(&mut self.vectors[ptr.heap_index() as usize][index], value);
    }

    // =========================================================================
    // String Operations
    // =========================================================================

    /// Allocate a new string from a String (converts to Vec<char> internally)
    pub fn alloc_string(&mut self, s: String) -> TaggedValue {
        self.alloc_string_chars(s.chars().collect())
    }

    /// Allocate a new string from Vec<char> (primary method)
    pub fn alloc_string_chars(&mut self, chars: Vec<char>) -> TaggedValue {
        self.note_alloc(STRING_SLOT_BYTES + account::string_payload(&chars));
        let string = if let Some(free) = self.free_strings.pop() {
            self.strings[free as usize] = chars;
            // SAFETY: `free` is the string arena's slot just written with
            // the new string, in this heap.
            self.string_checks
                .reuse(unsafe { TaggedValue::string(free) })
        } else {
            let index = self.strings.len() as HeapIndex;
            self.strings.push(chars);
            self.string_checks.push();
            // SAFETY: `index` is the string arena's slot just pushed with
            // the new string, in this heap.
            unsafe { TaggedValue::string(index) }
        };
        #[cfg(feature = "gc-census")]
        self.census_alloc(string);
        string
    }

    /// Allocate a string from a &str
    pub fn alloc_str(&mut self, s: &str) -> TaggedValue {
        self.alloc_string(s.to_string())
    }

    /// Get string characters as a slice (O(1) access)
    #[inline(always)]
    pub fn get_string_chars(&self, ptr: TaggedValue) -> &[char] {
        debug_assert!(ptr.is_string());
        self.string_checks.check("string", ptr);
        &self.strings[ptr.heap_index() as usize]
    }

    /// Write `ch` into `range` of a native heap string, in place:
    /// `string-fill!`'s write. Panics past the end.
    #[inline]
    pub(crate) fn string_fill_chars(
        &mut self,
        ptr: TaggedValue,
        range: std::ops::Range<usize>,
        ch: char,
    ) {
        debug_assert!(ptr.is_string());
        self.string_checks.check("string", ptr);
        self.strings[ptr.heap_index() as usize][range].fill(ch);
    }

    /// Write `chars` into a native heap string from `at`, in place:
    /// `string-copy!`'s write. Panics past the end.
    #[inline]
    pub(crate) fn string_copy_chars(&mut self, ptr: TaggedValue, at: usize, chars: &[char]) {
        debug_assert!(ptr.is_string());
        self.string_checks.check("string", ptr);
        self.strings[ptr.heap_index() as usize][at..at + chars.len()].copy_from_slice(chars);
    }

    /// Set a single character in a native heap string
    #[inline]
    pub fn string_set_char(&mut self, ptr: TaggedValue, index: usize, ch: char) {
        debug_assert!(ptr.is_string());
        self.string_checks.check("string", ptr);
        self.strings[ptr.heap_index() as usize][index] = ch;
    }

    /// Convert a native heap string to a UTF-8 String (for I/O, file paths, etc.)
    pub fn get_string_as_utf8(&self, ptr: TaggedValue) -> String {
        self.get_string_chars(ptr).iter().collect()
    }

    /// Get string length in characters (O(1))
    #[inline(always)]
    pub fn string_char_len(&self, ptr: TaggedValue) -> usize {
        self.get_string_chars(ptr).len()
    }

    // =========================================================================
    // Generic Object Operations
    // =========================================================================

    /// Allocate a BigInt
    pub fn alloc_bigint(&mut self, n: BigInt) -> TaggedValue {
        self.alloc_object(HeapObjectData::BigInt(n))
    }

    /// Allocate a Rational
    pub fn alloc_rational(&mut self, r: BigRational) -> TaggedValue {
        self.alloc_object(HeapObjectData::Rational(r))
    }

    /// Allocate a Real (boxed f64)
    pub fn alloc_real(&mut self, f: f64) -> TaggedValue {
        self.alloc_object(HeapObjectData::Real(f))
    }

    /// Allocate a Complex number
    pub fn alloc_complex(&mut self, real: TaggedValue, imag: TaggedValue) -> TaggedValue {
        self.alloc_object(HeapObjectData::Complex { real, imag })
    }

    /// Allocate a bytevector
    pub fn alloc_bytevector(&mut self, bytes: Vec<u8>) -> TaggedValue {
        self.alloc_object(HeapObjectData::Bytevector(bytes))
    }

    /// Allocate an exception object
    ///
    /// Creates a native TaggedValue exception with the given kind, message, and irritants.
    pub fn alloc_exception(
        &mut self,
        kind: crate::error::ExceptionKind,
        message: String,
        irritants: Vec<TaggedValue>,
    ) -> TaggedValue {
        self.alloc_object(HeapObjectData::Exception {
            kind,
            message,
            irritants,
        })
    }

    /// Allocate a primitive procedure, charged its slot alone (#637). A
    /// tree-walker closure is [`Self::alloc_closure`]'s since #990.
    ///
    /// # Panics
    ///
    /// In a check build, if `proc` is shared: a procedure is its slot, which
    /// `eq?` compares (4g.7, #1025), so no two slots may hold one `Rc`.
    pub fn alloc_procedure(&mut self, proc: Rc<crate::procedure::Procedure>) -> TaggedValue {
        if GC_CHECK {
            assert_eq!(
                Rc::strong_count(&proc),
                1,
                "alloc_procedure: a shared `Rc`, which another slot may hold"
            );
        }
        self.alloc_object(HeapObjectData::Procedure(proc))
    }

    /// Allocate a native port: an entry in the heap's `PortTable` holding
    /// `port`, and an object naming it (#785). An open file port is charged
    /// here, once, whichever primitive opened it: its buffer as external
    /// bytes, and its descriptor toward descriptor pressure
    /// (`Heap::charge_file_port`, #607). It gives both back when it closes.
    ///
    /// An open file port's object is registered with the `FinalRegistry`
    /// (`heap/finalize.rs`): the collection that finds it dead queues it,
    /// and the drain after the collection drops the entry's `Rc`, which
    /// writes the port out and closes it when it was the last (#785).
    pub fn alloc_port(&mut self, port: Rc<crate::port::Port>) -> TaggedValue {
        let file = port.hold_file_charge(|| self.charge_file_port());
        let id = self.handles.ports().insert(port, file);
        let object = self.alloc_object(HeapObjectData::Port(id));
        self.handles.ports().set_owner(id, object);
        if file {
            (self.handles.finals()).register(object, finalize::FinalKind::Port, id.number());
        }
        object
    }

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
        body: Rc<crate::compiled_macro::CompiledMacro>,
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
        body: Rc<crate::compiled_macro::CompiledMacro>,
        literals: Vec<TaggedValue>,
        relinks: Vec<crate::binding_record::CarriedRelink>,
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
                    carried_record_of_the_wrong_kind(relink.spelling(), kind);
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
        let payload = host_payloads::MacroPayload::new(body, relinks.into_boxed_slice());
        let id = (self.handles.payloads()).register(HostPayload::Macro(Rc::new(payload)));
        let object = self.alloc_object(HeapObjectData::Macro {
            id,
            literals: literals.into_boxed_slice(),
            scopes,
            carried,
        });
        self.handles.payloads().set_owner(id, object);
        object
    }

    /// A new record type named `name` with the fields `fields`, each
    /// interned as a symbol (4g.5, #1023). Generative: each call answers a
    /// type no other is `eq?` to, whatever its name and fields.
    pub fn alloc_record_type(&mut self, name: &str, fields: &[&str]) -> TaggedValue {
        let name = self.intern_symbol(name);
        let fields = fields
            .iter()
            .map(|field| self.intern_symbol(field))
            .collect();
        self.alloc_object(HeapObjectData::RecordType { name, fields })
    }

    /// Allocate a native record instance of the type `record_type`, a
    /// `RecordType` object, its fields copied from `fields`: only the funnel
    /// writes them afterwards, through `&mut Heap` (#708, #1024).
    ///
    /// # Panics
    ///
    /// In a check build, if `record_type` is no record type.
    pub fn alloc_record(
        &mut self,
        record_type: TaggedValue,
        fields: &[TaggedValue],
    ) -> TaggedValue {
        if GC_CHECK {
            assert!(
                self.is_record_type(record_type),
                "alloc_record: {record_type:?} is no record type"
            );
        }
        self.alloc_object(HeapObjectData::Record {
            record_type,
            fields: fields.into(),
        })
    }

    /// The funnel's write of the record `record`'s field `index` (4g.6,
    /// #1024), as [`Self::write_mutable_cell`] writes a cell's value: through
    /// `&mut Heap`, since nothing answers a `&mut HeapObjectData`.
    pub(crate) fn write_record_field(
        &mut self,
        record: TaggedValue,
        index: usize,
        value: TaggedValue,
    ) -> Result<(), &'static str> {
        if !record.is_object() {
            return Err("a record's field of a non-record");
        }
        self.object_checks.check("object", record);
        let HeapObjectData::Record { fields, .. } = &mut self.objects[record.heap_index() as usize]
        else {
            return Err("a record's field of a non-record");
        };
        let Some(field) = fields.get_mut(index) else {
            return Err("a record's field past its last");
        };
        check_storable(value, "record");
        crate::census::store(crate::census::Site::RecordSet, Some(record), value);
        *field = value;
        Ok(())
    }

    /// Get exception data from a TaggedValue (if it's an Exception object)
    pub fn get_exception(
        &self,
        tagged: TaggedValue,
    ) -> Option<(&crate::error::ExceptionKind, &str, &[TaggedValue])> {
        if !tagged.is_object() {
            return None;
        }
        self.object_checks.check_if_present("object", tagged);
        let index = tagged.heap_index() as usize;
        match self.objects.get(index)? {
            HeapObjectData::Exception {
                kind,
                message,
                irritants,
            } => Some((kind, message, irritants)),
            _ => None,
        }
    }

    /// Intern a symbol (returns existing if already interned)
    pub fn intern_symbol(&mut self, name: &str) -> TaggedValue {
        // The table holds the word the allocation answered (5a.0.7,
        // #1053): a symbol is never freed, so that word is the symbol's for
        // the heap's life, and no index is turned back into a reference.
        if let Some(&symbol) = self.symbol_table.get(name) {
            symbol
        } else {
            let tagged = self.alloc_object(HeapObjectData::Symbol(Rc::from(name)));
            self.symbol_table.insert(name.to_string(), tagged);
            tagged
        }
    }

    /// The marker bound to a syntactic keyword, interning it on first use.
    ///
    /// One object per form per heap, so `eqv?` answers yes for two references
    /// to the same keyword however they were imported — which is what lets a
    /// renamed `blk` and the original `begin` still be one form.
    pub fn core_syntax(&mut self, form: crate::core_syntax::CoreForm) -> TaggedValue {
        if let Some(&marker) = self.core_syntax_table.get(&form) {
            marker
        } else {
            let tagged = self.alloc_object(HeapObjectData::CoreSyntax(form));
            self.core_syntax_table.insert(form, tagged);
            tagged
        }
    }

    /// The marker of `form` if one has been interned ([`Heap::core_syntax`]),
    /// without interning it: for a comparison by identity, which no marker
    /// not yet made can pass (#704).
    pub fn interned_core_syntax(&self, form: crate::core_syntax::CoreForm) -> Option<TaggedValue> {
        self.core_syntax_table.get(&form).copied()
    }

    /// The form this value denotes, if it is a syntactic-keyword marker.
    #[inline]
    pub fn get_core_syntax(&self, tv: TaggedValue) -> Option<crate::core_syntax::CoreForm> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::CoreSyntax(form) => Some(*form),
            _ => None,
        }
    }

    /// Allocate a native identifier with scope set: its spelling interned
    /// as a symbol, whose word the identifier holds (#790), and its set in
    /// the heap's scope-set table (#788), whose entry's id it holds.
    pub fn alloc_identifier(
        &mut self,
        name: Rc<str>,
        scopes: crate::scope::ScopeSet,
    ) -> TaggedValue {
        let symbol = self.intern_symbol(&name);
        self.alloc_identifier_for(symbol, scopes)
    }

    /// [`Heap::alloc_identifier`] for a spelling already interned: the
    /// identifier holds `symbol`, an interned symbol of this heap, with no
    /// lookup of its spelling (#790).
    pub fn alloc_identifier_for(
        &mut self,
        symbol: TaggedValue,
        scopes: crate::scope::ScopeSet,
    ) -> TaggedValue {
        let scopes = self.scope_sets.intern(scopes);
        self.alloc_identifier_with_set(symbol, scopes)
    }

    /// A distinct program occurrence with ordinary source-symbol semantics:
    /// the empty set, id 0, with no lookup, and its spelling interned
    /// (#790).
    pub fn alloc_source_identifier(&mut self, name: Rc<str>) -> TaggedValue {
        let symbol = self.intern_symbol(&name);
        self.alloc_source_identifier_for(symbol)
    }

    /// [`Heap::alloc_source_identifier`] for a spelling already interned:
    /// the reader's, which interns each spelling it reads once and makes an
    /// identifier for each occurrence (#790).
    pub fn alloc_source_identifier_for(&mut self, symbol: TaggedValue) -> TaggedValue {
        debug_assert!(
            self.is_interned_symbol(symbol),
            "an identifier's name is an interned symbol of its heap"
        );
        self.alloc_object(HeapObjectData::Identifier(IdentifierData {
            name: symbol,
            scopes: ScopeSetId::EMPTY,
            source: SourceId::NONE,
            written: true,
            relinked: false,
        }))
    }

    /// Whether `value` is a symbol the heap's intern table holds: the
    /// identifier allocators' assertion (#790).
    pub(crate) fn is_interned_symbol(&self, value: TaggedValue) -> bool {
        self.get_symbol_name(value).is_some_and(|name| {
            self.symbol_table
                .get(name)
                .is_some_and(|&symbol| symbol == value)
        })
    }

    /// A relinked spelling's symbol (#837, #790): a symbol object the intern
    /// table does not hold, for [`Heap::alloc_relinked_identifier`]. Nothing
    /// but the identifiers that carry it holds it, so the sweep frees it
    /// with them and `symbols` never counts it.
    pub(crate) fn alloc_relinked_name(&mut self, spelling: Rc<str>) -> TaggedValue {
        self.alloc_object(HeapObjectData::Symbol(spelling))
    }

    /// An identifier for a relinked spelling, whose symbol `name` is
    /// [`Heap::alloc_relinked_name`]'s: the one identifier whose name no
    /// table interns (#790).
    pub(crate) fn alloc_relinked_identifier(
        &mut self,
        name: TaggedValue,
        scopes: crate::scope::ScopeSet,
    ) -> TaggedValue {
        self.alloc_relinked_located(name, scopes, SourceId::NONE)
    }

    /// [`Heap::alloc_relinked_identifier`] located where the identifier
    /// `original` is: the relinker's copy of a reference it renames, which
    /// takes its original's source id, form span and all, with no write to
    /// the document tables (#791, #793).
    pub(crate) fn alloc_relinked_copy(
        &mut self,
        original: TaggedValue,
        name: TaggedValue,
        scopes: crate::scope::ScopeSet,
    ) -> TaggedValue {
        let source = self
            .identifier(original)
            .map_or(SourceId::NONE, |data| data.source);
        self.alloc_relinked_located(name, scopes, source)
    }

    fn alloc_relinked_located(
        &mut self,
        name: TaggedValue,
        scopes: crate::scope::ScopeSet,
        source: SourceId,
    ) -> TaggedValue {
        debug_assert!(
            self.get_symbol_name(name).is_some() && !self.is_interned_symbol(name),
            "a relinked identifier's name is a symbol the intern table does not hold"
        );
        let scopes = self.scope_sets.intern(scopes);
        self.alloc_object(HeapObjectData::Identifier(IdentifierData {
            name,
            scopes,
            source,
            written: false,
            relinked: true,
        }))
    }

    /// The scope set at `id` in the heap's table (#788), for the tests.
    #[cfg(test)]
    pub(crate) fn scope_set(&self, id: ScopeSetId) -> &crate::scope::ScopeSet {
        self.scope_sets.get(id)
    }

    /// Whether a scope set the heap still holds contains `scope` (#789,
    /// GC stage 4c.3): the report 5c reads to decide whether an introduced
    /// top-level definition's expansion scope is still carried, beside
    /// whether a live link table references its record (`PRD/GC_PRD.md`
    /// §11.6). Raw, Rust only, and computed when asked, by a scan of the
    /// scope-set table, so no collection pays for it.
    ///
    /// **What counts:** every set in the table. That is each identifier's
    /// that the last collection marked, a macro object's literals among
    /// them, and each live macro object's template scopes
    /// (`HeapObjectData::Macro.scopes`: its compiled templates'
    /// `definition_scopes`, symbols, inherited identifiers and foreign
    /// expansions, as one set), and every set interned since.
    ///
    /// **What does not:** an environment's binders (the tree-walker's
    /// scoped entries, the VM's introduced-global table), which hold a
    /// binder's scopes, not a reference's; the desugarer's and the
    /// expander's transient sets, which last a form; and tree-walker code,
    /// whose `CpsExpr` references hold owned sets they resolve at run time.
    /// So on the tree-walker a closure can still reach a definition by a
    /// scope this reports uncarried: the gap 5c decides (decision 19 on
    /// #782), pinned by `hygiene_matrix.rs`' `tree_walker_code_is_not_counted`.
    ///
    /// **Conservative between collections:** a set no live holder carries
    /// any more still counts until a collection frees it. Until stage 7
    /// every collection is whole-heap, so right after one the answer is
    /// exact for what it counts; from stage 7 a minor collection marks
    /// young sets only and keeps the old ones, so it is exact for old
    /// carriers only after a major, which is where 5c reads it.
    ///
    /// **Why a compiled template's own sets cannot hide an expansion
    /// scope.** A reference reaches a binder by its scopes only if it
    /// carries every scope of the binder (`scope_resolve::is_candidate`); an
    /// introduced top-level binder carries the scope of the expansion that
    /// introduced it (the expander's flip puts it on every identifier the
    /// template introduced, and only a splicing `let-syntax`'s own scope is
    /// stripped from a definition); and a template's own sets are binding
    /// scopes, which the desugarer mints (its `current_scopes`, which only a
    /// lambda's body, a `define` shorthand's body, a `let-syntax` and a
    /// `letrec-syntax` extend, each by a scope of its own), while
    /// `inherited_identifiers` and `foreign_expansions` copy what the
    /// object's literals carry. So an expansion scope that a live macro's
    /// expansion can put on a reference comes from one of its literals,
    /// whose set the table holds. The template's own sets are counted
    /// anyway (decision 19), so the report stays conservative whatever the
    /// compiler puts in them.
    pub fn scope_is_carried(&self, scope: crate::scope::ScopeId) -> bool {
        self.scope_sets.carries(scope)
    }

    /// An identifier for the interned symbol `name` whose set is the
    /// table's entry `scopes`, interned already (#788).
    pub(crate) fn alloc_identifier_with_set(
        &mut self,
        name: TaggedValue,
        scopes: ScopeSetId,
    ) -> TaggedValue {
        self.alloc_identifier_copy(name, scopes, false, SourceId::NONE)
    }

    /// A walk's copy of an identifier (#788): its name's word, `relinked`
    /// as the original's was (#790), the set `scopes`, interned already,
    /// and its original's location, `source`, with no write to the document
    /// tables (#791). The copy is no written name.
    pub(crate) fn alloc_identifier_copy(
        &mut self,
        name: TaggedValue,
        scopes: ScopeSetId,
        relinked: bool,
        source: SourceId,
    ) -> TaggedValue {
        self.alloc_identifier_copy_written(name, scopes, relinked, source, false)
    }

    /// [`Heap::alloc_identifier_copy`] with `written` as the original's: the
    /// stamped output flip's copy, which copies a written name too (#794).
    pub(crate) fn alloc_identifier_copy_written(
        &mut self,
        name: TaggedValue,
        scopes: ScopeSetId,
        relinked: bool,
        source: SourceId,
        written: bool,
    ) -> TaggedValue {
        debug_assert!(
            if relinked {
                self.get_symbol_name(name).is_some() && !self.is_interned_symbol(name)
            } else {
                self.is_interned_symbol(name)
            },
            "an identifier's name is an interned symbol of its heap, or a relinked one's symbol"
        );
        self.alloc_object(HeapObjectData::Identifier(IdentifierData {
            name,
            scopes,
            source,
            written,
            relinked,
        }))
    }

    pub fn is_source_identifier(&self, value: TaggedValue) -> bool {
        value.is_object()
            && matches!(
                self.get_object(value),
                HeapObjectData::Identifier(IdentifierData { written: true, .. })
            )
    }

    /// The identifier `value`'s payload, copied out, or `None` if `value`
    /// is no identifier (#791).
    #[inline]
    pub(crate) fn identifier(&self, value: TaggedValue) -> Option<IdentifierData> {
        if !value.is_object() {
            return None;
        }
        match self.get_object(value) {
            HeapObjectData::Identifier(data) => Some(*data),
            _ => None,
        }
    }

    /// Give the identifier `value` the location `source`: its payload's one
    /// write after it is made. Only for an identifier made in the context
    /// that calls this, beneath which nothing collects: the reader's, a
    /// template's instantiation, and an expansion's stamp of the copies the
    /// expansion made (`heap/documents.rs`, "Ids are set before a
    /// collection sees them").
    pub(crate) fn set_identifier_source(&mut self, value: TaggedValue, source: SourceId) {
        self.object_checks.check("object", value);
        match &mut self.objects[value.heap_index() as usize] {
            HeapObjectData::Identifier(data) => data.source = source,
            _ => unreachable!("set_identifier_source on a non-identifier"),
        }
    }

    /// A copy of the identifier `original` located at `location`: the same
    /// name, scopes and flags, `written` among them, and its original's
    /// form span. For an identifier some other context made, which an
    /// expansion's stamp may not write in place (`heap/documents.rs`): a
    /// name the reader wrote that the expansion carries into a quote, a
    /// vector or a nested macro definition, and a template's literal.
    /// `None` if `original` is no identifier.
    pub fn alloc_identifier_relocated(
        &mut self,
        original: TaggedValue,
        location: &crate::SourceLocation,
    ) -> Option<TaggedValue> {
        let data = self.identifier(original)?;
        let source = self.documents.relocated(data.source, location);
        Some(
            self.alloc_object(HeapObjectData::Identifier(IdentifierData {
                source,
                ..data
            })),
        )
    }

    /// A copy of the identifier `original` whose form span is `form`, or
    /// none (#792): for the head of a list a template builds, when the head
    /// is one some other context made — substituted from the use, or a
    /// literal the macro object holds — which may not be written in place
    /// (`heap/documents.rs`). The same name, scopes, flags, own span and
    /// chain. `None` if `original` is no identifier.
    pub fn alloc_identifier_formed(
        &mut self,
        original: TaggedValue,
        form: Option<&crate::SourceLocation>,
    ) -> Option<TaggedValue> {
        let data = self.identifier(original)?;
        let source = self.documents.formed(data.source, form);
        Some(
            self.alloc_object(HeapObjectData::Identifier(IdentifierData {
                source,
                ..data
            })),
        )
    }

    /// Give the identifier `value` the form span `form`, or none, in place
    /// (#792): for the head of a list a template builds, when the head is
    /// the identifier the template's symbol was just instantiated as, in
    /// the calling context. A no-op for a value that is no identifier.
    pub fn record_form(&mut self, value: TaggedValue, form: Option<&crate::SourceLocation>) {
        let Some(data) = self.identifier(value) else {
            return;
        };
        let source = self.documents.formed(data.source, form);
        if source != data.source {
            self.set_identifier_source(value, source);
        }
    }

    /// The span of the list the identifier `value` heads, as a location
    /// with the identifier's chain (#791): what the reader recorded when
    /// the list closed, or the use of the macro whose template built the
    /// list (#792). `None` for a value that is no identifier, for an
    /// identifier that heads no list, and for one that heads more than
    /// one, through a datum label. A list's location
    /// ([`Heap::source`]).
    pub fn form_span(&self, value: TaggedValue) -> Option<crate::SourceLocation> {
        self.documents.form_location(self.identifier(value)?.source)
    }

    /// Record that the identifier `value`, which the reader has just made
    /// and located, heads the list at `form` (#791). A no-op for a value
    /// that is no identifier, or has no location of its own.
    pub fn record_form_span(&mut self, value: TaggedValue, form: &crate::SourceLocation) {
        let Some(data) = self.identifier(value) else {
            return;
        };
        let source = self.documents.heading(data.source, form);
        if source != data.source {
            self.set_identifier_source(value, source);
        }
    }

    /// Locate the identifier `value`, which the reader has just made, at
    /// `own`, as the head of the list at `form` (#791): one entry of the
    /// document tables with both spans. A no-op for a value that is no
    /// identifier.
    pub fn record_head_source(
        &mut self,
        value: TaggedValue,
        own: &crate::SourceLocation,
        form: &crate::SourceLocation,
    ) {
        if self.identifier(value).is_none() {
            return;
        }
        let source = self.documents.intern_head(own, form);
        self.set_identifier_source(value, source);
    }

    /// The entries the heap's document tables hold (#791): for a test
    /// that a copy of an identifier writes none.
    #[doc(hidden)]
    pub fn source_entries(&self) -> usize {
        self.documents.len()
    }

    /// The slots the heap's document tables hold: `(gc-stats)`'s
    /// `documents` (#791).
    pub fn documents(&self) -> usize {
        self.documents.documents()
    }

    /// The external bytes the heap's document tables charge: `(gc-stats)`'s
    /// `document-bytes` (#791), part of `external-bytes`. What they charge
    /// follows the live identifiers' locations, which the forms a program
    /// reads between two readings change, so a reading that holds the
    /// namespaces' charge to the byte takes this out of it.
    pub fn document_bytes(&self) -> usize {
        self.documents.charged()
    }

    /// Allocate a native Continuation object (first-class continuation),
    /// its payload charged for its own allocation and its stacks
    /// (`account::cps_continuation_payload`), and the frame account for the
    /// continuation levels and frames no capture in this epoch charged,
    /// which this stamps (#991, `CpsContinuation::charge_levels`).
    pub fn alloc_continuation(
        &mut self,
        k: Rc<crate::continuation::CpsContinuation>,
    ) -> TaggedValue {
        let bytes = account::cps_continuation_payload(&k);
        let levels = k.charge_levels(self.account.frame_epoch);
        self.note_frames(levels.bytes);
        // The entry first, then the object naming it, whose word the entry
        // records as its owner.
        let id = (self.handles.payloads()).register(HostPayload::Continuation(k));
        let object = self.alloc_object(HeapObjectData::Continuation { id, bytes });
        self.handles.payloads().set_owner(id, object);
        object
    }

    /// Allocate a tree-walker closure of `shape` over `env` (#990): an entry
    /// in the host payload table, and the object naming it, whose word the
    /// entry records as its owner. The only way a closure enters the
    /// heap, so the one place a closure's frame is charged: at its first
    /// capture in the epoch, with every ancestor not yet charged
    /// (`Environment::charge_captured`, #991); a closure over a namespace
    /// charges none.
    pub fn alloc_closure(
        &mut self,
        shape: Rc<crate::cps_expr::LambdaShape>,
        env: Rc<crate::environment::Environment>,
    ) -> TaggedValue {
        let frames = env.charge_captured(self.account.frame_epoch);
        self.note_frames(frames);
        let id = (self.handles.payloads()).register(HostPayload::Closure { shape, env });
        let object = self.alloc_object(HeapObjectData::Closure { id });
        self.handles.payloads().set_owner(id, object);
        object
    }

    /// Allocate a native Parameter object whose value is `init`, with
    /// `converter` if it has one. Only core writes its value afterwards,
    /// through the funnel (#708).
    pub fn alloc_parameter(
        &mut self,
        init: TaggedValue,
        converter: Option<TaggedValue>,
    ) -> TaggedValue {
        self.alloc_object(HeapObjectData::Parameter {
            value: init,
            converter,
        })
    }

    /// The parameter objects `current-input-port`, `current-output-port` and
    /// `current-error-port` are, indexed by [`CurrentPort`] (#608): made on
    /// the first call, and the same three on every later one, as
    /// [`Heap::core_syntax`] makes each marker once.
    ///
    /// Each holds one port object, made here around the interpreter's
    /// standard port, the one its current-port slot starts with
    /// ([`Instance::current_port`]), so the slots and the parameters agree
    /// from the start; the store funnel keeps them so (`write_parameter`).
    /// The initial port is valid, so no converter runs on it. `converters`
    /// are the three parameters' converters, in [`CurrentPort`]'s order:
    /// registry primitives, which core does not know, so the caller,
    /// `(patina internal io)`'s builder, makes them, and a later call's go
    /// unused. All of it in one `&mut Heap` call, with the words
    /// rooted before it returns, so no collection meets them unrooted.
    ///
    /// [`CurrentPort`]: crate::CurrentPort
    /// [`Instance::current_port`]: crate::Instance::current_port
    pub fn standard_port_parameters(
        &mut self,
        converters: [Rc<crate::procedure::Procedure>; 3],
    ) -> [TaggedValue; 3] {
        if let Some(parameters) = self.handles.standard_ports() {
            return parameters;
        }
        let [input, output, error] = converters;
        let parameters = [
            (crate::CurrentPort::Input, input),
            (crate::CurrentPort::Output, output),
            (crate::CurrentPort::Error, error),
        ]
        .map(|(which, converter)| {
            let converter = self.alloc_procedure(converter);
            let port = self.alloc_port(self.instance.current_port(which));
            self.alloc_parameter(port, Some(converter))
        });
        self.handles.set_standard_ports(parameters);
        parameters
    }

    /// `parameterize`'s loop for bindings that are not all parameter
    /// objects, once its first use has compiled it (#817).
    pub fn parameterize_each(&self) -> Option<TaggedValue> {
        self.handles.parameterize_each()
    }

    /// Record `parameterize`'s loop, rooted for the heap's life (#817).
    pub fn set_parameterize_each(&self, procedure: TaggedValue) {
        self.handles.set_parameterize_each(procedure);
    }

    /// The heap's by-name record (#836): `(cell . BY_NAME)` over a free cell
    /// holding `UNBOUND`, made on the first call and the same word on every
    /// later one, rooted by the handle table for the heap's life. What a VM
    /// link table links for a name its namespace reaches by a visible scoped
    /// definition (`LinkTable::link_in`, `Environment::read_by_name`), so
    /// that each entry is a record and the linked read's two loads need no
    /// test of their own: every read through it finds `UNBOUND` and goes by
    /// name. No namespace's, so `binding-records` and `cells` count neither
    /// pair.
    ///
    /// What it serves now (#837's D5): a macro-expansion alias's name was
    /// the other thing a namespace reached by name, and went with #837's
    /// second PR, so what is left is a name-visible scoped definition in a
    /// namespace, which on a VM heap only the raw
    /// `Environment::define_scoped_definition` makes (the tree-walker's
    /// `Define` step makes one too, and links nothing). The record outlives
    /// that stack: refusing the shape in a VM namespace, or linking its
    /// scoped entry's record, is a decision about the raw shape, which
    /// #892 owns, not a consequence of deleting the alias.
    pub(crate) fn by_name_record(&mut self) -> TaggedValue {
        if let Some(record) = self.handles.by_name() {
            return record;
        }
        let record = crate::binding_record::Record::by_name(self).word();
        self.handles.set_by_name(record);
        record
    }

    /// Which of the heap's standard port parameters `value` is, if it is one
    /// ([`Heap::standard_port_parameters`]).
    #[inline]
    pub fn standard_port_parameter(&self, value: TaggedValue) -> Option<crate::CurrentPort> {
        self.handles.standard_port_parameter(value)
    }

    /// Allocate a promise in `state`, with a box of its own. Only core
    /// writes the box afterwards (#708). Allocation does not collect, so
    /// the box, held only in a local between the two, cannot be freed.
    pub fn alloc_promise(&mut self, state: PromiseState) -> TaggedValue {
        let (PromiseState::Delayed(value) | PromiseState::Forced(value)) = state;
        check_storable(value, "promise");
        let promise_box = self.alloc_object(HeapObjectData::PromiseBox(state));
        self.alloc_object(HeapObjectData::Promise(promise_box))
    }

    /// R7RS 7.3's `promise-update!`: forcing the `delay-force` promise
    /// `outer` yielded the promise `inner`. `outer` takes over `inner`'s
    /// current state, and `inner` is re-pointed at `outer`'s box, so forcing
    /// either later sees the one memoized value and a chain of them is
    /// forced in constant space. Both boxes are looked up *now*, by object:
    /// a force nested inside the thunk may already have re-pointed either
    /// promise, and a box captured before the thunk ran can be stale.
    ///
    /// Public for the machines' `force`, beside `Heap::store` (#708). Both
    /// its writes go through the funnel's promise writers in
    /// `heap/cx/funnel.rs`, counted at `Site::PromiseUpdate` (4g.3, #1021).
    pub fn promise_update(&mut self, outer: TaggedValue, inner: TaggedValue) {
        let (Some(outer_box), Some(inner_box)) = (self.promise_box(outer), self.promise_box(inner))
        else {
            return;
        };
        if outer_box != inner_box {
            let inner_state = self.promise_box_state(inner_box);
            cx::funnel::write_promise_box_state(self, outer, outer_box, inner_state);
            cx::funnel::write_promise_box_word(self, inner, outer_box);
        }
    }

    /// Allocate a native Values object (multiple return values)
    pub fn alloc_values(&mut self, values: Vec<TaggedValue>) -> TaggedValue {
        self.alloc_object(HeapObjectData::Values(values))
    }

    /// The single value that carries `values` — R7RS's multiple-value
    /// protocol as this implementation represents it: one value is itself,
    /// any other count (zero included) is a `#<values>` object.
    ///
    /// The rule has to be one function because it is applied in four places
    /// — the `values` primitive, the VM's `values` intercept, and each
    /// backend's continuation invocation — and when it was written out four
    /// times they did not agree: the primitive mapped zero values to
    /// `#<unspecified>`, so `(call-with-values (lambda () (values)) list)`
    /// answered `(#<unspecified>)` on the tree-walker where every other path
    /// and both references answer `()`.
    pub fn values_from(&mut self, values: Vec<TaggedValue>) -> TaggedValue {
        if values.len() == 1 {
            values[0]
        } else {
            self.alloc_values(values)
        }
    }

    /// Get native Values contents as a slice, if it is one
    pub fn get_values(&self, tv: TaggedValue) -> Option<&[TaggedValue]> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Values(vals) => Some(vals),
            _ => None,
        }
    }

    /// Allocate a parser label placeholder
    pub fn alloc_label_placeholder(&mut self, label: usize) -> TaggedValue {
        self.alloc_object(HeapObjectData::LabelPlaceholder(label))
    }

    /// The label a placeholder stands for, if `tv` is one: the parser's
    /// `#n#` before its `#n=` (#704).
    #[inline]
    pub fn label_placeholder(&self, tv: TaggedValue) -> Option<usize> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::LabelPlaceholder(label) => Some(*label),
            _ => None,
        }
    }

    /// Allocate a native EnvironmentSpecifier object.
    ///
    /// `env` may be any environment of this heap, but the VM's Scheme `eval`
    /// and `load` evaluate only in a namespace: through a specifier over a
    /// frame, each form they would compile in it answers an error naming its
    /// kind
    /// ([`Environment::frame_kind`](crate::environment::Environment::frame_kind)),
    /// which a program's `guard` can catch, where the tree-walker evaluates
    /// in the frame by name (#853). What `eval` refuses before the machine
    /// compiles, a definition through an immutable specifier, answers its
    /// own error, and a `load` of a file with no forms compiles nothing.
    /// Every specifier the workspace makes holds a namespace.
    ///
    /// The environment is a host payload (#992): an entry in the host
    /// payload table, whose owner is the specifier's word. A
    /// specifier over a frame charges the frame as a closure's capture does
    /// ([`Heap::alloc_closure`]): at its first capture in the epoch, with
    /// every ancestor not yet charged (`Environment::charge_captured`,
    /// #1003), so that marking counts it while the specifier lives; a
    /// specifier over a namespace charges none, its `NamespaceCharge`
    /// covering its tables.
    pub fn alloc_environment_specifier(
        &mut self,
        env: Rc<crate::environment::Environment>,
        mutable: bool,
    ) -> TaggedValue {
        let frames = env.charge_captured(self.account.frame_epoch);
        self.note_frames(frames);
        let id = (self.handles.payloads()).register(HostPayload::Environment(env));
        let object = self.alloc_object(HeapObjectData::EnvironmentSpecifier { id, mutable });
        self.handles.payloads().set_owner(id, object);
        object
    }

    /// The environment and mutability of `tv`, if it is an environment
    /// specifier: the environment's `Rc` cloned out of the host payload
    /// table under one short access (#992).
    pub fn get_environment_specifier(
        &self,
        tv: TaggedValue,
    ) -> Option<(Rc<crate::environment::Environment>, bool)> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::EnvironmentSpecifier { id, mutable } => {
                Some((self.handles.payloads().environment(*id), *mutable))
            }
            _ => None,
        }
    }

    /// Allocate a continuation prompt tag named `name`. Each call answers a
    /// new tag, `eq?` to no other. Its name is a symbol object the intern
    /// table does not hold, which only the tag's trace keeps: interned, every
    /// distinct name a program gave a tag would stay a root until 5c, after
    /// its tag was swept (the review of 4g's stack S).
    pub fn alloc_prompt_tag(&mut self, name: &str) -> TaggedValue {
        // Numbers a tag in its written form only: identity is the word. One
        // counter for the process, as the written form needs no more.
        static NEXT_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = self.alloc_object(HeapObjectData::Symbol(Rc::from(name)));
        self.alloc_object(HeapObjectData::PromptTag { id, name })
    }

    /// The heap's default prompt tag, made on first use and the same tag on
    /// every call after (#957).
    pub fn default_prompt_tag(&mut self) -> TaggedValue {
        if let Some(tag) = self.default_prompt_tag {
            return tag;
        }
        let tag = self.alloc_prompt_tag("default");
        self.default_prompt_tag = Some(tag);
        tag
    }

    /// A prompt tag's written form, `#<prompt-tag:NAME/NUMBER>`, if `tv` is
    /// a prompt tag.
    pub fn prompt_tag_text(&self, tv: TaggedValue) -> Option<String> {
        let (id, name) = self.prompt_tag_parts(tv)?;
        let name = self.get_symbol_name(name).unwrap_or("?");
        Some(format!("#<prompt-tag:{name}/{id}>"))
    }

    /// A prompt tag's number and name symbol, if `tv` is a prompt tag.
    pub fn prompt_tag_parts(&self, tv: TaggedValue) -> Option<(u64, TaggedValue)> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::PromptTag { id, name } => Some((*id, *name)),
            _ => None,
        }
    }

    // =========================================================================
    // Ephemeron Operations (SRFI 124)
    // =========================================================================

    /// Allocate an ephemeron holding `key` and `datum`.
    ///
    /// The collector traces the key weakly: the pair survives only while the
    /// key is reachable by some other path, and the datum is kept alive only
    /// for as long as the key is. When the key becomes unreachable the pair is
    /// *broken* — both fields are cleared, so the datum cannot keep anything
    /// alive through a dead key.
    pub fn alloc_ephemeron(&mut self, key: TaggedValue, datum: TaggedValue) -> TaggedValue {
        self.alloc_object(HeapObjectData::Ephemeron(Some((key, datum))))
    }

    /// What `tv` is, as an ephemeron, in one lookup.
    ///
    /// Outer `None`: not an ephemeron at all. Inner `None`: an ephemeron the
    /// collector has broken. `Some(Some((key, datum)))`: a whole one.
    ///
    /// Two levels rather than SRFI 124's `#f`/`#f` because a caller has to be
    /// able to tell a broken pair from one whose key legitimately *is* `#f`,
    /// and because answering `ephemeron-broken?` should not cost a second
    /// walk of the object.
    pub fn ephemeron_state(&self, tv: TaggedValue) -> Option<Option<(TaggedValue, TaggedValue)>> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Ephemeron(pair) => Some(*pair),
            _ => None,
        }
    }

    /// Whether `tv` is an ephemeron, broken or not.
    pub fn is_ephemeron(&self, tv: TaggedValue) -> bool {
        self.ephemeron_state(tv).is_some()
    }

    /// Break an ephemeron: clear both fields.
    ///
    /// Called by the collector for a pair whose key its mark phase found
    /// unreachable, once the fixpoint has finished and before the sweep
    /// frees the key (`run_mark_phase`, 4g.1, #1019).
    pub(crate) fn break_ephemeron(&mut self, tv: TaggedValue) {
        self.object_checks.check("object", tv);
        match &mut self.objects[tv.heap_index() as usize] {
            HeapObjectData::Ephemeron(pair) => {
                crate::census::store(
                    crate::census::Site::BreakEphemeron,
                    Some(tv),
                    TaggedValue::FALSE,
                );
                *pair = None;
            }
            // The collector only hands back a value it recorded while tracing
            // an ephemeron, so anything else is a bookkeeping error — and a
            // silent one would leave a pair unbroken with a key whose cells
            // are about to be swept.
            _ => debug_assert!(false, "break_ephemeron on a non-ephemeron"),
        }
    }

    // =========================================================================
    // MutableCell Operations (patina-vm Phase 2 — set! on captured variables)
    // =========================================================================

    /// Allocate a `MutableCell` containing `val`.
    pub fn alloc_mutable_cell(&mut self, val: TaggedValue) -> TaggedValue {
        check_storable(val, "cell");
        self.alloc_object(HeapObjectData::MutableCell(val))
    }

    /// Read the value inside a `MutableCell`.
    ///
    /// Returns `None` if `ptr` does not point to a `MutableCell`.
    pub fn read_mutable_cell(&self, ptr: TaggedValue) -> Option<TaggedValue> {
        if !ptr.is_object() {
            return None;
        }
        match self.get_object(ptr) {
            HeapObjectData::MutableCell(value) => Some(*value),
            _ => None,
        }
    }

    /// Write a new value into a `MutableCell`.
    ///
    /// Returns `false` if `ptr` does not point to a `MutableCell`.
    #[inline]
    pub(crate) fn write_mutable_cell(&mut self, ptr: TaggedValue, val: TaggedValue) -> bool {
        if !ptr.is_object() {
            return false;
        }
        self.object_checks.check("object", ptr);
        match &mut self.objects[ptr.heap_index() as usize] {
            HeapObjectData::MutableCell(value) => {
                check_storable(val, "cell");
                crate::census::store(crate::census::Site::MutableCell, Some(ptr), val);
                *value = val;
                true
            }
            _ => false,
        }
    }

    /// Returns `true` if `ptr` is a `MutableCell`.
    #[inline]
    pub fn is_mutable_cell(&self, ptr: TaggedValue) -> bool {
        ptr.is_object() && matches!(self.get_object(ptr), HeapObjectData::MutableCell(_))
    }

    // =========================================================================
    // VM Closure Operations (patina-vm Phase 2)
    // =========================================================================

    /// Allocate a VM closure on the heap, of the code whose descriptor is
    /// `code` (#942).
    pub fn alloc_vm_closure(
        &mut self,
        code: TaggedValue,
        free_vars: Vec<TaggedValue>,
    ) -> TaggedValue {
        if GC_CHECK {
            free_vars
                .iter()
                .for_each(|&v| check_storable(v, "closure's free variable"));
        }
        self.alloc_object(HeapObjectData::VmClosure { code, free_vars })
    }

    /// Retrieve the `(code, free_vars)` pair from a VM closure pointer: its
    /// code's descriptor.
    ///
    /// Returns `None` if `val` is not a `VmClosure` object.
    pub fn get_vm_closure(&self, val: TaggedValue) -> Option<(TaggedValue, Vec<TaggedValue>)> {
        if !val.is_object() {
            return None;
        }
        match self.get_object(val) {
            HeapObjectData::VmClosure {
                code, free_vars, ..
            } => Some((*code, free_vars.clone())),
            _ => None,
        }
    }

    /// Get only the code descriptor of a VM closure, without cloning its
    /// captured free variables: the call path's accessor.
    #[inline(always)]
    pub fn get_vm_closure_code(&self, val: TaggedValue) -> Option<TaggedValue> {
        if !val.is_object() {
            return None;
        }
        match self.get_object(val) {
            HeapObjectData::VmClosure { code, .. } => Some(*code),
            _ => None,
        }
    }

    /// The unit of a released descriptor (#943): what
    /// [`Heap::release_vm_code`] leaves in it, and no unit the VM gives.
    pub const RELEASED_VM_CODE_UNIT: u64 = u64::MAX;

    /// Allocate a VM code descriptor (#942): `body` goes into an entry of
    /// the heap's code store, which the descriptor owns, `constants` and
    /// `links`, its unit's link table, into the descriptor, which traces
    /// them (#943), and `unit`, the number the VM gives the code, is what the
    /// sweep that frees the descriptor reports with its body.
    ///
    /// The body is the VM's, and the entry its one owner. It leaves the entry
    /// once, by whichever comes first: the VM's release of the code's unit
    /// ([`Heap::release_vm_code`]), which answers it, or the sweep that
    /// finds the descriptor dead, which moves it to the store's pending list
    /// for the VM's drain after the collection ([`Heap::take_dead_vm_code`]):
    /// never dropped in the sweep.
    ///
    /// A descriptor's object slot comes from the descriptors' own free list
    /// ([`Heap::alloc_code_object`]).
    pub fn alloc_vm_code(
        &mut self,
        body: Box<dyn std::any::Any>,
        constants: Box<[TaggedValue]>,
        unit: u64,
        links: Rc<crate::link_table::LinkTable>,
    ) -> TaggedValue {
        if GC_CHECK {
            constants
                .iter()
                .for_each(|&v| check_storable(v, "code's constant"));
        }
        debug_assert_ne!(unit, Self::RELEASED_VM_CODE_UNIT);
        let store = Rc::clone(self.handles.code());
        // The address from the pointer the entry keeps, never from the box
        // before it moves (`code_store`'s module docs).
        let (index, body_address) = store.insert(body, unit);
        // No collection between the entry and its owner: this holds the
        // heap mutably, and the sweep's pass runs only under a collection.
        let desc = self.alloc_code_object(HeapObjectData::VmCode {
            entry: CodeEntry {
                index,
                body: body_address,
            },
            constants,
            unit,
            links: Some(links),
        });
        store.set_owner(index, desc);
        desc
    }

    /// Whether `tv` is a VM code descriptor (#942), whether or not it still
    /// owns its body.
    #[inline]
    pub fn is_vm_code(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::VmCode { .. })
    }

    /// [`Heap::vm_code_parts`] for a word known to be a live descriptor
    /// whose body is held: no tag, bounds, variant or entry check in a
    /// release build, for the dispatch loop's switch of code and a call
    /// through a closure (#942's tuning rules, `PRD/GC_PRD.md` §9.7).
    ///
    /// # Safety
    /// `desc` is a live `VmCode` descriptor of this heap, which owns its
    /// entry: a frame's code word, or a closure's, which keeps the
    /// descriptor marked, and whose unit escaped if the frame or the
    /// closure outlives its form, so the VM has not released it (#943). A
    /// debug build checks it.
    #[inline(always)]
    pub unsafe fn vm_code_parts_unchecked(&self, desc: TaggedValue) -> VmCodeParts {
        // A check build, release `gc-check` included, names a stale or
        // released descriptor here; the plain release build tests nothing.
        if GC_CHECK {
            assert!(
                self.vm_code_parts(desc).is_some(),
                "{desc:?} is not a live descriptor that owns its entry"
            );
        }
        // SAFETY: the caller's contract: an object reference, in bounds,
        // to a `VmCode`.
        match unsafe { self.objects.get_unchecked(desc.heap_index() as usize) } {
            HeapObjectData::VmCode {
                entry,
                constants,
                unit,
                links,
            } => VmCodeParts {
                body: entry.body(),
                constants: constants.as_ptr(),
                len: constants.len(),
                unit: *unit,
                // SAFETY: a descriptor that owns its entry holds its
                // table: the two leave it together, by a release or the
                // sweep (`release_vm_code`, `HeapObjectData::VmCode`). The
                // caller's contract says it owns it. The plain release
                // build tests nothing on the switch of code (#946); a check
                // build names a released descriptor here, where its
                // poisoned entry would fault later with no name.
                links: match links {
                    Some(links) => Rc::as_ptr(links),
                    None if GC_CHECK => {
                        panic!("{desc:?} holds no link table: released, or its table taken")
                    }
                    // SAFETY: as above: the caller's contract says the
                    // descriptor owns its entry, so it holds its table.
                    None => unsafe { std::hint::unreachable_unchecked() },
                },
            },
            // SAFETY: the caller's contract, checked above in a check build.
            _ => unsafe { std::hint::unreachable_unchecked() },
        }
    }

    /// The unit a code descriptor was made with, the number the VM gives its
    /// code, or [`Heap::RELEASED_VM_CODE_UNIT`] for one that was released;
    /// `None` for anything but a descriptor. For a formatter, which prints
    /// the number and reads nothing else of the descriptor (#1053).
    pub fn vm_code_unit(&self, desc: TaggedValue) -> Option<u64> {
        if !desc.is_object() {
            return None;
        }
        match self.get_object(desc) {
            HeapObjectData::VmCode { unit, .. } => Some(*unit),
            _ => None,
        }
    }

    /// A VM code descriptor's parts, for the dispatch loop's cache (#942):
    /// its body's address, its constants' buffer and their number, and its
    /// unit. `None` if `desc` is not a descriptor, or is one whose body has
    /// been released. The body and the buffer are outside the object arena:
    /// they hold while the descriptor lives and owns its entry, wherever
    /// the arena moves.
    #[inline(always)]
    pub fn vm_code_parts(&self, desc: TaggedValue) -> Option<VmCodeParts> {
        if !desc.is_object() {
            return None;
        }
        match self.get_object(desc) {
            HeapObjectData::VmCode {
                entry,
                constants,
                unit,
                links,
            } if entry.is_owned() => Some(VmCodeParts {
                body: entry.body(),
                constants: constants.as_ptr(),
                len: constants.len(),
                unit: *unit,
                links: links_pointer(links),
            }),
            _ => None,
        }
    }

    /// The link table of the unit whose descriptor `desc` is (#943), or
    /// `None` if `desc` is not a descriptor, or is one whose body has been
    /// released. For the VM's cold paths, which read a table by the code
    /// word they hold; the dispatch loop reads the running code's through
    /// [`VmCodeParts::links`] (#946). It answers a count of the table, not
    /// a borrow of the descriptor (5a.0.5, #1053).
    pub fn vm_code_links(&self, desc: TaggedValue) -> Option<Rc<crate::link_table::LinkTable>> {
        if !desc.is_object() {
            return None;
        }
        match self.get_object(desc) {
            HeapObjectData::VmCode { entry, links, .. } if entry.is_owned() => links.clone(),
            _ => None,
        }
    }

    /// Whether the descriptor `desc` and the code store agree: its entry
    /// is owned by `desc` and holds a `T` at its address. For a check
    /// build's test of the address the VM caches, and of the type it casts
    /// that address to: `alloc_vm_code` takes any body.
    pub fn vm_code_is_stored<T: std::any::Any>(&self, desc: TaggedValue) -> bool {
        if !desc.is_object() {
            return false;
        }
        match self.get_object(desc) {
            HeapObjectData::VmCode { entry, .. } if entry.is_owned() => self
                .handles
                .code()
                .holds::<T>(entry.index(), desc, entry.body()),
            _ => false,
        }
    }

    /// Release the body of the descriptor `desc` before the descriptor
    /// dies (#942): the VM's eager release of a unit whose form has
    /// finished and that never escaped (#338, #943, `PRD/GC_PRD.md` §9.7).
    /// Answers the body, taken out of the code store, and the descriptor's
    /// link table, for the caller to drop once its heap borrow has ended,
    /// and leaves `desc` poisoned: no entry, no table, and
    /// [`Heap::RELEASED_VM_CODE_UNIT`] for its unit, so that every reader
    /// refuses it. In a check build its body address is
    /// [`CodeEntry::POISON`], and marking it panics: a unit that never
    /// escaped has nothing left that references it (`GcVisitor`'s
    /// `VmCode` arm). Its constants stay until a sweep frees it.
    ///
    /// `None`, and nothing changed, unless `desc` is a descriptor that owns
    /// its entry and whose body is at `body`: a descriptor a sweep has found
    /// dead owns no entry any more, so whichever of the two comes first
    /// takes the body, and the other finds nothing to take. The body at
    /// `body` is alive while its entry holds it, so no other body is at
    /// that address.
    pub fn release_vm_code(&mut self, desc: TaggedValue, body: *const ()) -> Option<ReleasedCode> {
        if !desc.is_object() {
            return None;
        }
        self.object_checks.check_if_present("object", desc);
        let index = desc.heap_index() as usize;
        let Some(HeapObjectData::VmCode {
            entry, unit, links, ..
        }) = self.objects.get_mut(index)
        else {
            return None;
        };
        if !entry.is_owned() || !std::ptr::addr_eq(entry.body(), body) {
            return None;
        }
        let body = self.handles.code().release(entry.index(), desc, body)?;
        *entry = if GC_CHECK {
            CodeEntry::POISON
        } else {
            CodeEntry::RELEASED
        };
        *unit = Self::RELEASED_VM_CODE_UNIT;
        Some(ReleasedCode {
            body,
            links: links.take(),
        })
    }

    /// Whether `desc` is a descriptor the VM released before it died
    /// ([`Heap::release_vm_code`]): poisoned, owning no entry.
    pub fn is_released_vm_code(&self, desc: TaggedValue) -> bool {
        desc.is_object()
            && matches!(
                self.get_object(desc),
                HeapObjectData::VmCode { unit, .. } if *unit == Self::RELEASED_VM_CODE_UNIT
            )
    }

    /// The code-release hook's buffer (#943, decision D10 on #782): the
    /// units and bodies of the VM code descriptors the collections since
    /// the last call found dead, and their link tables, taken out of the
    /// code store for the caller to let go of and drop with no heap borrow
    /// open: the VM after each collection, before the collection's record
    /// is finished, and `heap::teardown`.
    pub fn take_dead_vm_code(&self) -> DeadCode {
        self.handles.code().drain_dead()
    }

    /// How many entries the code store holds, and how many bodies wait for
    /// a drain (#942).
    pub fn vm_code_store_counts(&self) -> (usize, usize) {
        self.handles.code().counts()
    }

    /// The object-arena slot of `closure`, a VM frame's closure, for the
    /// accessors below: `None` unless it is an object reference, since a
    /// frame without a closure holds an immediate. A slot past the arena is
    /// left to them, which answer it as they answer a value that is not a
    /// `VmClosure`, so it is checked only if present.
    #[inline(always)]
    fn vm_closure_slot(&self, closure: TaggedValue) -> Option<usize> {
        if !closure.is_object() {
            return None;
        }
        self.object_checks.check_if_present("object", closure);
        Some(closure.heap_index() as usize)
    }

    /// Read one free-variable slot from a VM closure.
    ///
    /// Returns `None` if `closure` is not a `VmClosure` or the slot is out
    /// of range.
    /// Inlined always: the VM's dispatch reads a free variable through it
    /// on every closure reference, and LLVM stopped inlining it there once
    /// the heap held its collector, which cost earley about 3% of its
    /// instructions (5a.12c's budget, #1053).
    #[inline(always)]
    pub fn get_vm_closure_free_var(
        &self,
        closure: TaggedValue,
        slot: usize,
    ) -> Option<TaggedValue> {
        match self.objects.get(self.vm_closure_slot(closure)?)? {
            HeapObjectData::VmClosure { free_vars, .. } => free_vars.get(slot).copied(),
            _ => None,
        }
    }

    /// Write one free-variable slot in a VM closure (for `set!` on captured vars).
    ///
    /// Returns `false` if `closure` is not a `VmClosure` or the slot is out
    /// of range.
    #[inline]
    pub(crate) fn set_vm_closure_free_var(
        &mut self,
        closure: TaggedValue,
        slot: usize,
        val: TaggedValue,
    ) -> bool {
        let Some(index) = self.vm_closure_slot(closure) else {
            return false;
        };
        match self.objects.get_mut(index) {
            Some(HeapObjectData::VmClosure { free_vars, .. }) if slot < free_vars.len() => {
                check_storable(val, "closure's free variable");
                crate::census::store(crate::census::Site::ClosureFreeVar, Some(closure), val);
                store_word(&mut free_vars[slot], val);
                true
            }
            _ => false,
        }
    }

    /// Allocate a full VM continuation whose payload is `words` (#945),
    /// charged its slot and 8 bytes a word: the VM's head and its copy of
    /// the stack, which the VM writes before this and nothing writes after.
    /// The words are not checked as a store's are: a copy's retired
    /// registers hold `DEAD_SLOT` in a check build (the variant's comment).
    ///
    /// The vector is boxed at its length, so a caller that made it at its
    /// exact capacity hands it over with no copy.
    pub fn alloc_vm_continuation(&mut self, words: Vec<TaggedValue>) -> TaggedValue {
        self.alloc_object(HeapObjectData::VmContinuation {
            words: words.into_boxed_slice(),
        })
    }

    /// Allocate a delimited VM continuation whose payload is `words`, as
    /// [`Heap::alloc_vm_continuation`] does a full one.
    pub fn alloc_vm_delimited_continuation(&mut self, words: Vec<TaggedValue>) -> TaggedValue {
        self.alloc_object(HeapObjectData::VmDelimitedContinuation {
            words: words.into_boxed_slice(),
        })
    }

    /// The payload of the full VM continuation `tv`, if it is one.
    #[inline]
    pub fn vm_continuation_words(&self, tv: TaggedValue) -> Option<&[TaggedValue]> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::VmContinuation { words } => Some(words),
            _ => None,
        }
    }

    /// The payload of the delimited VM continuation `tv`, if it is one.
    #[inline]
    pub fn vm_delimited_continuation_words(&self, tv: TaggedValue) -> Option<&[TaggedValue]> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::VmDelimitedContinuation { words } => Some(words),
            _ => None,
        }
    }

    /// Returns true if `tv` is a VM continuation (full or delimited).
    pub fn is_vm_continuation(&self, tv: TaggedValue) -> bool {
        if !tv.is_object() {
            return false;
        }
        matches!(
            self.get_object(tv),
            HeapObjectData::VmContinuation { .. } | HeapObjectData::VmDelimitedContinuation { .. }
        )
    }

    /// Allocate a generic object, charging its slot and its payload.
    /// Inlined so that each `alloc_*` above, which names its variant, folds
    /// the payload's match to that variant's arm.
    #[inline]
    fn alloc_object(&mut self, data: HeapObjectData) -> TaggedValue {
        debug_assert!(
            !matches!(data, HeapObjectData::VmCode { .. }),
            "a code descriptor takes the descriptors' own free list"
        );
        self.alloc_object_from(data, false)
    }

    /// Allocate a VM code descriptor's object (#942): from the slots freed
    /// descriptors left, which no other object takes, and which a
    /// descriptor takes before any other free slot. Every form the VM runs
    /// loads a descriptor, so a descriptor taking the last slot freed, as
    /// any object does, put each form's code in the slot of whatever the
    /// collection before it freed last, and a value a host held past its
    /// collection read as the form's descriptor where a check build would
    /// have reported the freed slot (`stale_references.rs`). The
    /// descriptors' slots are the non-moving space's at stage 5c
    /// (`PRD/GC_PRD.md` §9.7).
    fn alloc_code_object(&mut self, data: HeapObjectData) -> TaggedValue {
        self.alloc_object_from(data, true)
    }

    /// The external bytes the host payload table's slab charges (#987):
    /// `(gc-stats)`'s `host-payload-bytes` (#990), part of `external-bytes`.
    /// On the tree-walker it follows the closures made in the last interval,
    /// every `let` among them, so a reading that holds the namespaces'
    /// charge to the byte takes this out of it, as it takes
    /// [`Heap::document_bytes`]; so does a test of a capture's own charge.
    /// The slab's capacity alone: a macro entry's body, which the table
    /// also charges as external bytes (#1026), is not in it, so such a
    /// reading also counts the bodies of the macros made or freed between
    /// its readings.
    pub fn host_payload_bytes(&self) -> usize {
        self.handles.payloads().capacity_bytes()
    }

    /// `(gc-stats)`'s `metadata-bytes` (`PRD/GC_PRD.md` §17.1): the
    /// metadata bytes and block table entries of the blocks the spaces have
    /// claimed, 2,064 B a block, reported apart from the footprint, which
    /// leaves them out. 0 until the heap allocates in its reservation: no
    /// block is claimed before #1054, which builds `patina_gc`'s `Spaces`
    /// over it and answers their `metadata_bytes()` here.
    pub fn metadata_bytes(&self) -> usize {
        0
    }

    /// The host payloads held, queued ones included, and the queued ones.
    #[cfg(test)]
    pub(crate) fn host_payload_counts(&self) -> (usize, usize) {
        self.handles.payloads().counts()
    }

    /// [`Self::alloc_object`]: a slot from the object free list, or from
    /// the descriptors' one if `code`, or a new slot.
    #[inline(always)]
    fn alloc_object_from(&mut self, data: HeapObjectData, code: bool) -> TaggedValue {
        let payload = data.payload_bytes();
        self.note_alloc(OBJECT_SLOT_BYTES + payload);
        #[cfg(feature = "gc-census")]
        let census = self.census.on.then(|| census::object_info(&data));
        let free = if code {
            self.free_code_objects.pop()
        } else {
            self.free_objects.pop()
        };
        let object = if let Some(free) = free {
            self.objects[free as usize] = data;
            // SAFETY: `free` is the object arena's slot just written with
            // the new object, in this heap.
            self.object_checks
                .reuse(unsafe { TaggedValue::object(free) })
        } else {
            let index = self.objects.len() as HeapIndex;
            self.objects.push(data);
            self.object_checks.push();
            // SAFETY: `index` is the object arena's slot just pushed with
            // the new object, in this heap.
            unsafe { TaggedValue::object(index) }
        };
        #[cfg(feature = "gc-census")]
        self.census_alloc_object(object, census, payload);
        object
    }

    /// Get object data reference, for the heap module alone (#1053): a
    /// kind laid out in a block has no `HeapObjectData` to lend, so nothing
    /// outside this module matches on one. Code outside asks the kind
    /// ([`Heap::get_object_type`]) and reads through the accessors: a
    /// payload that changes is answered by value (#708, #930), and a bignum,
    /// a rational and a descriptor's link table as a copy or a count. A
    /// slice or a string that does not change is still lent by its own
    /// accessor (a values object's elements, a symbol's name, a
    /// bytevector's bytes) until its kind moves to a block (stage 5d).
    #[inline(always)]
    pub(in crate::heap) fn get_object(&self, ptr: TaggedValue) -> &HeapObjectData {
        debug_assert!(ptr.is_object());
        self.object_checks.check("object", ptr);
        &self.objects[ptr.heap_index() as usize]
    }

    /// Get object type
    #[inline]
    pub fn get_object_type(&self, ptr: TaggedValue) -> HeapObjectType {
        self.get_object(ptr).object_type()
    }

    /// Get identifier data (name and scopes) from a native Identifier object:
    /// its set lent from the heap's scope-set table (#788).
    #[inline]
    pub fn get_identifier_data(
        &self,
        tv: TaggedValue,
    ) -> Option<(&Rc<str>, &crate::scope::ScopeSet)> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Identifier(IdentifierData { name, scopes, .. }) => {
                Some((self.symbol_spelling(*name), self.scope_sets.get(*scopes)))
            }
            _ => None,
        }
    }

    /// The spelling of `symbol`, an identifier's name (#790). It lends the
    /// symbol's payload, so it is the heap module's own (5a.0.5, #1053).
    #[inline]
    pub(in crate::heap) fn symbol_spelling(&self, symbol: TaggedValue) -> &Rc<str> {
        match self.get_object(symbol) {
            HeapObjectData::Symbol(spelling) => spelling,
            _ => unreachable!("an identifier's name is a symbol"),
        }
    }

    /// The symbol the identifier `tv` stands for in quoted data (#790): its
    /// name's, with no lookup, or `None` if `tv` is no identifier. A relinked
    /// identifier's spelling is interned here, as quote stripping always
    /// interned every spelling, so that the datum is the symbol any reader
    /// of that spelling gets.
    pub fn identifier_datum(&mut self, tv: TaggedValue) -> Option<TaggedValue> {
        if !tv.is_object() {
            return None;
        }
        let IdentifierData { name, relinked, .. } = self.identifier(tv)?;
        if !relinked {
            return Some(name);
        }
        let spelling = Rc::clone(self.symbol_spelling(name));
        Some(self.intern_symbol(&spelling))
    }

    /// Get identifier data (name and scopes) from a native Identifier object (owned version)
    ///
    /// Returns owned `(Rc<str>, ScopeSet)` for cases where the caller needs
    /// owned data (e.g., when the heap borrow must be released): the set
    /// cloned from the heap's scope-set table (#788).
    pub fn get_identifier_data_any(
        &self,
        tv: TaggedValue,
    ) -> Option<(Rc<str>, crate::scope::ScopeSet)> {
        let (name, scopes) = self.get_identifier_data(tv)?;
        Some((name.clone(), scopes.clone()))
    }

    // =========================================================================
    // Type Predicates for Object Types
    // =========================================================================
    //
    // These methods check if a TaggedValue is a specific object type.
    // They provide TaggedValue parity with Value's type checking.

    /// Check if value is a symbol
    #[inline]
    pub fn is_symbol(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Symbol(_))
    }

    /// Check if value is a BigInt
    #[inline]
    pub fn is_bigint(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::BigInt(_))
    }

    /// Check if value is a Rational
    #[inline]
    pub fn is_rational(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Rational(_))
    }

    /// Check if value is a Real (boxed f64)
    #[inline]
    pub fn is_real(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Real(_))
    }

    /// Check if value is a Complex number
    #[inline]
    pub fn is_complex(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Complex { .. })
    }

    /// Check if value is a bytevector
    #[inline]
    pub fn is_bytevector(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Bytevector(_))
    }

    /// Check if value is an exception
    #[inline]
    pub fn is_exception(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Exception { .. })
    }

    /// Check if value is a promise
    #[inline]
    pub fn is_promise(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Promise(_))
    }

    /// Is this value callable? Covers the closure tag, the native `Procedure`
    /// variant, VM closures, VM continuation refs, and parameter objects —
    /// R7RS §4.2.6 makes `make-parameter` return a procedure. Being callable is
    /// what this asks, not which variant holds it; parameters still *dispatch*
    /// through `get_parameter`, since reading and setting one is its own
    /// calling convention.
    ///
    /// Not the whole of "callable": tree-walker continuations
    /// (`HeapObjectData::Continuation`) are callable too but live in
    /// [`Self::is_continuation`]. Callers who mean *any* callable want
    /// [`Self::is_callable`]; this one is the narrower question, and two
    /// callers still deliberately ask it (the `with-exception-handler` thunk
    /// on the VM, and `make-parameter`'s converter — the tree-walker cannot
    /// invoke a continuation from that callback yet) — folding
    /// `Continuation` in here would widen them, a behaviour change wanting
    /// its own tests. The handler argument of `with-exception-handler` moved
    /// to `is_callable` on 2026-08-25.
    #[inline]
    pub fn is_procedure(&self, tv: TaggedValue) -> bool {
        tv.is_closure()
            || (tv.is_object()
                && matches!(
                    self.get_object(tv),
                    HeapObjectData::Procedure(_)
                        | HeapObjectData::Closure { .. }
                        | HeapObjectData::VmClosure { .. }
                        | HeapObjectData::VmContinuation { .. }
                        | HeapObjectData::VmDelimitedContinuation { .. }
                        | HeapObjectData::Parameter { .. }
                ))
    }

    /// Check if value is a macro
    #[inline]
    pub fn is_macro(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Macro { .. })
    }

    /// Check if value is a port
    #[inline]
    pub fn is_port(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Port(_))
    }

    /// Check if value is a record
    #[inline]
    pub fn is_record(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Record { .. })
    }

    /// Check if value is a record type
    #[inline]
    pub fn is_record_type(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::RecordType { .. })
    }

    /// Check if value is an environment specifier
    #[inline]
    pub fn is_environment(&self, tv: TaggedValue) -> bool {
        tv.is_object()
            && matches!(
                self.get_object(tv),
                HeapObjectData::EnvironmentSpecifier { .. }
            )
    }

    /// Check if value is an identifier
    #[inline]
    pub fn is_identifier(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Identifier(_))
    }

    /// Get the name from a symbol or identifier
    ///
    /// Returns Some(name) if the value is a Symbol or Identifier, None otherwise.
    /// This is useful for quasiquote and other contexts where both symbol and
    /// identifier names need to be checked.
    #[inline]
    pub fn get_symbol_or_identifier_name(&self, tv: TaggedValue) -> Option<&str> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Symbol(s) => Some(s.as_ref()),
            HeapObjectData::Identifier(IdentifierData { name, .. }) => {
                Some(self.symbol_spelling(*name))
            }
            _ => None,
        }
    }

    /// Check if a value is a symbol or identifier with the given name
    #[inline]
    pub fn is_named(&self, tv: TaggedValue, name: &str) -> bool {
        self.get_symbol_or_identifier_name(tv)
            .is_some_and(|n| n == name)
    }

    /// Can this value be applied at all — [`Self::is_procedure`] plus
    /// tree-walker continuations?
    ///
    /// This is the question `procedure?` answers and the one every "must be a
    /// procedure" check means. It exists as its own method rather than by
    /// widening `is_procedure` because several callers deliberately ask the
    /// narrower question, and widening them would be a behaviour change; a
    /// separate predicate widens nothing.
    #[inline]
    pub fn is_callable(&self, tv: TaggedValue) -> bool {
        self.is_procedure(tv) || self.is_continuation(tv)
    }

    /// Check if value is a continuation — either backend's, full or
    /// composable. This is what `continuation?` answers. It used to match the
    /// tree-walker's `Continuation` alone, so the VM answered `#f` for every
    /// continuation it had ever captured (found by review of #175).
    ///
    /// The tree-walker's typed dispatch (`get_continuation`) is unaffected:
    /// it asks for the payload, not the predicate.
    #[inline]
    pub fn is_continuation(&self, tv: TaggedValue) -> bool {
        tv.is_object()
            && matches!(
                self.get_object(tv),
                HeapObjectData::Continuation { .. }
                    | HeapObjectData::VmContinuation { .. }
                    | HeapObjectData::VmDelimitedContinuation { .. }
            )
    }

    /// Check if value is a continuation prompt tag
    #[inline]
    pub fn is_prompt_tag(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::PromptTag { .. })
    }

    /// Check if value is a parameter
    #[inline]
    pub fn is_parameter(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Parameter { .. })
    }

    /// The primitive `tv` is, if it is one. A tree-walker closure is no
    /// `Procedure` since #990: [`Self::closure_parts`] reads one.
    #[inline]
    pub fn get_procedure(
        &self,
        tv: TaggedValue,
    ) -> Option<std::rc::Rc<crate::procedure::Procedure>> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Procedure(p) => Some(p.clone()),
            _ => None,
        }
    }

    /// The port `tv` is, if it is one: its `PortTable` entry's `Rc`, cloned
    /// within one access of the table, so the caller's I/O runs after the
    /// access has ended (#785).
    #[inline(always)]
    pub fn get_port(&self, tv: TaggedValue) -> Option<Rc<crate::port::Port>> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Port(id) => Some(self.handles.ports().get(*id, tv)),
            _ => None,
        }
    }

    /// The heap's port objects' entries in its `PortTable`, string ports
    /// and the standard ports' included: `(gc-stats)`'s `ports` (#785).
    pub fn port_entries(&self) -> usize {
        self.handles.ports().len()
    }

    /// The compiled body of the macro `tv`, cloned out of its host payload
    /// (#1026), or `None` if `tv` is no macro.
    #[inline]
    pub fn get_macro(&self, tv: TaggedValue) -> Option<Rc<crate::compiled_macro::CompiledMacro>> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Macro { id, .. } => Some(self.macro_body(*id)),
            _ => None,
        }
    }

    /// The compiled body of the macro whose payload `id` names (#1026).
    pub(crate) fn macro_body(&self, id: HostId) -> Rc<crate::compiled_macro::CompiledMacro> {
        Rc::clone(&self.handles.payloads().macro_payload(id).body)
    }

    /// The literal `id` of the macro object `mac`: `None` if `mac` is no
    /// macro or has no such literal (#718).
    #[inline]
    pub fn macro_literal(
        &self,
        mac: TaggedValue,
        id: crate::compiled_macro::LiteralId,
    ) -> Option<TaggedValue> {
        if !mac.is_object() {
            return None;
        }
        match self.get_object(mac) {
            HeapObjectData::Macro { literals, .. } => literals.get(id.index()).copied(),
            _ => None,
        }
    }

    /// The relinked identifiers the macro object `mac` carries (#837),
    /// cloned out of its payload (#1026): empty, without allocating or
    /// reading the table, if `mac` is no macro or carries none.
    #[inline]
    pub(crate) fn macro_relinks(
        &self,
        mac: TaggedValue,
    ) -> Vec<crate::binding_record::CarriedRelink> {
        if !mac.is_object() {
            return Vec::new();
        }
        match self.get_object(mac) {
            HeapObjectData::Macro { carried: 0, .. } => Vec::new(),
            HeapObjectData::Macro { id, .. } => {
                self.handles.payloads().macro_payload(*id).relinks.to_vec()
            }
            _ => Vec::new(),
        }
    }

    /// The record type `tv`'s name and its fields' names, each a symbol's
    /// word, or `None` if `tv` is no record type (4g.5, #1023).
    #[inline]
    pub fn record_type_parts(&self, tv: TaggedValue) -> Option<(TaggedValue, &[TaggedValue])> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::RecordType { name, fields } => Some((*name, fields)),
            _ => None,
        }
    }

    /// The spelling of the record type `tv`'s name, or `None` if `tv` is no
    /// record type.
    pub fn record_type_name(&self, tv: TaggedValue) -> Option<&str> {
        let (name, _) = self.record_type_parts(tv)?;
        self.get_symbol_name(name)
    }

    /// The record `tv`'s type word and its fields, if it is a record.
    /// Crate-private, as the funnel's: a record's field is written through
    /// [`RecordField`](crate::RecordField) (#708).
    #[inline]
    #[allow(clippy::type_complexity)]
    pub(crate) fn get_record(&self, tv: TaggedValue) -> Option<(TaggedValue, &[TaggedValue])> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Record {
                record_type,
                fields,
            } => Some((*record_type, fields)),
            _ => None,
        }
    }

    /// Is this value a tree-walker continuation? The variant alone, with no
    /// access to the host payload table and no `Rc` clone, for a dispatch
    /// that only tests the kind (#987). Unlike [`Self::is_continuation`] it
    /// answers `false` for the VM's.
    #[inline]
    pub fn is_tree_walker_continuation(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Continuation { .. })
    }

    /// Is this value a tree-walker closure? The variant alone, with no
    /// access to the host payload table (#990).
    #[inline]
    pub fn is_tree_walker_closure(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Closure { .. })
    }

    /// The shape and frame of the tree-walker closure `tv` is, if it is one,
    /// cloned out of the host payload table (#990).
    #[inline]
    pub fn closure_parts(
        &self,
        tv: TaggedValue,
    ) -> Option<(
        Rc<crate::cps_expr::LambdaShape>,
        Rc<crate::environment::Environment>,
    )> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Closure { id } => Some(self.handles.payloads().closure(*id)),
            _ => None,
        }
    }

    /// Get the CpsContinuation from a TaggedValue, if it is one
    #[inline]
    pub fn get_continuation(
        &self,
        tv: TaggedValue,
    ) -> Option<std::rc::Rc<crate::continuation::CpsContinuation>> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Continuation { id, bytes: _ } => {
                Some(self.handles.payloads().continuation(*id))
            }
            _ => None,
        }
    }

    /// Write `val` as the parameter object `tv`'s value. Returns `false`
    /// if `tv` is no parameter. Crate-private, as the funnel's: outside
    /// core a parameter is read by value ([`Self::parameter_parts`]) and
    /// written through [`ParamValue`](crate::ParamValue) (#708).
    #[inline]
    pub(crate) fn write_parameter(&mut self, tv: TaggedValue, val: TaggedValue) -> bool {
        if !tv.is_object() {
            return false;
        }
        self.object_checks.check("object", tv);
        match &mut self.objects[tv.heap_index() as usize] {
            HeapObjectData::Parameter { value, .. } => {
                *value = val;
                true
            }
            _ => false,
        }
    }

    /// The word of the promise `tv`'s box, if `tv` is a promise.
    /// Crate-private, as the funnel's: outside core a promise is read by
    /// value ([`Self::promise_state`]) and written through
    /// [`PromiseBox`](crate::PromiseBox) or
    /// [`MachinePromiseBox`](crate::MachinePromiseBox) (#708).
    #[inline]
    pub(crate) fn promise_box(&self, tv: TaggedValue) -> Option<TaggedValue> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Promise(promise_box) => Some(*promise_box),
            _ => None,
        }
    }

    /// The state a promise's box holds. `promise_box` is a box's word.
    #[inline]
    pub(crate) fn promise_box_state(&self, promise_box: TaggedValue) -> PromiseState {
        match self.get_object(promise_box) {
            HeapObjectData::PromiseBox(state) => *state,
            _ => unreachable!("a promise's word names its box"),
        }
    }

    /// The state of the promise `tv`, copied out, or `None` if `tv` is none.
    #[inline]
    pub fn promise_state(&self, tv: TaggedValue) -> Option<PromiseState> {
        let promise_box = self.promise_box(tv)?;
        Some(self.promise_box_state(promise_box))
    }

    /// The parameter object `tv`'s current value and its converter, or
    /// `None` if `tv` is none. A parameter holds one value since #930.
    #[inline]
    pub fn parameter_parts(&self, tv: TaggedValue) -> Option<(TaggedValue, Option<TaggedValue>)> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Parameter { value, converter } => Some((*value, *converter)),
            _ => None,
        }
    }

    /// Check if value is a Values (multiple return values)
    #[inline]
    pub fn is_values(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Values(_))
    }

    /// Get the Values contents as Vec<TaggedValue>, if it is one
    pub fn get_values_as_tagged(&self, tv: TaggedValue) -> Option<Vec<TaggedValue>> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Values(vals) => Some(vals.clone()),
            _ => None,
        }
    }

    /// Get string contents as String, if the value is a string
    ///
    /// Returns None if not a string.
    pub fn get_string_contents(&self, tv: TaggedValue) -> Option<String> {
        if tv.is_string() {
            Some(self.get_string_as_utf8(tv))
        } else {
            None
        }
    }

    /// Get the length of a vector, or None if not a vector
    pub fn try_vector_len(&self, tv: TaggedValue) -> Option<usize> {
        if tv.is_vector() {
            Some(self.vector_len(tv))
        } else {
            None
        }
    }

    /// Get all elements of a vector as Vec<TaggedValue>, or None if not a vector
    pub fn try_vector_to_vec(&self, tv: TaggedValue) -> Option<Vec<TaggedValue>> {
        if tv.is_vector() {
            Some(self.vector_slice(tv).to_vec())
        } else {
            None
        }
    }

    /// Get car and cdr of a pair, or None if not a pair
    pub fn try_pair(&self, tv: TaggedValue) -> Option<(TaggedValue, TaggedValue)> {
        if tv.is_pair() {
            Some((self.car(tv), self.cdr(tv)))
        } else {
            None
        }
    }

    /// Get the type name of a TaggedValue (for error messages)
    pub fn type_name(&self, tv: TaggedValue) -> &'static str {
        // Check immediate types first
        if tv.is_fixnum() {
            return "integer";
        }
        if tv == TaggedValue::TRUE || tv == TaggedValue::FALSE {
            return "boolean";
        }
        if tv == TaggedValue::NULL {
            return "null";
        }
        if tv == TaggedValue::EOF {
            return "eof-object";
        }
        if tv == TaggedValue::UNSPECIFIED {
            return "unspecified";
        }
        if tv.is_char() {
            return "character";
        }

        // Check tagged heap types
        if tv.is_pair() {
            return "pair";
        }
        if tv.is_vector() {
            return "vector";
        }
        if tv.is_string() {
            return "string";
        }
        if tv.is_closure() {
            return "procedure";
        }

        // Check object types
        if tv.is_object() {
            match self.get_object(tv) {
                HeapObjectData::BigInt(_) => "integer",
                HeapObjectData::Rational(_) => "rational",
                HeapObjectData::Real(_) => "real",
                HeapObjectData::Complex { .. } => "complex",
                HeapObjectData::Symbol(_) => "symbol",
                HeapObjectData::Bytevector(_) => "bytevector",
                HeapObjectData::Exception { .. } => "error-object",
                HeapObjectData::Procedure(_) => "procedure",
                HeapObjectData::Port(_) => "port",
                HeapObjectData::Ephemeron(_) => "ephemeron",
                HeapObjectData::Macro { .. } => "macro",
                HeapObjectData::CoreSyntax(_) => "syntax",
                HeapObjectData::RecordType { .. } => "record-type",
                HeapObjectData::Record { .. } => "record",
                HeapObjectData::Identifier(_) => "identifier",
                HeapObjectData::Continuation { .. } => "continuation",
                HeapObjectData::Closure { .. } => "procedure",
                HeapObjectData::Parameter { .. } => "parameter",
                HeapObjectData::Promise(_) => "promise",
                HeapObjectData::PromiseBox(_) => "promise-box",
                HeapObjectData::Values(_) => "values",
                HeapObjectData::EnvironmentSpecifier { .. } => "environment",
                HeapObjectData::PromptTag { .. } => "continuation-prompt-tag",
                HeapObjectData::LabelPlaceholder(_) => "label-placeholder",
                HeapObjectData::VmClosure { .. } => "procedure",
                HeapObjectData::VmCode { .. } => "code",
                HeapObjectData::MutableCell(_) => "mutable-cell",
                HeapObjectData::VmContinuation { .. } => "continuation",
                HeapObjectData::VmDelimitedContinuation { .. } => "continuation",
                HeapObjectData::Free => "gc-freed-slot",
            }
        } else {
            "unknown"
        }
    }

    /// Check if value is any kind of number (fixnum, bigint, rational, real, complex)
    #[inline]
    pub fn is_number(&self, tv: TaggedValue) -> bool {
        tv.is_fixnum()
            || (tv.is_object()
                && matches!(
                    self.get_object(tv),
                    HeapObjectData::BigInt(_)
                        | HeapObjectData::Rational(_)
                        | HeapObjectData::Real(_)
                        | HeapObjectData::Complex { .. }
                ))
    }

    /// Check if value is an integer (fixnum or bigint)
    #[inline]
    pub fn is_integer(&self, tv: TaggedValue) -> bool {
        tv.is_fixnum()
            || (tv.is_object() && matches!(self.get_object(tv), HeapObjectData::BigInt(_)))
    }

    /// Check if a number is exact (fixnum, BigInt, or Rational)
    #[inline]
    pub fn is_exact_number(&self, tv: TaggedValue) -> bool {
        if tv.is_fixnum() {
            return true;
        }
        if !tv.is_object() {
            return false;
        }
        matches!(
            self.get_object(tv),
            HeapObjectData::BigInt(_) | HeapObjectData::Rational(_)
        )
    }

    /// Check if a number is inexact (Real, or Complex with any inexact part)
    #[inline]
    pub fn is_inexact_number(&self, tv: TaggedValue) -> bool {
        // Fixnums are never inexact
        if tv.is_fixnum() {
            return false;
        }
        if !tv.is_object() {
            return false;
        }
        match self.get_object(tv) {
            HeapObjectData::Real(_) => true,
            HeapObjectData::Complex { real, imag } => {
                // Complex is inexact if either part is inexact
                self.is_inexact_number(*real) || self.is_inexact_number(*imag)
            }
            _ => false,
        }
    }

    /// Check if a value is exact zero (integer 0, not inexact 0.0)
    /// Used for R7RS real?/rational? predicates on complex numbers
    #[inline]
    pub fn is_exact_zero(&self, tv: TaggedValue) -> bool {
        if tv.is_fixnum() {
            return tv.as_fixnum_unchecked() == 0;
        }
        if !tv.is_object() {
            return false;
        }
        match self.get_object(tv) {
            HeapObjectData::BigInt(n) => n.sign() == num_bigint::Sign::NoSign,
            HeapObjectData::Rational(r) => {
                use num_traits::Zero;
                r.is_zero()
            }
            _ => false,
        }
    }

    /// R7RS real? predicate: true for non-complex numbers, or complex with exact zero imaginary
    #[inline]
    pub fn is_real_r7rs(&self, tv: TaggedValue) -> bool {
        if tv.is_fixnum() {
            return true;
        }
        if !tv.is_object() {
            return false;
        }
        match self.get_object(tv) {
            HeapObjectData::BigInt(_) | HeapObjectData::Rational(_) | HeapObjectData::Real(_) => {
                true
            }
            HeapObjectData::Complex { imag, .. } => self.is_exact_zero(*imag),
            _ => false,
        }
    }

    /// R7RS rational? predicate: true for exact numbers, finite inexact reals,
    /// and complex with exact zero imaginary and finite real part
    #[inline]
    pub fn is_rational_r7rs(&self, tv: TaggedValue) -> bool {
        if tv.is_fixnum() {
            return true;
        }
        if !tv.is_object() {
            return false;
        }
        match self.get_object(tv) {
            HeapObjectData::BigInt(_) | HeapObjectData::Rational(_) => true,
            HeapObjectData::Real(f) => f.is_finite(),
            HeapObjectData::Complex { real, imag } => {
                self.is_exact_zero(*imag) && self.numeric_is_finite(*real).unwrap_or(false)
            }
            _ => false,
        }
    }

    /// R7RS integer? predicate: true for exact integers, inexact integers (e.g., 3.0),
    /// and complex with exact zero imaginary and integer real part
    #[inline]
    pub fn is_integer_r7rs(&self, tv: TaggedValue) -> bool {
        if tv.is_fixnum() {
            return true;
        }
        if !tv.is_object() {
            return false;
        }
        match self.get_object(tv) {
            HeapObjectData::BigInt(_) => true,
            HeapObjectData::Rational(r) => {
                use num_bigint::BigInt;
                r.denom() == &BigInt::from(1)
            }
            HeapObjectData::Real(f) => f.is_finite() && f.trunc() == *f,
            HeapObjectData::Complex { real, imag } => {
                self.is_exact_zero(*imag) && self.is_integer_r7rs(*real)
            }
            _ => false,
        }
    }

    // =========================================================================
    // Equality Methods (eq?, eqv?, equal?)
    // =========================================================================

    /// R7RS eq? - identity: the two words compared (4g.7, #1025). Every
    /// heap value is its slot: a record type since 4g.5, a record since
    /// 4g.6, and a primitive since each `alloc_procedure` takes a fresh `Rc`
    /// ([`Self::alloc_procedure`] asserts it in a check build), so no heap is
    /// read. The VM's inline `eq?` compares the words the same way.
    #[inline]
    pub fn values_eq(&self, a: TaggedValue, b: TaggedValue) -> bool {
        a.raw() == b.raw()
    }

    /// R7RS eqv? - value equality for numbers, pointer equality otherwise
    #[inline]
    pub fn values_eqv(&self, a: TaggedValue, b: TaggedValue) -> bool {
        use num_bigint::BigInt;

        // Fast path: identical raw values
        if a.raw() == b.raw() {
            return true;
        }

        // Check if both are fixnums (already handled by raw comparison above)
        // If one is fixnum and other isn't, check for BigInt equivalence
        if a.is_fixnum() {
            if b.is_object()
                && let Some(b_big) = self.bigint_ref(b)
            {
                return BigInt::from(a.as_fixnum_unchecked()) == *b_big;
            }
            return false;
        }
        if b.is_fixnum() {
            if a.is_object()
                && let Some(a_big) = self.bigint_ref(a)
            {
                return *a_big == BigInt::from(b.as_fixnum_unchecked());
            }
            return false;
        }

        // Both are heap objects - compare by type and value for numbers
        if !a.is_object() || !b.is_object() {
            return false;
        }

        match (self.get_object(a), self.get_object(b)) {
            // BigInt comparison
            (HeapObjectData::BigInt(a_val), HeapObjectData::BigInt(b_val)) => a_val == b_val,
            // Rational comparison
            (HeapObjectData::Rational(a_val), HeapObjectData::Rational(b_val)) => a_val == b_val,
            (HeapObjectData::Real(a_val), HeapObjectData::Real(b_val)) => real_eqv(*a_val, *b_val),
            // Complex comparison - recursively compare real and imaginary parts
            (
                HeapObjectData::Complex {
                    real: a_real,
                    imag: a_imag,
                },
                HeapObjectData::Complex {
                    real: b_real,
                    imag: b_imag,
                },
            ) => self.values_eqv(*a_real, *b_real) && self.values_eqv(*a_imag, *b_imag),
            // Symbol comparison - should have same raw if same symbol (interned)
            // Already checked by raw comparison above
            (HeapObjectData::Symbol(a_sym), HeapObjectData::Symbol(b_sym)) => a_sym == b_sym,
            // Native Identifier comparison (eqv? compares by name only, like
            // symbols): by the names' words, since each spelling is one
            // interned symbol (#790). A relinked identifier's name is a
            // symbol no table interns, which shares its spelling with
            // another relinked identifier's, or with the symbol quote
            // stripping interns, so its spelling is compared, as every
            // identifier's was before.
            (
                HeapObjectData::Identifier(IdentifierData {
                    name: a,
                    relinked: a_relinked,
                    ..
                }),
                HeapObjectData::Identifier(IdentifierData {
                    name: b,
                    relinked: b_relinked,
                    ..
                }),
            ) => {
                a == b
                    || ((*a_relinked || *b_relinked)
                        && self.symbol_spelling(*a) == self.symbol_spelling(*b))
            }
            (
                HeapObjectData::Symbol(_),
                HeapObjectData::Identifier(IdentifierData { name, relinked, .. }),
            ) => {
                *name == a || (*relinked && self.symbol_spelling(a) == self.symbol_spelling(*name))
            }
            (
                HeapObjectData::Identifier(IdentifierData { name, relinked, .. }),
                HeapObjectData::Symbol(_),
            ) => {
                *name == b || (*relinked && self.symbol_spelling(*name) == self.symbol_spelling(b))
            }
            // A procedure, a record type and a record are their slots
            // (4g.7, #1025), which the raw compare above answers.
            _ => false,
        }
    }

    /// R7RS equal? - deep structural equality
    /// Compares pairs, vectors, strings, and bytevectors recursively
    pub fn values_equal(&self, a: TaggedValue, b: TaggedValue) -> bool {
        use num_bigint::BigInt;

        // Fast path: identical raw values
        if a.raw() == b.raw() {
            return true;
        }

        // Check immediate values
        if a.is_fixnum() && b.is_fixnum() {
            return false; // Already checked by raw comparison
        }

        // Handle fixnum vs BigInt
        if a.is_fixnum() {
            if b.is_object()
                && let Some(b_big) = self.bigint_ref(b)
            {
                return BigInt::from(a.as_fixnum_unchecked()) == *b_big;
            }
            return false;
        }
        if b.is_fixnum() {
            if a.is_object()
                && let Some(a_big) = self.bigint_ref(a)
            {
                return *a_big == BigInt::from(b.as_fixnum_unchecked());
            }
            return false;
        }

        // Both are heap objects
        if !a.is_object() || !b.is_object() {
            return false;
        }

        match (self.get_object(a), self.get_object(b)) {
            // Numeric types - use eqv? semantics
            (HeapObjectData::BigInt(a_val), HeapObjectData::BigInt(b_val)) => a_val == b_val,
            (HeapObjectData::Rational(a_val), HeapObjectData::Rational(b_val)) => a_val == b_val,
            (HeapObjectData::Real(a_val), HeapObjectData::Real(b_val)) => real_eqv(*a_val, *b_val),
            (
                HeapObjectData::Complex {
                    real: a_real,
                    imag: a_imag,
                },
                HeapObjectData::Complex {
                    real: b_real,
                    imag: b_imag,
                },
            ) => self.values_equal(*a_real, *b_real) && self.values_equal(*a_imag, *b_imag),

            // Symbol comparison
            (HeapObjectData::Symbol(a_sym), HeapObjectData::Symbol(b_sym)) => a_sym == b_sym,

            // Native Bytevector comparison
            (HeapObjectData::Bytevector(a_bytes), HeapObjectData::Bytevector(b_bytes)) => {
                a_bytes == b_bytes
            }
            // Native Record - deep structural comparison for equal?
            (
                HeapObjectData::Record {
                    record_type: rt_a,
                    fields: f_a,
                },
                HeapObjectData::Record {
                    record_type: rt_b,
                    fields: f_b,
                },
            ) => {
                if rt_a != rt_b {
                    return false;
                }
                let (fa, fb) = (f_a, f_b);
                if fa.len() != fb.len() {
                    return false;
                }
                for (av, bv) in fa.iter().zip(fb.iter()) {
                    if !self.tagged_values_equal(*av, *bv) {
                        return false;
                    }
                }
                true
            }
            // Native pairs - deep comparison
            // Note: We can't easily compare native pairs here because we only have
            // HeapObjectData, not the pair storage. Native pairs use TAG_PAIR which
            // doesn't go through get_object(). Handle this case specially.
            _ => false,
        }
    }

    /// Deep structural comparison for native pairs
    pub fn pairs_equal(&self, a: TaggedValue, b: TaggedValue) -> bool {
        a.is_pair() && b.is_pair() && self.tagged_values_equal(a, b)
    }

    /// Deep structural comparison for native vectors
    pub fn vectors_equal(&self, a: TaggedValue, b: TaggedValue) -> bool {
        a.is_vector() && b.is_vector() && self.tagged_values_equal(a, b)
    }

    /// Full equal? implementation that handles all value types.
    ///
    /// R7RS 6.1: "`equal?` must always terminate even if its arguments are
    /// circular data structures". Pairs, vectors and records are walked
    /// without Rust recursion: the cdr spine of a list is followed in place,
    /// a vector or record is stepped through by index, and only a *nested*
    /// container is pushed on a worklist — so comparing two flat lists
    /// allocates nothing, and a long one cannot overflow the stack. Once the
    /// walk has entered more containers than any sane acyclic structure has
    /// (`RECORD_VISITS_AFTER`), every (a, b) container pair it enters is
    /// recorded and not entered twice; treating a revisit as equal is the
    /// coinductive reading every implementation uses. Below that bound the
    /// acyclic case pays nothing beyond the walk itself.
    pub fn tagged_values_equal(&self, a: TaggedValue, b: TaggedValue) -> bool {
        const RECORD_VISITS_AFTER: usize = 1 << 20;
        enum Item {
            Pair(TaggedValue, TaggedValue),
            /// Elements `i..` of two vectors or records, fetched by index so
            /// the worklist never holds a copy of the contents.
            Indexed(TaggedValue, TaggedValue, usize),
        }
        let mut work: Vec<Item> = Vec::new();
        let mut visited: std::collections::HashSet<(u64, u64)> = std::collections::HashSet::new();
        let mut entered = 0usize;

        // Enter the container pair (a, b); `false` means "already entered,
        // assume equal", `true` means "walk it".
        let mut enter = |a: TaggedValue, b: TaggedValue| -> bool {
            entered += 1;
            entered <= RECORD_VISITS_AFTER || visited.insert((a.raw(), b.raw()))
        };

        let mut item = Item::Pair(a, b);
        loop {
            match item {
                Item::Pair(mut a, mut b) => {
                    // Walk the cdr spine in place; descend into a nested
                    // container only through the worklist.
                    loop {
                        if a.raw() == b.raw() {
                            break;
                        }
                        if a.is_pair() && b.is_pair() {
                            if !enter(a, b) {
                                break;
                            }
                            let (ca, cb) = (self.car(a), self.car(b));
                            if ca.raw() != cb.raw() {
                                if self.both_containers(ca, cb) {
                                    work.push(Item::Pair(ca, cb));
                                } else if !self.equal_leaf(ca, cb) {
                                    return false;
                                }
                            }
                            a = self.cdr(a);
                            b = self.cdr(b);
                        } else if self.both_indexed(a, b) {
                            if enter(a, b) {
                                work.push(Item::Indexed(a, b, 0));
                            }
                            break;
                        } else if !self.equal_leaf(a, b) {
                            return false;
                        } else {
                            break;
                        }
                    }
                }
                Item::Indexed(a, b, i) => {
                    let (len_a, len_b) = (self.indexed_len(a), self.indexed_len(b));
                    if len_a != len_b {
                        return false;
                    }
                    if i < len_a {
                        let (ea, eb) = (self.indexed_ref(a, i), self.indexed_ref(b, i));
                        work.push(Item::Indexed(a, b, i + 1));
                        if ea.raw() != eb.raw() {
                            if self.both_containers(ea, eb) {
                                work.push(Item::Pair(ea, eb));
                            } else if !self.equal_leaf(ea, eb) {
                                return false;
                            }
                        }
                    }
                }
            }
            match work.pop() {
                Some(next) => item = next,
                None => return true,
            }
        }
    }

    /// Both a pair, both a vector, or both a record — the shapes
    /// [`Self::tagged_values_equal`] walks rather than compares as leaves.
    fn both_containers(&self, a: TaggedValue, b: TaggedValue) -> bool {
        (a.is_pair() && b.is_pair()) || self.both_indexed(a, b)
    }

    /// Both a vector, or both a record of the same type.
    fn both_indexed(&self, a: TaggedValue, b: TaggedValue) -> bool {
        (a.is_vector() && b.is_vector())
            || matches!(
                (self.get_record(a), self.get_record(b)),
                (Some((ra, _)), Some((rb, _))) if ra == rb
            )
    }

    fn indexed_len(&self, tv: TaggedValue) -> usize {
        if tv.is_vector() {
            self.vector_len(tv)
        } else {
            self.get_record(tv).map_or(0, |(_, f)| f.len())
        }
    }

    fn indexed_ref(&self, tv: TaggedValue, i: usize) -> TaggedValue {
        if tv.is_vector() {
            self.vector_ref(tv, i)
        } else {
            self.get_record(tv).expect("record").1[i]
        }
    }

    /// `equal?` on two values that are not both containers of the same kind —
    /// the leaves of [`Self::tagged_values_equal`]'s walk. (Two records of
    /// the same type are walked; two of different types fall through to
    /// `values_equal`, which says no.)
    fn equal_leaf(&self, a: TaggedValue, b: TaggedValue) -> bool {
        // Fast path: identical raw values
        if a.raw() == b.raw() {
            return true;
        }

        // Check for null
        if a.is_null() && b.is_null() {
            return true;
        }
        if a.is_null() || b.is_null() {
            return false;
        }

        // Check for native bytevectors
        if let (Some(a_bytes), Some(b_bytes)) =
            (self.get_bytevector_bytes(a), self.get_bytevector_bytes(b))
        {
            return a_bytes == b_bytes;
        }

        // Check for native strings
        if a.is_string() && b.is_string() {
            return self.get_string_chars(a) == self.get_string_chars(b);
        }

        // Check for characters
        if a.is_char() && b.is_char() {
            return false; // If equal, raw would match
        }

        // Check for booleans
        if a.is_boolean() && b.is_boolean() {
            return false; // If equal, raw would match
        }

        // Check for fixnums
        if a.is_fixnum() && b.is_fixnum() {
            return false; // If equal, raw would match
        }

        // Use values_equal for other heap objects
        self.values_equal(a, b)
    }

    /// Compute a hash for a TaggedValue consistent with `equal?`.
    ///
    /// Objects that are `equal?` produce the same hash. Uses a depth limit
    /// to avoid excessive recursion on deep structures.
    pub fn tagged_value_hash(&self, tv: TaggedValue) -> u64 {
        self.tagged_value_hash_depth(tv, 8)
    }

    /// Compute a hash for a TaggedValue consistent with `eq?`.
    ///
    /// Identity, not structure. Hashing a mutable object's *contents* means
    /// its hash moves when it is mutated, so an `eq?` table loses the key it
    /// still holds; it also makes a procedure key an error (nothing about a
    /// procedure is hashable structurally) and a circular key an unbounded
    /// recursion. All three were live through `(make-hash-table eq?)`.
    ///
    /// The word is a sound identity because the collector does not move
    /// objects — the same property [`Self::tagged_value_hash`] already relies
    /// on for its own fallback. Every heap value hashes by its word
    /// (`TaggedValue::identity_bits`: less a check build's stamp, the tag
    /// shifted out), since [`Self::values_eq`] compares words (4g.7, #1025):
    /// a primitive, a record type and a record, which it compared by the
    /// `Rc` behind them until 4g, are each their slot. A tree-walker closure
    /// is its slot since #990. For an arena reference the bits are its index,
    /// so the hash is the one an index gave; a block pair hashes by its
    /// address (5b.3, #1054), with no `HASHED` bit, since nothing moves
    /// before stage 8.
    ///
    /// Immediates fall through to the structural hash, which for a fixnum,
    /// character, boolean or `()` already *is* the identity hash — `eq?`
    /// compares those by raw value.
    pub fn tagged_value_hash_identity(&self, tv: TaggedValue) -> u64 {
        #[inline]
        fn mix(x: u64) -> u64 {
            let mut h = x.wrapping_mul(0x9e3779b97f4a7c15);
            h ^= h >> 32;
            h
        }
        if tv.is_object() || tv.is_heap_pointer() {
            crate::census::identity_hash(crate::census::IdentityHash::Index);
            return mix(tv.identity_bits());
        }
        crate::census::identity_hash(crate::census::IdentityHash::Immediate);
        self.tagged_value_hash(tv)
    }

    fn tagged_value_hash_depth(&self, tv: TaggedValue, depth: u32) -> u64 {
        // Null
        if tv.is_null() {
            return 0x517cc1b727220a95;
        }
        // Boolean
        if tv.is_boolean() {
            return if tv.is_truthy() {
                0x9e3779b97f4a7c15
            } else {
                0x6c62272e07bb0142
            };
        }
        // Fixnum
        if tv.is_fixnum() {
            let mut h = tv.as_fixnum_unchecked() as u64;
            h = h.wrapping_mul(0x517cc1b727220a95);
            h ^= h >> 32;
            return h;
        }
        // Char
        if tv.is_char() {
            let c = tv.as_char_unchecked() as u64;
            return c.wrapping_mul(0x9e3779b97f4a7c15);
        }
        // String (native)
        if tv.is_string() {
            let chars = self.get_string_chars(tv);
            let mut h: u64 = 0xcbf29ce484222325; // FNV offset basis
            for &c in chars {
                h ^= c as u64;
                h = h.wrapping_mul(0x100000001b3); // FNV prime
            }
            return h;
        }
        // Pair
        if tv.is_pair() {
            if depth == 0 {
                return 0x01000193;
            }
            let car = self.car(tv);
            let cdr = self.cdr(tv);
            let h1 = self.tagged_value_hash_depth(car, depth - 1);
            let h2 = self.tagged_value_hash_depth(cdr, depth - 1);
            return h1.wrapping_mul(31).wrapping_add(h2);
        }
        // Vector
        if tv.is_vector() {
            if depth == 0 {
                return 0x811c9dc5;
            }
            let len = self.vector_len(tv);
            let mut h: u64 = len as u64;
            let limit = len.min(8); // Hash at most 8 elements
            for i in 0..limit {
                let elem = self.vector_ref(tv, i);
                h = h
                    .wrapping_mul(31)
                    .wrapping_add(self.tagged_value_hash_depth(elem, depth - 1));
            }
            return h;
        }
        // Heap objects
        if tv.is_object() {
            match self.get_object(tv) {
                HeapObjectData::BigInt(n) => {
                    use std::hash::{Hash, Hasher};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    n.hash(&mut hasher);
                    return hasher.finish();
                }
                HeapObjectData::Rational(r) => {
                    use std::hash::{Hash, Hasher};
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    r.numer().hash(&mut hasher);
                    r.denom().hash(&mut hasher);
                    return hasher.finish();
                }
                HeapObjectData::Real(f) => {
                    if f.is_nan() {
                        return 0x7ff8000000000000;
                    }
                    return f.to_bits();
                }
                HeapObjectData::Complex { real, imag } => {
                    let h1 = self.tagged_value_hash_depth(*real, depth);
                    let h2 = self.tagged_value_hash_depth(*imag, depth);
                    return h1.wrapping_mul(31).wrapping_add(h2);
                }
                HeapObjectData::Symbol(s) => {
                    let mut h: u64 = 0xcbf29ce484222325;
                    for c in s.chars() {
                        h ^= c as u64;
                        h = h.wrapping_mul(0x100000001b3);
                    }
                    return h;
                }
                HeapObjectData::Bytevector(bytes) => {
                    let mut h: u64 = 0xcbf29ce484222325;
                    for &b in bytes.iter() {
                        h ^= b as u64;
                        h = h.wrapping_mul(0x100000001b3);
                    }
                    return h;
                }
                // As `equal?` compares it (#1018): its type, by the type's
                // slot, then its fields, the first eight, as a vector's
                // elements are hashed.
                HeapObjectData::Record {
                    record_type,
                    fields,
                } => {
                    let mut h = (record_type.heap_index() as u64).wrapping_mul(0x9e3779b97f4a7c15);
                    if depth == 0 {
                        return h;
                    }
                    h = h.wrapping_add(fields.len() as u64);
                    for &field in fields.iter().take(8) {
                        h = h
                            .wrapping_mul(31)
                            .wrapping_add(self.tagged_value_hash_depth(field, depth - 1));
                    }
                    return h;
                }
                _ => {
                    crate::census::equal_hash_fallback();
                    return tv.heap_index() as u64;
                }
            }
        }
        // Unspecified, eof, etc.
        0
    }

    /// Check if a numeric value is finite
    /// Returns None if not a number, Some(true) if finite, Some(false) if infinite/NaN
    #[inline]
    pub fn numeric_is_finite(&self, tv: TaggedValue) -> Option<bool> {
        // Fixnums are always finite
        if tv.is_fixnum() {
            return Some(true);
        }
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::BigInt(_) | HeapObjectData::Rational(_) => Some(true),
            HeapObjectData::Real(f) => Some(f.is_finite()),
            HeapObjectData::Complex { real, imag } => {
                // Complex is finite if both parts are finite
                let real_finite = self.numeric_is_finite(*real).unwrap_or(false);
                let imag_finite = self.numeric_is_finite(*imag).unwrap_or(false);
                Some(real_finite && imag_finite)
            }
            _ => None,
        }
    }

    /// Check if a numeric value is infinite
    /// Returns None if not a number, Some(true) if infinite, Some(false) otherwise
    #[inline]
    pub fn numeric_is_infinite(&self, tv: TaggedValue) -> Option<bool> {
        // Fixnums are never infinite
        if tv.is_fixnum() {
            return Some(false);
        }
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::BigInt(_) | HeapObjectData::Rational(_) => Some(false),
            HeapObjectData::Real(f) => Some(f.is_infinite()),
            HeapObjectData::Complex { real, imag } => {
                // Complex is infinite if either part is infinite
                let real_inf = self.numeric_is_infinite(*real).unwrap_or(false);
                let imag_inf = self.numeric_is_infinite(*imag).unwrap_or(false);
                Some(real_inf || imag_inf)
            }
            _ => None,
        }
    }

    /// Check if a numeric value is NaN
    /// Returns None if not a number, Some(true) if NaN, Some(false) otherwise
    #[inline]
    pub fn numeric_is_nan(&self, tv: TaggedValue) -> Option<bool> {
        // Fixnums are never NaN
        if tv.is_fixnum() {
            return Some(false);
        }
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::BigInt(_) | HeapObjectData::Rational(_) => Some(false),
            HeapObjectData::Real(f) => Some(f.is_nan()),
            HeapObjectData::Complex { real, imag } => {
                // Complex is NaN if either part is NaN
                let real_nan = self.numeric_is_nan(*real).unwrap_or(false);
                let imag_nan = self.numeric_is_nan(*imag).unwrap_or(false);
                Some(real_nan || imag_nan)
            }
            _ => None,
        }
    }

    // =========================================================================
    // Data Extraction Methods
    // =========================================================================
    //
    // These methods extract the underlying data from TaggedValues.

    /// Get symbol name (if value is a symbol)
    #[inline]
    pub fn get_symbol_name(&self, tv: TaggedValue) -> Option<&str> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Symbol(s) => Some(s.as_ref()),
            _ => None,
        }
    }

    /// Get BigInt value (if value is a bigint), as a copy: nothing outside
    /// the heap module is lent the object's payload (5a.0.5, #1053).
    pub fn get_bigint(&self, tv: TaggedValue) -> Option<BigInt> {
        self.bigint_ref(tv).cloned()
    }

    /// A bigint's payload, lent to the heap module's own comparisons.
    #[inline]
    fn bigint_ref(&self, tv: TaggedValue) -> Option<&BigInt> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::BigInt(n) => Some(n),
            _ => None,
        }
    }

    /// Get Rational value (if value is a rational), as a copy, as
    /// [`Heap::get_bigint`] answers.
    pub fn get_rational(&self, tv: TaggedValue) -> Option<BigRational> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Rational(r) => Some(r.clone()),
            _ => None,
        }
    }

    /// Get Real value (if value is a boxed f64)
    #[inline]
    pub fn get_real(&self, tv: TaggedValue) -> Option<f64> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Real(f) => Some(*f),
            _ => None,
        }
    }

    /// Get Complex parts (if value is complex)
    #[inline]
    pub fn get_complex(&self, tv: TaggedValue) -> Option<(TaggedValue, TaggedValue)> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Complex { real, imag } => Some((*real, *imag)),
            _ => None,
        }
    }

    /// Get bytevector bytes (if value is a native bytevector)
    #[inline]
    pub fn get_bytevector(&self, tv: TaggedValue) -> Option<&[u8]> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Bytevector(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// Check if value is a bytevector
    #[inline]
    pub fn is_any_bytevector(&self, tv: TaggedValue) -> bool {
        tv.is_object() && matches!(self.get_object(tv), HeapObjectData::Bytevector(_))
    }

    /// Get bytevector length, None if not a bytevector
    #[inline]
    pub fn bytevector_len(&self, tv: TaggedValue) -> Option<usize> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Bytevector(bytes) => Some(bytes.len()),
            _ => None,
        }
    }

    /// Get byte at index, None if not bytevector or out of bounds
    #[inline]
    pub fn bytevector_u8_ref(&self, tv: TaggedValue, index: usize) -> Option<u8> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Bytevector(bytes) => bytes.get(index).copied(),
            _ => None,
        }
    }

    /// Get bytevector bytes as cloned Vec<u8>
    pub fn get_bytevector_bytes(&self, tv: TaggedValue) -> Option<Vec<u8>> {
        if !tv.is_object() {
            return None;
        }
        match self.get_object(tv) {
            HeapObjectData::Bytevector(bytes) => Some(bytes.clone()),
            _ => None,
        }
    }

    /// Set byte at index for a bytevector.
    /// Returns true if successful, false if not a bytevector.
    /// Panics if index is out of bounds (caller should validate).
    pub fn bytevector_u8_set(&mut self, tv: TaggedValue, index: usize, byte: u8) -> bool {
        if !tv.is_object() {
            return false;
        }
        self.object_checks.check("object", tv);
        let obj = &mut self.objects[tv.heap_index() as usize];
        match obj {
            HeapObjectData::Bytevector(bytes) => {
                bytes[index] = byte;
                true
            }
            _ => false,
        }
    }

    /// Copy bytes into a bytevector at a given offset.
    /// Returns true if successful, false if not a bytevector.
    pub fn bytevector_copy_into(&mut self, tv: TaggedValue, at: usize, src: &[u8]) -> bool {
        if !tv.is_object() {
            return false;
        }
        self.object_checks.check("object", tv);
        let obj = &mut self.objects[tv.heap_index() as usize];
        match obj {
            HeapObjectData::Bytevector(bytes) => {
                bytes[at..at + src.len()].copy_from_slice(src);
                true
            }
            _ => false,
        }
    }

    // =========================================================================
    // List Operations (convenience methods)
    // =========================================================================

    /// Build a proper list from an iterator of values
    pub fn list_from_iter<I>(&mut self, iter: I) -> TaggedValue
    where
        I: IntoIterator<Item = TaggedValue>,
        I::IntoIter: DoubleEndedIterator,
    {
        self.list_from_iter_with_tail(iter, TaggedValue::NULL)
    }

    /// Build a (possibly improper) list ending in `tail` from the iterator's
    /// elements. `(a b . c)` is `list_from_iter_with_tail([a, b], c)`.
    ///
    /// Conses back to front — hence the `DoubleEndedIterator` bound — with
    /// no staging: the partial list needs no GC root (see `alloc_pair`). A
    /// caller with a forward-only iterator should restructure toward a
    /// reversible source rather than collect into a `Vec` here; the staging
    /// is exactly what this method avoids.
    pub fn list_from_iter_with_tail<I>(&mut self, iter: I, tail: TaggedValue) -> TaggedValue
    where
        I: IntoIterator<Item = TaggedValue>,
        I::IntoIter: DoubleEndedIterator,
    {
        let mut result = tail;
        for item in iter.into_iter().rev() {
            result = self.alloc_pair(item, result);
        }
        result
    }

    /// Check if value is a proper list (ends with null)
    pub fn is_list(&self, tv: TaggedValue) -> bool {
        if tv.is_null() {
            return true;
        }
        if !tv.is_pair() {
            return false;
        }
        let mut current = tv;
        let mut seen = std::collections::HashSet::new();

        loop {
            if current.is_null() {
                return true;
            }
            if !current.is_pair() {
                return false;
            }
            // Cycle detection
            if !seen.insert(current.raw()) {
                return false;
            }
            current = self.cdr(current);
        }
    }

    /// Get list length (None if not a proper list)
    pub fn list_len(&self, tv: TaggedValue) -> Option<usize> {
        if tv.is_null() {
            return Some(0);
        }
        if !tv.is_pair() {
            return None;
        }
        let mut current = tv;
        let mut len = 0;
        let mut seen = std::collections::HashSet::new();

        loop {
            if current.is_null() {
                return Some(len);
            }
            if !current.is_pair() {
                return None;
            }
            // Cycle detection
            if !seen.insert(current.raw()) {
                return None;
            }
            len += 1;
            current = self.cdr(current);
        }
    }

    /// Get nth element of a list (0-indexed)
    /// Returns None if index is out of bounds or not a proper list
    pub fn list_ref(&self, tv: TaggedValue, index: usize) -> Option<TaggedValue> {
        let mut current = tv;
        let mut i = 0;

        loop {
            if current.is_null() {
                return None; // Index out of bounds
            }
            if !current.is_pair() {
                return None; // Not a pair
            }
            if i == index {
                return Some(self.car(current));
            }
            current = self.cdr(current);
            i += 1;
        }
    }

    /// Get tail of list after dropping n elements
    /// Returns None if n > list length or not a proper list
    pub fn list_tail(&self, tv: TaggedValue, n: usize) -> Option<TaggedValue> {
        let mut current = tv;

        for _ in 0..n {
            if current.is_null() {
                return None; // n > list length
            }
            if !current.is_pair() {
                return None; // Not a pair
            }
            current = self.cdr(current);
        }

        Some(current)
    }

    /// Convert a proper list to a Vec, rejecting improper and circular cdr chains.
    pub fn list_to_vec(&self, tv: TaggedValue) -> Option<Vec<TaggedValue>> {
        match self.spine(tv) {
            (elements, SpineEnd::Null) => Some(elements),
            _ => None,
        }
    }

    /// The cars along `tv`'s chain of cdrs, and how the chain ends.
    ///
    /// Stops on a cycle, which a plain walk of the cdrs follows forever. Cycle
    /// detection uses constant space beyond the returned elements: `slow`
    /// advances once for every two pairs collected by `current`, so it meets
    /// `current` only if the chain comes back on itself. Nothing can mutate
    /// the chain while this method borrows the heap.
    ///
    /// The reader accepts datum labels, so a program can be circular. Every
    /// walk of code over a list's spine goes through here, or through
    /// [`Heap::list_to_vec`], so that one is refused rather than walked until
    /// memory runs out (#459).
    pub fn spine(&self, tv: TaggedValue) -> (Vec<TaggedValue>, SpineEnd) {
        let mut elements = Vec::new();
        let mut current = tv;
        let mut slow = tv;
        let mut move_slow = false;

        loop {
            if current.is_null() {
                return (elements, SpineEnd::Null);
            }
            let Some((car, cdr)) = self.try_pair(current) else {
                return (elements, SpineEnd::Improper(current));
            };
            elements.push(car);
            current = cdr;
            if move_slow {
                slow = self.cdr(slow);
                if current == slow {
                    return (elements, SpineEnd::Circular);
                }
            }
            move_slow = !move_slow;
        }
    }

    /// Whether `tv`'s chain of cdrs comes back on itself — [`Heap::spine`]'s
    /// question, without collecting the elements.
    pub fn spine_is_circular(&self, tv: TaggedValue) -> bool {
        let mut current = tv;
        let mut slow = tv;
        let mut move_slow = false;
        while let Some((_, cdr)) = self.try_pair(current) {
            current = cdr;
            if move_slow {
                slow = self.cdr(slow);
                if current == slow {
                    return true;
                }
            }
            move_slow = !move_slow;
        }
        false
    }

    /// Reverse a proper list. Validate before allocating any output pairs.
    pub fn list_reverse(&mut self, tv: TaggedValue) -> Option<TaggedValue> {
        let elements = self.list_to_vec(tv)?;
        Some(self.list_from_iter(elements.into_iter().rev()))
    }

    /// Copy the first list's spine onto second, which may be any value.
    pub fn list_append(&mut self, first: TaggedValue, second: TaggedValue) -> Option<TaggedValue> {
        let elements = self.list_to_vec(first)?;
        Some(self.list_from_iter_with_tail(elements, second))
    }

    // =========================================================================
    // Statistics
    // =========================================================================

    /// Get heap statistics. Walks the arenas for `committed_bytes`, so it
    /// is for diagnostics, not a hot path.
    pub fn stats(&self) -> HeapStats {
        HeapStats {
            pairs: self.pairs.len(),
            vectors: self.vectors.len(),
            strings: self.strings.len(),
            objects: self.objects.len(),
            symbols: self.symbol_table.len(),
            free_pairs: self.free_pairs.len(),
            free_vectors: self.free_vectors.len(),
            free_strings: self.free_strings.len(),
            free_objects: self.free_objects.len() + self.free_code_objects.len(),
            allocs_since_gc: self.allocs_since_gc,
            gc_collections: self.gc_collections,
            gc_last_swept: self.gc_last_swept,
            gc_live_objects: self.gc_live_objects,
            gc_deferred_collections: self.gc_deferred_collections,
            descriptors_since_gc: self.descriptors_since_gc(),
            descriptor_collections: self.descriptor_collections,
            live_bytes: self.live_bytes(),
            bytes_allocated: self.bytes_allocated(),
            bytes_reclaimed: self.bytes_reclaimed(),
            committed_bytes: self.committed_bytes(),
            external_bytes: self.external_bytes(),
        }
    }
}

impl Default for Heap {
    fn default() -> Self {
        Self::new()
    }
}

/// Heap statistics
#[derive(Debug, Clone)]
pub struct HeapStats {
    pub pairs: usize,
    pub vectors: usize,
    pub strings: usize,
    pub objects: usize,
    pub symbols: usize,
    pub free_pairs: usize,
    pub free_vectors: usize,
    pub free_strings: usize,
    pub free_objects: usize,
    pub allocs_since_gc: usize,
    pub gc_collections: u64,
    pub gc_last_swept: usize,
    /// [`Heap::gc_live_objects`]: the objects the last collection found
    /// live, of every kind.
    pub gc_live_objects: usize,
    /// [`Heap::gc_deferred_collections`]: collections asked for at a call
    /// and posted instead, where collection was deferred.
    pub gc_deferred_collections: u64,
    /// [`Heap::descriptors_since_gc`]: file ports opened since the last
    /// collection and not closed since.
    pub descriptors_since_gc: usize,
    /// [`Heap::descriptor_collections`]: collections descriptor pressure
    /// posted.
    pub descriptor_collections: u64,
    /// [`Heap::live_bytes`]: L, what the last collection found live.
    pub live_bytes: usize,
    /// [`Heap::bytes_allocated`]: every byte charged so far.
    pub bytes_allocated: u64,
    /// [`Heap::bytes_reclaimed`]: every byte the collections have freed.
    pub bytes_reclaimed: u64,
    /// [`Heap::committed_bytes`]: what the arenas hold now, live or not.
    pub committed_bytes: usize,
    /// [`Heap::external_bytes`]: what is held outside the arenas on heap
    /// objects' behalf, now.
    pub external_bytes: usize,
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    /// An arena object's identity hash is the one its index gave before
    /// heap values hashed by word (5b.3, #1054), in every arena and in
    /// every build, a check build's stamp included: no `eq?` table's order
    /// moves.
    #[test]
    fn an_arena_object_hashes_as_its_index_did() {
        let mut heap = Heap::new();
        let pair = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::NULL);
        let values = [
            pair,
            heap.alloc_vector(vec![pair]),
            heap.alloc_string("s".to_owned()),
            heap.intern_symbol("an-identity-key"),
            heap.alloc_mutable_cell(TaggedValue::FALSE),
        ];
        let index_mix = |index: u64| {
            let h = index.wrapping_mul(0x9e3779b97f4a7c15);
            h ^ (h >> 32)
        };
        for value in values {
            assert_eq!(value.identity_bits(), u64::from(value.heap_index()));
            assert_eq!(
                heap.tagged_value_hash_identity(value),
                index_mix(u64::from(value.heap_index())),
                "{:#018x}",
                value.raw()
            );
            // A reused slot's stamp, which a fresh slot's generation 0
            // leaves out, is masked.
            #[cfg(any(debug_assertions, feature = "gc-check"))]
            assert_eq!(
                value.with_generation(0xBEEF).identity_bits(),
                value.identity_bits()
            );
        }
    }

    #[test]
    fn test_heap_new() {
        let heap = Heap::new();
        let stats = heap.stats();
        assert_eq!(stats.pairs, 0);
        assert_eq!(stats.vectors, 0);
        assert_eq!(stats.strings, 0);
    }

    // -------------------------------------------------------------------------
    // Pair tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_pair_alloc() {
        let mut heap = Heap::new();
        let car = TaggedValue::fixnum(1);
        let cdr = TaggedValue::fixnum(2);
        let pair = heap.alloc_pair(car, cdr);

        assert!(pair.is_pair());
        assert_eq!(heap.car(pair), car);
        assert_eq!(heap.cdr(pair), cdr);
    }

    #[test]
    fn test_pair_set() {
        let mut heap = Heap::new();
        let pair = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::fixnum(2));

        heap.set_car(pair, TaggedValue::fixnum(10));
        heap.set_cdr(pair, TaggedValue::fixnum(20));

        assert_eq!(heap.car(pair).as_fixnum_unchecked(), 10);
        assert_eq!(heap.cdr(pair).as_fixnum_unchecked(), 20);
    }

    #[test]
    fn test_list_construction() {
        let mut heap = Heap::new();

        // Build (1 2 3)
        let three = heap.alloc_pair(TaggedValue::fixnum(3), TaggedValue::NULL);
        let two = heap.alloc_pair(TaggedValue::fixnum(2), three);
        let one = heap.alloc_pair(TaggedValue::fixnum(1), two);

        assert!(heap.is_list(one));
        assert_eq!(heap.list_len(one), Some(3));

        assert_eq!(heap.car(one).as_fixnum_unchecked(), 1);
        assert_eq!(heap.car(heap.cdr(one)).as_fixnum_unchecked(), 2);
        assert_eq!(heap.car(heap.cdr(heap.cdr(one))).as_fixnum_unchecked(), 3);
        assert!(heap.cdr(heap.cdr(heap.cdr(one))).is_null());
    }

    #[test]
    fn test_list_from_iter() {
        let mut heap = Heap::new();
        let list = heap.list_from_iter([
            TaggedValue::fixnum(1),
            TaggedValue::fixnum(2),
            TaggedValue::fixnum(3),
        ]);

        assert!(heap.is_list(list));
        assert_eq!(heap.list_len(list), Some(3));
        assert_eq!(heap.car(list).as_fixnum_unchecked(), 1);
    }

    #[test]
    fn test_improper_list() {
        let mut heap = Heap::new();
        // Build (1 . 2) - improper pair
        let pair = heap.alloc_pair(TaggedValue::fixnum(1), TaggedValue::fixnum(2));

        assert!(!heap.is_list(pair));
        assert_eq!(heap.list_len(pair), None);
    }

    #[test]
    fn list_collection_rejects_cycles_without_allocating_pairs() {
        // Exercise both parities, self-cycles, and entry after a finite prefix.
        for prefix in 0..8 {
            for cycle in 1..8 {
                let mut heap = Heap::new();
                let nodes: Vec<_> = (0..prefix + cycle)
                    .map(|i| heap.alloc_pair(TaggedValue::fixnum(i), TaggedValue::NULL))
                    .collect();
                for pair in nodes.windows(2) {
                    heap.set_cdr(pair[0], pair[1]);
                }
                heap.set_cdr(*nodes.last().unwrap(), nodes[prefix as usize]);
                let before = heap.stats().allocs_since_gc;
                assert_eq!(heap.list_to_vec(nodes[0]), None);
                assert_eq!(heap.list_reverse(nodes[0]), None);
                assert_eq!(heap.list_append(nodes[0], TaggedValue::NULL), None);
                assert_eq!(heap.stats().allocs_since_gc, before);
                assert_eq!(heap.spine(nodes[0]).1, SpineEnd::Circular);
                assert!(heap.spine_is_circular(nodes[0]));
            }
        }
    }

    /// `spine` says how a chain ends — the question the desugarer, the macro
    /// expander and the `syntax-rules` compiler ask of code, where a cycle
    /// is a datum label (#459).
    #[test]
    fn a_spine_ends_in_null_an_atom_or_a_cycle() {
        let mut heap = Heap::new();
        let proper = heap.list_from_iter([TaggedValue::fixnum(1), TaggedValue::fixnum(2)]);
        assert_eq!(
            heap.spine(proper),
            (
                vec![TaggedValue::fixnum(1), TaggedValue::fixnum(2)],
                SpineEnd::Null
            )
        );
        assert!(!heap.spine_is_circular(proper));

        let dotted =
            heap.list_from_iter_with_tail([TaggedValue::fixnum(1)], TaggedValue::fixnum(9));
        assert_eq!(
            heap.spine(dotted),
            (
                vec![TaggedValue::fixnum(1)],
                SpineEnd::Improper(TaggedValue::fixnum(9))
            )
        );
        assert!(!heap.spine_is_circular(dotted));

        assert_eq!(heap.spine(TaggedValue::NULL), (vec![], SpineEnd::Null));
        let atom = TaggedValue::fixnum(3);
        assert_eq!(heap.spine(atom), (vec![], SpineEnd::Improper(atom)));
        assert!(!heap.spine_is_circular(atom));
    }

    #[test]
    fn list_collection_preserves_order_and_tail_sharing() {
        let mut heap = Heap::new();
        for len in 0..32 {
            let values: Vec<_> = (0..len).map(TaggedValue::fixnum).collect();
            let list = heap.list_from_iter(values.iter().copied());
            assert_eq!(heap.list_to_vec(list), Some(values.clone()));
            let reversed = heap.list_reverse(list).unwrap();
            assert_eq!(
                heap.list_to_vec(reversed),
                Some(values.into_iter().rev().collect())
            );
        }
        let cycle = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        heap.set_cdr(cycle, cycle);
        let first = heap.list_from_iter([TaggedValue::fixnum(1), TaggedValue::fixnum(2)]);
        let appended = heap.list_append(first, cycle).unwrap();
        assert_ne!(appended, first);
        assert_eq!(heap.list_tail(appended, 2), Some(cycle));
        assert_eq!(heap.list_append(TaggedValue::NULL, cycle), Some(cycle));
        assert_eq!(heap.list_tail(cycle, 100), Some(cycle));
    }

    #[test]
    fn list_collection_only_follows_cdrs() {
        let mut heap = Heap::new();
        let list = heap.alloc_pair(TaggedValue::NULL, TaggedValue::NULL);
        heap.set_car(list, list);
        assert_eq!(heap.list_to_vec(list), Some(vec![list]));
        let improper = heap.alloc_pair(list, TaggedValue::fixnum(42));
        assert_eq!(heap.list_to_vec(improper), None);
        assert_eq!(heap.list_to_vec(TaggedValue::fixnum(42)), None);
        assert_eq!(heap.list_reverse(improper), None);
        assert_eq!(heap.list_append(improper, TaggedValue::NULL), None);
        let appended = heap.list_append(list, TaggedValue::fixnum(42)).unwrap();
        assert_eq!(heap.car(appended), list);
        assert_eq!(heap.cdr(appended), TaggedValue::fixnum(42));
    }

    // -------------------------------------------------------------------------
    // Vector tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_vector_alloc() {
        let mut heap = Heap::new();
        let vec = heap.alloc_vector(vec![
            TaggedValue::fixnum(1),
            TaggedValue::fixnum(2),
            TaggedValue::fixnum(3),
        ]);

        assert!(vec.is_vector());
        assert_eq!(heap.vector_len(vec), 3);
        assert_eq!(heap.vector_ref(vec, 0).as_fixnum_unchecked(), 1);
        assert_eq!(heap.vector_ref(vec, 1).as_fixnum_unchecked(), 2);
        assert_eq!(heap.vector_ref(vec, 2).as_fixnum_unchecked(), 3);
    }

    #[test]
    fn test_vector_set() {
        let mut heap = Heap::new();
        let vec = heap.alloc_vector(vec![TaggedValue::fixnum(1), TaggedValue::fixnum(2)]);

        heap.vector_set(vec, 0, TaggedValue::fixnum(10));
        assert_eq!(heap.vector_ref(vec, 0).as_fixnum_unchecked(), 10);
    }

    // -------------------------------------------------------------------------
    // String tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_string_alloc() {
        let mut heap = Heap::new();
        let s = heap.alloc_string("hello".to_string());

        assert!(s.is_string());
        assert_eq!(heap.get_string_chars(s), &['h', 'e', 'l', 'l', 'o']);
        assert_eq!(heap.string_char_len(s), 5);
    }

    // -------------------------------------------------------------------------
    // Symbol tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_symbol_interning() {
        let mut heap = Heap::new();

        let s1 = heap.intern_symbol("foo");
        let s2 = heap.intern_symbol("foo");
        let s3 = heap.intern_symbol("bar");

        // Same symbol should return same object
        assert_eq!(s1.raw(), s2.raw());
        // Different symbols should be different
        assert_ne!(s1.raw(), s3.raw());
    }

    /// A syntactic keyword's marker *is* its identity, so one form must intern
    /// to one object however many times it is asked for — that is what makes a
    /// keyword imported under a rename the same form as the original.
    ///
    /// This used to be assertable from Scheme as
    /// `(import (scheme base) (rename (scheme base) (begin blk))) (eqv? begin blk)`,
    /// which stopped evaluating when syntax became an error in value position.
    /// Same property, kept where it can still be seen.
    #[test]
    fn core_syntax_is_interned_per_heap() {
        use crate::core_syntax::{ALL_CORE_FORMS, CoreForm};
        let mut heap = Heap::new();

        // Idempotence, which the loop below cannot show — it asks for each form
        // exactly once.
        assert_eq!(
            heap.core_syntax(CoreForm::Begin).raw(),
            heap.core_syntax(CoreForm::Begin).raw()
        );

        // And every form round-trips to itself. Distinctness is not asserted:
        // the table is keyed by `CoreForm`, so two forms cannot share a marker
        // by construction, and the one way two entries could collide —
        // a duplicate in `ALL_CORE_FORMS` — is
        // `all_core_forms_has_no_duplicates_and_unique_names` in `core_syntax`.
        for &form in ALL_CORE_FORMS {
            // Extracted, not nested: `core_syntax` takes `&mut self` and
            // `get_core_syntax` takes `&self`.
            let marker = heap.core_syntax(form);
            assert_eq!(heap.get_core_syntax(marker), Some(form));
        }
    }

    // -------------------------------------------------------------------------
    // Object tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_bigint_alloc() {
        let mut heap = Heap::new();
        let n = heap.alloc_bigint(BigInt::from(12345));

        assert!(n.is_object());
        assert!(heap.is_bigint(n));
        assert!(!heap.is_rational(n));
    }

    #[test]
    fn test_rational_alloc() {
        use num_rational::Ratio;
        let mut heap = Heap::new();
        let r = heap.alloc_rational(Ratio::new(BigInt::from(1), BigInt::from(2)));

        assert!(r.is_object());
        assert!(heap.is_rational(r));
        assert!(!heap.is_bigint(r));
    }

    // -------------------------------------------------------------------------
    // Numeric arithmetic tests
    // -------------------------------------------------------------------------

    #[test]
    fn test_fixnum_add() {
        let mut heap = Heap::new();
        let a = TaggedValue::fixnum(10);
        let b = TaggedValue::fixnum(20);

        let result = heap.numeric_add(a, b).unwrap();
        assert!(result.is_fixnum());
        assert_eq!(result.as_fixnum_unchecked(), 30);
    }

    #[test]
    fn test_fixnum_add_overflow() {
        let mut heap = Heap::new();
        // Use FIXNUM_MAX to ensure we're in range and will overflow when added
        let a = TaggedValue::fixnum(TaggedValue::FIXNUM_MAX);
        let b = TaggedValue::fixnum(100);

        let result = heap.numeric_add(a, b).unwrap();
        // Should overflow to BigInt
        assert!(result.is_object());
        assert!(heap.is_bigint(result));
    }

    #[test]
    fn test_fixnum_sub() {
        let mut heap = Heap::new();
        let a = TaggedValue::fixnum(30);
        let b = TaggedValue::fixnum(20);

        let result = heap.numeric_sub(a, b).unwrap();
        assert!(result.is_fixnum());
        assert_eq!(result.as_fixnum_unchecked(), 10);
    }

    #[test]
    fn test_fixnum_mul() {
        let mut heap = Heap::new();
        let a = TaggedValue::fixnum(6);
        let b = TaggedValue::fixnum(7);

        let result = heap.numeric_mul(a, b).unwrap();
        assert!(result.is_fixnum());
        assert_eq!(result.as_fixnum_unchecked(), 42);
    }

    #[test]
    fn test_fixnum_quotient() {
        let mut heap = Heap::new();
        let a = TaggedValue::fixnum(13);
        let b = TaggedValue::fixnum(4);

        let result = heap.numeric_quotient(a, b).unwrap();
        assert!(result.is_fixnum());
        assert_eq!(result.as_fixnum_unchecked(), 3);
    }

    #[test]
    fn test_fixnum_remainder() {
        let mut heap = Heap::new();
        let a = TaggedValue::fixnum(13);
        let b = TaggedValue::fixnum(4);

        let result = heap.numeric_remainder(a, b).unwrap();
        assert!(result.is_fixnum());
        assert_eq!(result.as_fixnum_unchecked(), 1);
    }

    #[test]
    fn test_fixnum_modulo() {
        let mut heap = Heap::new();
        let a = TaggedValue::fixnum(-13);
        let b = TaggedValue::fixnum(4);

        let result = heap.numeric_modulo(a, b).unwrap();
        assert!(result.is_fixnum());
        assert_eq!(result.as_fixnum_unchecked(), 3);
    }
}
